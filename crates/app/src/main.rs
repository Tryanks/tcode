#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use fuju::{
    CloseDecision,
    native::{NativeEvent, WindowSpec},
};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};
use tcode_client::{HostLink, host::ClientHost as _, host::Transport};
use tcode_protocol::{Command, CommandResponse};
use tcode_runtime::pipe::{HostServices, SpawnedHost, spawn_host};
use tcode_services::{shell_env, store::SessionStore};
use tcode_traverse::{HostMux, NativeClientHost};
use tcode_ui::overlay::{DialogActions, OverlayExt as _};
use tcode_ui::remote::{
    AttachmentTarget, ClientAttachment, HostRequest, RemoteController, machine_name,
};
use tcode_ui::settings;
use tcode_ui::store::WorkspaceStore;
use tcode_ui::widgets::button::{Button, ButtonVariants as _};
use tcode_ui::{
    AppShell, Quit, ShellOptions, ShellPlace, ShellSetup, WindowState, theme::ActiveTheme as _,
};
use tcode_ui::{
    ClientWindow,
    scene::{Container as _, Decorate as _},
    session::{ClientUi, Model, Page, Surface},
};

mod editor;
mod local_threads;
mod login;
mod migration;
mod system;
mod tray;
#[cfg(target_os = "linux")]
mod wayland_blur;

#[cfg(not(target_os = "macos"))]
const APP_ID: &str = "com.tryanks.tcode";

fn vibrancy_enabled() -> bool {
    cfg!(target_os = "macos") && !std::env::var("TCODE_NO_VIBRANCY").is_ok_and(|v| v == "1")
}

fn translucent_canvas_enabled() -> bool {
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() && wayland_blur::available() {
        return true;
    }
    cfg!(target_os = "windows") || vibrancy_enabled()
}

fn finish_quit_prompt(window_state: &Model<WindowState>, cx: &mut ClientUi) {
    window_state.update(cx, |state, _| state.quit_prompt_open = false);
}

fn request_quit(cx: &mut ClientUi) {
    if migration::quit(cx) {
        return;
    }
    if MainWindow::is_stopping(cx) {
        exit(cx);
        return;
    }
    if let Some(shell) = MainWindow::shell(cx) {
        let (threads, continues) = shell.read(cx).local_store().map_or((0, false), |store| {
            let store = store.read(cx);
            (
                store.threads_at_work(),
                store.settings().continue_on_restart,
            )
        });
        cx.defer(move |cx| stop(Stop::Quit, threads, continues, cx));
        return;
    }
    let Some(mux) = MainWindow::local_mux(cx) else {
        exit(cx);
        return;
    };
    cx.spawn(async move |cx| {
        let threads = local_threads::current(&mux).await.unwrap_or_default();
        cx.update(|cx| {
            stop(
                Stop::Quit,
                threads.at_work(),
                threads.continues_on_restart(),
                cx,
            )
        });
    })
    .detach();
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Quit,
    Update,
}

impl Stop {
    fn proceed(self, threads: usize, cx: &mut ClientUi) {
        match self {
            Self::Quit => stop_threads(threads, cx),
            Self::Update => tray::restart_to_update(cx),
        }
    }
}

fn stop(stop: Stop, threads: usize, continues: bool, cx: &mut ClientUi) {
    if threads == 0 {
        stop.proceed(threads, cx);
        return;
    }
    MainWindow::show(cx);
    cx.defer(move |cx| match MainWindow::shell(cx) {
        Some(shell) => confirm_stop(stop, threads, continues, &shell, cx),
        None => stop.proceed(threads, cx),
    });
}

fn stop_threads(threads: usize, cx: &mut ClientUi) {
    let link = match MainWindow::local_link(cx) {
        Some(link) if threads > 0 => link,
        _ => {
            exit(cx);
            return;
        }
    };
    let stopped = link.command(Command::SuspendThreads {
        cause: tcode_core::project::CutOffCause::Quit,
    });
    cx.spawn(async move |cx| {
        if let Err(error) = stopped.await {
            log::error!(
                "the threads could not be stopped before quitting: {}",
                error.message
            );
        }
        cx.update(exit);
    })
    .detach();
    MainWindow::show_stopping(threads, cx);
}

fn confirm_stop(
    stop: Stop,
    threads: usize,
    continues: bool,
    shell: &Model<AppShell>,
    cx: &mut ClientUi,
) {
    use tcode_ui::tr;
    let (title, confirm, description) = match stop {
        Stop::Quit => (
            tr!("quit.title"),
            tr!("quit.confirm"),
            tr!(
                if continues {
                    "quit.description_continues"
                } else {
                    "quit.description"
                },
                count = threads
            ),
        ),
        Stop::Update => (
            tr!("quit.update_title"),
            tr!("quit.update_confirm"),
            tr!(
                if continues {
                    "quit.update_description_continues"
                } else {
                    "quit.update_description"
                },
                count = threads
            ),
        ),
    };

    let window_state = shell.read(cx).window_state();
    let opened = window_state.update(cx, |state, _| {
        !std::mem::replace(&mut state.quit_prompt_open, true)
    });
    if !opened {
        return;
    }

    let state = window_state.clone();
    cx.queue(move |window, cx| {
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let (quit_state, cancel_state, enter_state, escape_state) =
                (state.clone(), state.clone(), state.clone(), state.clone());
            alert
                .background(cx.theme().popover)
                .title(title.clone())
                .description(description.clone())
                .footer(
                    DialogActions::new()
                        .child(
                            Button::new("quit-working-sessions")
                                .label(confirm.clone())
                                .danger()
                                .on_activate(move |_, window, cx| {
                                    finish_quit_prompt(&quit_state, cx);
                                    window.close_dialog(cx);
                                    cx.defer(move |cx| stop.proceed(threads, cx));
                                }),
                        )
                        .child(
                            Button::new("cancel-quit")
                                .label(tcode_ui::tr!("settings.cancel"))
                                .primary()
                                .on_activate(move |_, window, cx| {
                                    finish_quit_prompt(&cancel_state, cx);
                                    window.close_dialog(cx);
                                }),
                        ),
                )
                .on_ok(move |_, _, cx| {
                    finish_quit_prompt(&enter_state, cx);
                    true
                })
                .on_cancel(move |_, _, cx| {
                    finish_quit_prompt(&escape_state, cx);
                    true
                })
        });
    });
}

fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.windows(2)
        .find(|pair| pair[0] == name)
        .map(|pair| pair[1].clone())
}

fn pair_command(args: &[String], client_host: &NativeClientHost) -> Result<String, String> {
    let [invite] = args else {
        return Err("usage: tcode --pair <tcode://pair?...>".into());
    };
    let invite = tcode_client::pairing::parse_pair_url(invite).ok_or("invalid invite link")?;
    let host = smol::block_on(client_host.pair(invite, None)).map_err(|error| error.to_string())?;
    let host_id = host.host_id.clone();
    client_host
        .remember_host(host)
        .map_err(|error| format!("paired, but the machine could not be saved: {error}"))?;
    Ok(host_id)
}

fn start_local(
    store: SessionStore,
    login_shell_unread: Option<String>,
) -> std::io::Result<(
    SpawnedHost,
    HostMux,
    async_channel::Receiver<std::path::PathBuf>,
)> {
    let machines = tcode_client::machines::MachineLink::new();
    let (restart, restarts) = async_channel::bounded(1);
    let mut host_services = HostServices {
        background_startup_probes: true,
        ai_title_generation: true,
        login_shell_unread,
        machines: Some(machines.clone()),
        self_update: Some(tcode_runtime::app::SelfUpdateHost {
            binary: tcode_runtime::app::Binary::Desktop,
            restart: std::sync::Arc::new(move |path| {
                let _ = restart.try_send(path);
            }),
        }),
        ..HostServices::default()
    };
    host_services.start_mcp_servers(true);
    let host = spawn_host(store, host_services)?;
    let mux = HostMux::new(host.attachments.clone(), host.from_host.clone())
        .with_original_backend(std::sync::Arc::new(host.clone()))
        .with_machine_link(machines);
    Ok((host, mux, restarts))
}

fn exit_with_startup_failure(error: std::io::Error) -> ! {
    eprintln!("tcode: {error}");
    let _ = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(tcode_ui::tr!("quit.startup_failed").as_ref())
        .set_description(error.to_string())
        .set_buttons(rfd::MessageButtons::OkCustom(
            tcode_ui::tr!("quit.confirm").into_owned(),
        ))
        .show();
    std::process::exit(1)
}

enum LocalStart {
    Started(LocalKernel),
    Migrate(SessionStore),
    InUse(String),
}

fn start_local_host(login_shell_unread: Option<String>) -> Result<LocalStart, String> {
    let store = SessionStore::open_host(None).map_err(|error| {
        tcode_ui::tr!("hosts.local.default_settings", reason = error.to_string()).into_owned()
    })?;
    match store.needs_migration() {
        Ok(true) => return Ok(LocalStart::Migrate(store)),
        Ok(false) => {}
        Err(error) if error.kind() == std::io::ErrorKind::ResourceBusy => {
            return Ok(LocalStart::InUse(error.to_string()));
        }
        Err(error) => return Err(error.to_string()),
    }
    LocalKernel::start(store, login_shell_unread)
        .map(LocalStart::Started)
        .map_err(|error| error.to_string())
}

struct LocalKernel {
    host: SpawnedHost,
    mux: HostMux,
    restarts: async_channel::Receiver<std::path::PathBuf>,
    control_link: HostLink,
    _control_pump: smol::Task<()>,
}

impl LocalKernel {
    fn start(store: SessionStore, login_shell_unread: Option<String>) -> std::io::Result<Self> {
        let (host, mux, restarts) = start_local(store, login_shell_unread)?;
        let connection = mux.attach(
            tcode_protocol::Principal::Full,
            tcode_client::attachment::AttachmentPolicy::LOCAL,
        );
        let control_link = HostLink::new(connection.to_host, connection.from_host);
        let pump_link = control_link.clone();
        let control_pump = smol::spawn(async move { pump_link.pump().await });
        Ok(Self {
            host,
            mux,
            restarts,
            control_link,
            _control_pump: control_pump,
        })
    }

    fn own(
        &self,
        data_dir: &std::path::Path,
        cx: &mut ClientUi,
    ) -> Result<settings::Settings, String> {
        let local_settings = self.settings()?;
        cx.set_global(RemoteController::new(
            self.mux.clone(),
            data_dir.to_path_buf(),
            Some(tcode_traverse::lan::DEFAULT_PORT),
            self.control_link.clone(),
            local_settings.clone(),
        ));
        cx.update_global::<RemoteController, _>(|controller, _| {
            let name = controller.machine_name();
            if let Err(error) = controller.start_hosting(&local_settings.traverse, name) {
                log::error!("the machine endpoint could not start: {error}");
            }
        });
        let restarts = self.restarts.clone();
        cx.spawn(async move |cx| {
            if let Ok(path) = restarts.recv().await {
                cx.update(|cx| {
                    cx.global::<Rc<Desktop>>().restart.replace(Some(path));
                    exit(cx);
                });
            }
        })
        .detach();
        Ok(local_settings)
    }

    fn transport(&self) -> Transport {
        let connection = self.mux.attach(
            tcode_protocol::Principal::Full,
            tcode_client::attachment::AttachmentPolicy::LOCAL,
        );
        let (_, state) = async_channel::unbounded();
        Transport {
            originals: Some(std::sync::Arc::new(
                tcode_client::original::BackendOriginal {
                    backend: std::sync::Arc::new(self.host.clone()),
                    principal: tcode_protocol::Principal::Full,
                },
            )),
            to_host: connection.to_host.into(),
            from_host: connection.from_host,
            state,
            current_host: None,
        }
    }

    fn settings(&self) -> Result<settings::Settings, String> {
        let topic = tcode_protocol::Topic::Settings;
        self.control_link
            .subscribe(tcode_protocol::Subscription {
                known_index: None,
                topic: topic.clone(),
                after: None,
            })
            .map_err(|error| error.message)?;
        let events = self.control_link.events();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let result = loop {
            match events.try_recv() {
                Ok(tcode_protocol::EventEnvelope {
                    event:
                        tcode_protocol::ServerEvent::SettingsSnapshot(settings)
                        | tcode_protocol::ServerEvent::SettingsReplaced(settings),
                    ..
                }) => break Ok(settings),
                Ok(_) => {}
                Err(async_channel::TryRecvError::Empty) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(async_channel::TryRecvError::Empty) => {
                    break Err(tcode_ui::tr!("remote.failure.timeout").into_owned());
                }
                Err(async_channel::TryRecvError::Closed) => {
                    break Err(tcode_ui::tr!("remote.failure.host_closed").into_owned());
                }
            }
        };
        let _ = self.control_link.unsubscribe(tcode_protocol::Subscription {
            known_index: None,
            topic,
            after: None,
        });
        result
    }
}

#[cfg(target_os = "macos")]
#[derive(Clone, PartialEq)]
struct ShowMainWindow;

#[derive(Default)]
struct Desktop {
    kernel: RefCell<Option<Rc<LocalKernel>>>,
    restart: RefCell<Option<std::path::PathBuf>>,
    failed: Cell<bool>,
    quitting: Cell<bool>,
}

impl Desktop {
    fn finish(&self) -> std::io::Result<()> {
        if let Some(kernel) = self.kernel.take() {
            smol::block_on(async {
                let _ = kernel.control_link.shutdown().await;
                kernel.host.stop().await;
            });
        }
        if let Some(path) = self.restart.take() {
            system::restart(path)?;
        }
        if self.failed.get() {
            std::process::exit(1);
        }
        Ok(())
    }
}

fn remember_window(cx: &mut ClientUi) {
    let info = cx.window_info();
    if !info.fullscreen && info.size.width > 0. && info.size.height > 0. {
        tcode_ui::remember_window((!info.maximized).then_some(info.size), info.maximized, cx);
    }
}

fn exit(cx: &mut ClientUi) {
    if cx.global::<Rc<Desktop>>().quitting.replace(true) {
        return;
    }
    tray::remove(cx);
    if let Some(main) = cx.try_global::<MainWindow>().cloned() {
        main.release(cx);
    }
    cx.native(|host| host.quit());
}

#[derive(Clone)]
struct MainWindow(Rc<MainWindowState>);

struct MainWindowState {
    content: ClientWindow,
    glass: bool,
    local: tcode_ui::attachment::LocalTransport,
    shell: RefCell<Option<Model<AppShell>>>,
    place: RefCell<Option<ShellPlace>>,
    stopping: Cell<bool>,
    _tray: tcode_ui::session::Subscription,
}

impl MainWindow {
    fn install(
        content: ClientWindow,
        glass: bool,
        local: tcode_ui::attachment::LocalTransport,
        cx: &mut ClientUi,
    ) -> Self {
        let this = Self(Rc::new(MainWindowState {
            content,
            glass,
            local,
            shell: RefCell::default(),
            place: RefCell::default(),
            stopping: Cell::default(),
            _tray: tcode_ui::observe_device_preferences(cx, |cx| {
                if !cx.global::<Rc<Desktop>>().quitting.get() {
                    tray::sync(cx);
                }
            }),
        }));
        cx.set_global(this.clone());
        this
    }

    fn open(&self, setup: ShellSetup, window: &mut Surface, cx: &mut ClientUi) -> Model<AppShell> {
        let shell = self.0.content.shell(
            window,
            cx,
            &tcode_ui::tr!("app.name"),
            self.0.glass,
            ShellSetup {
                local: Some(self.0.local.clone()),
                ..setup
            },
        );
        self.0.shell.replace(Some(shell.clone()));
        shell
    }

    fn local_link(cx: &ClientUi) -> Option<HostLink> {
        Some(
            cx.global::<Rc<Desktop>>()
                .kernel
                .borrow()
                .as_ref()?
                .control_link
                .clone(),
        )
    }

    fn local_mux(cx: &ClientUi) -> Option<HostMux> {
        Some(
            cx.global::<Rc<Desktop>>()
                .kernel
                .borrow()
                .as_ref()?
                .mux
                .clone(),
        )
    }

    fn shell(cx: &ClientUi) -> Option<Model<AppShell>> {
        cx.try_global::<Self>()?.0.shell.borrow().clone()
    }

    fn is_stopping(cx: &ClientUi) -> bool {
        cx.try_global::<Self>()
            .is_some_and(|this| this.0.stopping.get())
    }

    fn show_stopping(threads: usize, cx: &mut ClientUi) {
        let Some(this) = cx.try_global::<Self>().cloned() else {
            return;
        };
        this.0.stopping.set(true);
        if Self::shell(cx).is_some() {
            cx.queue(move |window, cx| {
                window.open_alert_dialog(cx, move |alert, _, cx| {
                    alert
                        .background(cx.theme().popover)
                        .keyboard(false)
                        .title(tcode_ui::tr!("quit.stopping", count = threads))
                        .footer(
                            DialogActions::new().child(
                                Button::new("quit-now")
                                    .label(tcode_ui::tr!("quit.quit_now"))
                                    .danger()
                                    .on_activate(|_, _, cx| exit(cx)),
                            ),
                        )
                        .on_ok(|_, _, _| false)
                });
            });
        }
    }

    fn with_local(
        cx: &mut ClientUi,
        act: impl FnOnce(&Model<AppShell>, &Model<WorkspaceStore>, &mut ClientUi) + 'static,
    ) {
        Self::show(cx);
        cx.queue(move |window, cx| {
            let Some(shell) = Self::shell(cx) else { return };
            if let Some(store) = shell.read(cx).local_store() {
                act(&shell, &store, cx);
                return;
            }
            let request = cx.global::<ClientAttachment>().requester();
            request(HostRequest::Open(AttachmentTarget::Local), window, cx);
            window.defer(cx, move |_, cx| {
                if let Some(store) = shell.read(cx).local_store() {
                    act(&shell, &store, cx);
                }
            });
        });
    }

    fn release(&self, cx: &mut ClientUi) {
        let Some(shell) = self.0.shell.take() else {
            return;
        };
        remember_window(cx);
        self.0.place.replace(Some(shell.read(cx).current_place(cx)));
        shell.update(cx, |shell, cx| shell.close_links(cx));
        self.0.content.close(cx);
    }

    fn close(cx: &mut ClientUi) {
        if migration::quit(cx) {
            return;
        }
        if let Some(this) = cx.try_global::<Self>().cloned()
            && (cfg!(target_os = "macos") || tray::keeps_running(cx))
        {
            this.release(cx);
            system::accessory(tray::keeps_running(cx));
            cx.native(|host| host.window.set_visible(false));
        } else {
            request_quit(cx);
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn toggle(cx: &mut ClientUi) {
        let page = cx.page();
        cx.native(move |host| {
            let front = tray::in_front(host.window);
            page.update(|cx| {
                if front && tray::keeps_running(cx) && Self::shell(cx).is_some() {
                    Self::close(cx);
                } else {
                    Self::show(cx);
                }
            });
        });
    }

    fn show(cx: &mut ClientUi) {
        if cx.global::<Rc<Desktop>>().quitting.get() {
            return;
        }
        cx.queue(|window, cx| {
            if let Some(this) = cx.try_global::<Self>().cloned()
                && this.0.shell.borrow().is_none()
            {
                let reopen = this.0.place.take();
                this.open(
                    ShellSetup {
                        reopen,
                        ..ShellSetup::default()
                    },
                    window,
                    cx,
                );
            }
            system::accessory(false);
            cx.native(|host| {
                let window = host.window;
                window.set_visible(true);
                window.set_minimized(false);
                #[cfg(target_os = "linux")]
                tray::activate(window);
                window.focus_window();
            });
        });
    }
}

fn init_logging() {
    let mut builder = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or(tcode_services::log_file::DEFAULT_FILTER),
    );
    match tcode_services::store::data_dir()
        .and_then(|dir| tcode_services::log_file::LogFile::open(&dir))
    {
        Ok(file) => {
            builder.target(env_logger::Target::Pipe(Box::new(AlsoStderr(file))));
            builder.init();
        }
        Err(error) => {
            builder.init();
            log::warn!("not keeping a log file: {error}");
        }
    }
}

struct AlsoStderr(tcode_services::log_file::LogFile);

impl std::io::Write for AlsoStderr {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(buf);
        self.0.write_all(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("ssh-proxy") {
        let args: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(editor::proxy::run(&args));
    }
    if let Some(code) = tcode_services::version_check::apply::handle_cli() {
        std::process::exit(code);
    }
    if std::env::args().nth(1).as_deref() == Some(tcode_speech::COMMAND) {
        env_logger::init();
        return tcode_speech::run();
    }
    init_logging();
    tcode_services::process::raise_open_file_limit();

    if std::env::args().any(|arg| arg == "--cu-smoke") {
        use std::io::Write as _;
        print!("{}", computer_use_mcp::smoke());
        let _ = std::io::stdout().flush();
        return;
    }

    let login_shell_unread = shell_env::import_login_shell_environment().err();

    settings::apply_locale(None);

    let open_latest = std::env::args().any(|arg| arg == "--open-latest");
    fn die(msg: impl std::fmt::Display) -> ! {
        eprintln!("tcode: {msg}");
        std::process::exit(1);
    }
    let args: Vec<String> = std::env::args().collect();
    let data_dir =
        tcode_services::store::data_dir().unwrap_or_else(|error| exit_with_startup_failure(error));
    tcode_ui::set_client_data_dir(data_dir.clone());
    let native_client = Rc::new(
        NativeClientHost::new(data_dir.clone(), machine_name())
            .with_editor_opener(|path| {
                tcode_services::desktop::open_in_zed(path).map_err(|error| {
                    if error.kind() == std::io::ErrorKind::NotFound {
                        tcode_ui::tr!("errors.zed_cli_missing").into_owned()
                    } else {
                        error.to_string()
                    }
                })
            })
            .with_machine_editor(editor::ZedRemote::new(data_dir.clone()))
            .with_model_speech(tcode_speech::model_speech(
                &data_dir,
                tcode_speech::DeviceMicrophone,
            ))
            .with_voice_recorder(tcode_client::speech::MicrophoneRecorder::new(
                tcode_speech::DeviceMicrophone,
            ))
            .with_launch_at_login(login::Registration::new()),
    );

    if let Some(index) = args.iter().position(|arg| arg == "--pair") {
        match SessionStore::open_host(None).and_then(|store| {
            store
                .pending_relocation()
                .map(|previous| previous.map(std::path::Path::to_path_buf))
        }) {
            Ok(None) => {}
            Ok(Some(previous)) => die(format_args!(
                "{} has not been moved into {} yet; start Tcode once first, then pair",
                previous.display(),
                data_dir.display()
            )),
            Err(error) => die(error),
        }
        match pair_command(&args[index + 1..], &native_client) {
            Ok(host_id) => println!("{host_id}"),
            Err(error) => die(error),
        }
        return;
    }

    #[cfg(not(target_os = "macos"))]
    let raise_dir = data_dir.clone();
    let connect = arg_value(&args, "--connect");
    let initial_target = {
        let native_client = native_client.clone();
        let data_dir = data_dir.clone();
        move || {
            connect.map(|host_id| {
                let saved = native_client
                    .load_hosts()
                    .unwrap_or_else(|error| die(format_args!("could not read {}/{error}", data_dir.display())));
                let Some(host) = saved.into_iter().find(|host| host.host_id == host_id) else {
                    die(format_args!(
                        "no added machine with id {host_id:?} in {}/hosts.json; add it first (the sidebar's Machines row, or tcode --pair <tcode://pair?...>)",
                        data_dir.display()
                    ));
                };
                AttachmentTarget::Remote(Box::new(host))
            })
        }
    };
    let started = start_local_host(login_shell_unread.clone());
    #[cfg(not(target_os = "macos"))]
    if matches!(started, Ok(LocalStart::InUse(_)))
        && arg_value(&args, "--connect").is_none()
        && tray::raise_running(&raise_dir)
    {
        return;
    }

    let desktop = Rc::new(Desktop::default());
    let client = native_client.clone();
    let startup = desktop.clone();
    let glass = translucent_canvas_enabled();
    let preferences = client.load_preferences().unwrap_or_default();
    let services = system::Services::default();
    let service = services.clone();
    let mut page = None;
    let fonts = system::fonts().unwrap_or_else(|error| exit_with_startup_failure(error));
    let mut spec = WindowSpec::new_with_fonts("Tcode", &fonts, |ui| {
        let surface = Page::native(ui, move |request| service.send(request));
        surface.update(|_, cx| {
            cx.set_global(startup);
            let options = ShellOptions {
                theme_json: if glass {
                    Cow::Borrowed(tcode_ui::THEME_JSON)
                } else {
                    Cow::Owned(tcode_ui::flattened_theme_json())
                },
                ..Default::default()
            };
            tcode_ui::init_client(cx, client.as_ref(), &options);
            #[cfg(target_os = "macos")]
            {
                cx.bind_keys([tcode_ui::scene::Shortcut::new(
                    "cmd-0",
                    ShowMainWindow,
                    None,
                )]);
                cx.on_action(|_: &ShowMainWindow, cx| MainWindow::show(cx));
            }
            cx.on_action(|_: &Quit, cx| request_quit(cx));
        });
        let content = ClientWindow::mount(ui, &surface, client.clone(), true);
        let guard = surface.clone();
        ui.on_close_requested(move |ctx| {
            guard.event(ctx, |_, cx| {
                if cx.global::<Rc<Desktop>>().quitting.get() {
                    return CloseDecision::Allow;
                }
                MainWindow::close(cx);
                CloseDecision::KeepOpen
            })
        });
        page = Some((surface, content));
    })
    .unwrap_or_else(|error| exit_with_startup_failure(std::io::Error::other(error)));
    let (page, content) = page.expect("the window owns a page");
    spec.attributes =
        system::attributes(preferences.window_size, preferences.window_maximized, glass);
    let appearance = preferences.appearance;
    let launch = move |window: &mut Surface, cx: &mut ClientUi| {
        let at_login = login::launched();
        let updating = native_client.clone();
        cx.spawn(async move |cx| {
            let way = tcode_ui::session::blocking(|| {
                tcode_runtime::app::update_way(tcode_runtime::app::Binary::Desktop)
            })
            .await;
            updating.set_update_way(way.clone());
            cx.update(|cx| {
                if cx.has_global::<RemoteController>() {
                    cx.update_global::<RemoteController, _>(|controller, _| {
                        controller.set_update_way(way)
                    });
                }
            });
        })
        .detach();
        let migrated_login_shell = login_shell_unread.clone();
        let launch =
            move |window: &mut Surface, cx: &mut ClientUi, started: Result<LocalKernel, String>| {
                let initial_target = initial_target();
                let owned = started.and_then(|kernel| {
                    let settings = kernel.own(&data_dir, cx)?;
                    Ok((Rc::new(kernel), settings))
                });
                let (kernel, failure, local_settings) = match owned {
                    Ok((kernel, settings)) => (Some(kernel), None, settings),
                    Err(reason) => (None, Some(reason), settings::Settings::default()),
                };
                let interval = (!local_settings.inactive_frame_throttle_disabled)
                    .then(|| Duration::from_micros(33_333));
                cx.native(move |host| host.set_inactive_frame_interval(interval));
                let desktop = cx.global::<Rc<Desktop>>().clone();
                desktop.kernel.replace(kernel.clone());
                let local: tcode_ui::attachment::LocalTransport = Rc::new(move |cx| {
                    if let Some(kernel) = desktop.kernel.borrow().as_ref() {
                        return Ok(kernel.transport());
                    }
                    match start_local_host(login_shell_unread.clone())? {
                        LocalStart::Started(kernel) => {
                            kernel.own(&data_dir, cx)?;
                            let transport = kernel.transport();
                            *desktop.kernel.borrow_mut() = Some(Rc::new(kernel));
                            cx.defer(tray::sync);
                            Ok(transport)
                        }
                        LocalStart::Migrate(_) => {
                            Err(tcode_ui::tr!("hosts.local.needs_migration").into_owned())
                        }
                        LocalStart::InUse(reason) => Err(reason),
                    }
                });

                let main_window = MainWindow::install(content, glass, local, cx);
                if at_login
                    && kernel.is_some()
                    && tcode_ui::starts_in_tray(native_client.clone(), cx)
                    && tray::start(cx)
                {
                    system::accessory(true);
                    return;
                }
                let shell = main_window.open(
                    ShellSetup {
                        local_failure: failure,
                        initial: initial_target,
                        local_settings: kernel.is_some().then_some(local_settings),
                        ..ShellSetup::default()
                    },
                    window,
                    cx,
                );
                MainWindow::show(cx);
                tray::sync(cx);
                if let Some(kernel) = kernel
                    && let Some(store) = shell.read(cx).local_store()
                    && let Ok(CommandResponse::PendingRelaunchSection {
                        section: Some(section),
                        session_id,
                    }) = kernel
                        .control_link
                        .command_blocking(Command::ApplyPendingRelaunch)
                {
                    if let Some(id) = session_id {
                        store.update(cx, |store, cx| store.show_thread(id, cx));
                    }
                    let window_state = shell.read(cx).window_state();
                    window_state.update(cx, |state, cx| {
                        state.pending_settings_section = Some(section);
                        state.open_settings_on(tcode_ui::store::HostKey::Local, cx);
                    });
                }

                cx.spawn(async move |cx| {
                    if open_latest {
                        let Some(link) = cx.update(|cx| shell.read(cx).link(cx)) else {
                            return;
                        };
                        if let Ok(CommandResponse::SessionId(Some(id))) =
                            link.command(Command::OpenLatestSession).await
                            && let Some(store) = cx.update(|cx| shell.read(cx).store(cx))
                        {
                            store.update(cx, |store, cx| store.show_thread(id, cx));
                        }
                    }
                })
                .detach();
            };

        match started {
            Ok(LocalStart::Started(kernel)) => launch(window, cx, Ok(kernel)),
            Ok(LocalStart::Migrate(store)) => {
                let kernel_store = store.clone();
                migration::run(window, cx, store, content, appearance, move |window, cx| {
                    let kernel = LocalKernel::start(kernel_store, migrated_login_shell)?;
                    launch(window, cx, Ok(kernel));
                    Ok(())
                });
            }
            Ok(LocalStart::InUse(reason)) | Err(reason) => {
                log::error!("the local host did not start: {reason}");
                launch(window, cx, Err(reason))
            }
        }
    };
    let mut launch = Some(launch);
    let spec = spec.on_event(move |host, event| {
        if matches!(event, NativeEvent::Opened)
            && let Some(start) = launch.take()
        {
            page.update(|window, cx| {
                services.install(host.window, cx);
                #[cfg(target_os = "macos")]
                if glass {
                    tcode_ui::install_backdrop(host.window, cx);
                }
                start(window, cx);
            });
        }
        false
    });
    let launched = fuju::native::Application::new().run(vec![spec]);
    if let Err(error) = desktop.finish() {
        exit_with_startup_failure(error);
    }
    if let Err(error) = launched {
        exit_with_startup_failure(std::io::Error::other(error));
    }
}
