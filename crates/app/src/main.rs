#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::{borrow::Cow, cell::RefCell, rc::Rc, time::Duration};

use gpui::{
    ActivationPolicy, AnyWindowHandle, App, BorrowAppContext as _, Bounds, Entity,
    ParentElement as _, Pixels, Size, Styled as _, TitlebarOptions, WindowBackgroundAppearance,
    WindowBounds, WindowDecorations, WindowOptions, point, px, size,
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
use tcode_ui::store::WorkspaceStore;
use tcode_ui::widgets::button::{Button, ButtonVariants as _};
use tcode_ui::{
    AppShell, Quit, ShellOptions, ShellPlace, ShellSetup, WindowState, theme::ActiveTheme as _,
};
use tcode_ui::{assets, settings};

mod editor;
mod local_threads;
mod login;
mod migration;
mod tray;
#[cfg(target_os = "linux")]
mod wayland_blur;

const APP_ID: &str = "com.tryanks.tcode";

fn vibrancy_enabled() -> bool {
    cfg!(target_os = "macos") && !std::env::var("TCODE_NO_VIBRANCY").is_ok_and(|v| v == "1")
}

fn compositor_blur(cx: &App) -> bool {
    #[cfg(target_os = "linux")]
    if cx.compositor_name() == "Wayland" {
        return wayland_blur::available();
    }
    let _ = cx;
    cfg!(target_os = "windows")
}

fn translucent_canvas_enabled(cx: &App) -> bool {
    compositor_blur(cx) || vibrancy_enabled()
}

fn main_window_background(cx: &App) -> WindowBackgroundAppearance {
    if compositor_blur(cx) {
        WindowBackgroundAppearance::Blurred
    } else if vibrancy_enabled() {
        WindowBackgroundAppearance::Transparent
    } else {
        WindowBackgroundAppearance::Opaque
    }
}

fn finish_quit_prompt(window_state: &Entity<WindowState>, cx: &mut App) {
    window_state.update(cx, |state, _| state.quit_prompt_open = false);
}

fn request_quit(cx: &mut App) {
    if migration::quit(cx) {
        return;
    }
    if MainWindow::is_stopping(cx) {
        cx.quit();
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
        cx.quit();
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
    fn proceed(self, threads: usize, cx: &mut App) {
        match self {
            Self::Quit => stop_threads(threads, cx),
            Self::Update => tray::restart_to_update(cx),
        }
    }
}

fn stop(stop: Stop, threads: usize, continues: bool, cx: &mut App) {
    if threads == 0 {
        stop.proceed(threads, cx);
        return;
    }
    MainWindow::show(cx);
    match MainWindow::shell(cx) {
        Some(shell) => confirm_stop(stop, threads, continues, &shell, cx),
        None => stop.proceed(threads, cx),
    }
}

fn stop_threads(threads: usize, cx: &mut App) {
    let link = match MainWindow::local_link(cx) {
        Some(link) if threads > 0 => link,
        _ => {
            cx.quit();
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
        cx.update(|cx| cx.quit());
    })
    .detach();
    MainWindow::show_stopping(threads, cx);
}

fn confirm_stop(
    stop: Stop,
    threads: usize,
    continues: bool,
    shell: &Entity<AppShell>,
    cx: &mut App,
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

    let Some(window_handle) = cx
        .active_window()
        .or_else(|| cx.windows().into_iter().next())
    else {
        stop.proceed(threads, cx);
        return;
    };

    let window_state = shell.read(cx).window_state();
    let opened = window_state.update(cx, |state, _| {
        !std::mem::replace(&mut state.quit_prompt_open, true)
    });
    if !opened {
        return;
    }

    let state = window_state.clone();
    if window_handle
        .update(cx, move |_, window, cx| {
            window.open_alert_dialog(cx, move |alert, _, cx| {
                let (quit_state, cancel_state, enter_state, escape_state) =
                    (state.clone(), state.clone(), state.clone(), state.clone());
                alert
                    .bg(cx.theme().popover)
                    .title(title.clone())
                    .description(description.clone())
                    .footer(
                        DialogActions::new()
                            .child(
                                Button::new("quit-working-sessions")
                                    .label(confirm.clone())
                                    .danger()
                                    .on_click(move |_, window, cx| {
                                        finish_quit_prompt(&quit_state, cx);
                                        window.close_dialog(cx);
                                        cx.defer(move |cx| stop.proceed(threads, cx));
                                    }),
                            )
                            .child(
                                Button::new("cancel-quit")
                                    .label(tcode_ui::tr!("settings.cancel"))
                                    .primary()
                                    .on_click(move |_, window, cx| {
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
        })
        .is_err()
    {
        finish_quit_prompt(&window_state, cx);
        stop.proceed(threads, cx);
    }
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
    struct StartupFailure;
    impl gpui::Render for StartupFailure {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    eprintln!("tcode: {error}");
    let detail = error.to_string();
    gpui_platform::application().run(move |cx| {
        cx.on_app_quit(|_| async { std::process::exit(1) }).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(420.), px(160.)), cx)),
            app_id: Some(APP_ID.to_owned()),
            ..Default::default()
        };
        let opened = cx.open_window(options, |_, cx| {
            gpui::AppContext::new(cx, |_| StartupFailure)
        });
        let Ok(window) = opened else {
            cx.quit();
            return;
        };
        cx.activate(true);
        let _ = window.update(cx, |_, window, cx| {
            let quit = tcode_ui::tr!("quit.confirm");
            let answer = window.prompt(
                gpui::PromptLevel::Critical,
                &tcode_ui::tr!("quit.startup_failed"),
                Some(&detail),
                &[quit.as_ref()],
                cx,
            );
            cx.spawn(async move |_, cx| {
                let _ = answer.await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    });
    std::process::exit(1)
}

const MIN_WINDOW_WIDTH: f32 = 360.;
const MIN_WINDOW_HEIGHT: f32 = 480.;

fn window_options(cx: &App, throttle_inactive: bool) -> WindowOptions {
    let mut options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, default_window_size(), cx)),
        app_id: Some(APP_ID.to_owned()),
        window_min_size: Some(size(px(MIN_WINDOW_WIDTH), px(MIN_WINDOW_HEIGHT))),
        titlebar: Some(TitlebarOptions {
            title: None,
            appears_transparent: cfg!(any(target_os = "macos", target_os = "windows")),
            traffic_light_position: Some(point(px(12.), px(19.))),
        }),
        app_owns_titlebar_drag: true,
        window_decorations: cfg!(target_os = "windows").then_some(WindowDecorations::Client),
        window_background: main_window_background(cx),
        ..Default::default()
    };
    if !throttle_inactive {
        options.inactive_frame_interval = None;
    }
    options
}

fn default_window_size() -> Size<Pixels> {
    size(px(tcode_ui::DEFAULT_WINDOW_WIDTH), px(800.))
}

fn saved_window_bounds(client: &NativeClientHost, cx: &App) -> WindowBounds {
    let preferences = client.load_preferences().unwrap_or_default();
    let window_size =
        preferences
            .window_size
            .map_or_else(default_window_size, |(width, height)| {
                size(
                    px((width as f32).max(MIN_WINDOW_WIDTH)),
                    px((height as f32).max(MIN_WINDOW_HEIGHT)),
                )
            });
    let bounds = Bounds::centered(None, window_size, cx);
    if preferences.window_maximized {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    }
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

    fn own(&self, data_dir: &std::path::Path, cx: &mut App) -> Result<settings::Settings, String> {
        let local_settings = self.settings()?;
        cx.set_global(RemoteController::new(
            self.mux.clone(),
            data_dir.to_path_buf(),
            Some(tcode_traverse::lan::DEFAULT_PORT),
            self.control_link.clone(),
            local_settings.clone(),
        ));
        if local_settings.remote_hosting_enabled {
            cx.update_global::<RemoteController, _>(|controller, _| {
                let name = controller.machine_name();
                if let Err(error) = controller.start_hosting(&local_settings.traverse, name) {
                    log::error!("remote hosting could not start: {error}");
                }
            });
        }
        let restarts = self.restarts.clone();
        cx.spawn(async move |cx| {
            if let Ok(path) = restarts.recv().await {
                cx.update(|cx| {
                    cx.set_restart_path(path);
                    cx.restart();
                });
            }
        })
        .detach();
        let link = self.control_link.clone();
        let host = self.host.clone();
        cx.on_app_quit(move |_cx| {
            let link = link.clone();
            let stop = host.stop();
            async move {
                let _ = link.shutdown().await;
                stop.await;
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

gpui::actions!(tcode, [ShowMainWindow]);

fn remember_window(window: &gpui::Window, cx: &mut App) {
    let maximized = window.is_maximized();
    let size = match window.window_bounds() {
        WindowBounds::Windowed(_) if maximized => None,
        bounds => Some(bounds.get_bounds().size),
    };
    tcode_ui::remember_window(size, maximized, cx);
}

type OwnedKernel = Rc<RefCell<Option<Rc<LocalKernel>>>>;

#[derive(Clone)]
struct MainWindow(Rc<MainWindowState>);

struct MainWindowState {
    native_client: Rc<NativeClientHost>,
    local: tcode_ui::attachment::LocalTransport,
    kernel: OwnedKernel,
    throttle_inactive: bool,
    shown: RefCell<Shown>,
    closed_bounds: std::cell::Cell<Option<WindowBounds>>,
    stopping: std::cell::Cell<bool>,
}

enum Shown {
    Open {
        window: AnyWindowHandle,
        shell: Entity<AppShell>,
    },
    Closed(Option<ShellPlace>),
}

impl gpui::Global for MainWindow {}

impl MainWindow {
    fn install(
        native_client: Rc<NativeClientHost>,
        local: tcode_ui::attachment::LocalTransport,
        kernel: OwnedKernel,
        throttle_inactive: bool,
        cx: &mut App,
    ) -> Self {
        let this = Self(Rc::new(MainWindowState {
            native_client,
            local,
            kernel,
            throttle_inactive,
            shown: RefCell::new(Shown::Closed(None)),
            closed_bounds: Default::default(),
            stopping: Default::default(),
        }));
        cx.on_window_closed({
            let this = this.clone();
            move |cx, closed| {
                if this
                    .window()
                    .is_some_and(|window| window.window_id() == closed)
                {
                    this.release(cx);
                    if tray::keeps_running(cx) {
                        cx.set_activation_policy(ActivationPolicy::Accessory);
                    }
                }
            }
        })
        .detach();
        let mut tray_setting = Some(tcode_ui::observe_device_preferences(cx, tray::sync));
        cx.on_app_quit({
            let this = this.clone();
            move |cx| {
                if let Some(window) = this.window() {
                    let _ = window.update(cx, |_, window, cx| remember_window(window, cx));
                }
                drop(tray_setting.take());
                tray::remove(cx);
                async {}
            }
        })
        .detach();
        cx.set_global(this.clone());
        this
    }

    fn open(
        &self,
        setup: ShellSetup,
        bounds: Option<WindowBounds>,
        cx: &mut App,
    ) -> Entity<AppShell> {
        let state = &self.0;
        let mut options = window_options(cx, state.throttle_inactive);
        options.window_bounds =
            Some(bounds.unwrap_or_else(|| saved_window_bounds(&state.native_client, cx)));
        let (window, shell) = tcode_ui::run_shell(
            cx,
            state.native_client.clone(),
            ShellOptions {
                title: tcode_ui::tr!("app.name").into(),
                activate: true,
                lifecycle: None,
                window: options,
                setup: ShellSetup {
                    local: Some(state.local.clone()),
                    ..setup
                },
                ..ShellOptions::default()
            },
        );
        let this = self.clone();
        let _ = window.update(cx, |_, window, cx| {
            window.on_window_should_close(cx, move |window, cx| {
                if cfg!(target_os = "macos") || tray::keeps_running(cx) {
                    this.keep_bounds(window, cx);
                    true
                } else {
                    window.dispatch_action(Box::new(Quit), cx);
                    false
                }
            });
        });
        *state.shown.borrow_mut() = Shown::Open {
            window,
            shell: shell.clone(),
        };
        shell
    }

    fn window(&self) -> Option<AnyWindowHandle> {
        match &*self.0.shown.borrow() {
            Shown::Open { window, .. } => Some(*window),
            Shown::Closed(_) => None,
        }
    }

    fn is_stopping(cx: &App) -> bool {
        cx.try_global::<Self>()
            .is_some_and(|this| this.0.stopping.get())
    }

    fn show_stopping(threads: usize, cx: &mut App) {
        let Some(this) = cx.try_global::<Self>().cloned() else {
            return;
        };
        this.0.stopping.set(true);
        let Some(window) = this.window() else {
            return;
        };
        let _ = window.update(cx, |_, window, cx| {
            window.open_alert_dialog(cx, move |alert, _, cx| {
                alert
                    .bg(cx.theme().popover)
                    .keyboard(false)
                    .title(tcode_ui::tr!("quit.stopping", count = threads))
                    .footer(
                        DialogActions::new().child(
                            Button::new("quit-now")
                                .label(tcode_ui::tr!("quit.quit_now"))
                                .danger()
                                .on_click(|_, _, cx| cx.quit()),
                        ),
                    )
                    .on_ok(|_, _, _| false)
            });
        });
    }

    fn local_link(cx: &App) -> Option<HostLink> {
        let kernel = cx.try_global::<Self>()?.0.kernel.borrow();
        Some(kernel.as_ref()?.control_link.clone())
    }

    fn local_mux(cx: &App) -> Option<HostMux> {
        let kernel = cx.try_global::<Self>()?.0.kernel.borrow();
        Some(kernel.as_ref()?.mux.clone())
    }

    fn with_local(
        cx: &mut App,
        act: impl FnOnce(&Entity<AppShell>, &Entity<WorkspaceStore>, &mut App) + 'static,
    ) {
        Self::show(cx);
        let (Some(window), Some(shell)) = (
            cx.try_global::<Self>().and_then(Self::window),
            Self::shell(cx),
        ) else {
            return;
        };
        if let Some(store) = shell.read(cx).local_store() {
            act(&shell, &store, cx);
            return;
        }
        let request = cx.global::<ClientAttachment>().requester();
        let _ = window.update(cx, |_, window, cx| {
            request(HostRequest::Open(AttachmentTarget::Local), window, cx);
            window.defer(cx, move |_, cx| {
                if let Some(store) = shell.read(cx).local_store() {
                    act(&shell, &store, cx);
                }
            });
        });
    }

    fn shell(cx: &App) -> Option<Entity<AppShell>> {
        match &*cx.try_global::<Self>()?.0.shown.borrow() {
            Shown::Open { shell, .. } => Some(shell.clone()),
            Shown::Closed(_) => None,
        }
    }

    fn release(&self, cx: &mut App) {
        let Shown::Open { shell, .. } = self.0.shown.replace(Shown::Closed(None)) else {
            return;
        };
        let place = shell.read(cx).current_place(cx);
        shell.update(cx, |shell, cx| shell.close_links(cx));
        *self.0.shown.borrow_mut() = Shown::Closed(Some(place));
    }

    fn keep_bounds(&self, window: &gpui::Window, cx: &mut App) {
        remember_window(window, cx);
        self.0.closed_bounds.set(Some(window.window_bounds()));
    }

    #[cfg(not(target_os = "macos"))]
    fn toggle(cx: &mut App) {
        if tray::keeps_running(cx)
            && let Some(this) = cx.try_global::<Self>().cloned()
            && let Some(window) = this.window()
            && window
                .update(cx, |_, window, _| tray::in_front(window))
                .unwrap_or(false)
        {
            let _ = window.update(cx, |_, window, cx| {
                this.keep_bounds(window, cx);
                window.remove_window();
            });
        } else {
            Self::show(cx);
        }
    }

    fn show(cx: &mut App) {
        let Some(this) = cx.try_global::<Self>().cloned() else {
            return;
        };
        if let Some(window) = this.window() {
            if window
                .update(cx, |_, window, _| {
                    #[cfg(target_os = "linux")]
                    tray::activate(window);
                    window.activate_window();
                })
                .is_ok()
            {
                cx.activate(true);
                return;
            }
            this.release(cx);
        }
        let Shown::Closed(place) = this.0.shown.replace(Shown::Closed(None)) else {
            return;
        };
        cx.set_activation_policy(ActivationPolicy::Regular);
        this.open(
            ShellSetup {
                reopen: place,
                ..ShellSetup::default()
            },
            this.0.closed_bounds.take(),
            cx,
        );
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
    let client = NativeClientHost::new(data_dir.clone(), machine_name());
    let interface_language =
        tcode_ui::interface_language(&client.load_preferences().unwrap_or_default());
    let native_client = Rc::new(
        client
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
                interface_language,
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

    let application = gpui_platform::application();
    application.on_reopen(MainWindow::show);
    application.with_assets(assets::Assets).run(move |cx| {
        let at_login = login::launched();
        cx.set_app_identity("com.tryanks.tcode", "Tcode");
        let updating = native_client.clone();
        cx.spawn(async move |cx| {
            let way = cx
                .background_executor()
                .spawn(async {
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
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let application_fonts: Vec<Cow<'static, [u8]>> = vec![
            Cow::Borrowed(assets::DM_SANS),
            Cow::Borrowed(assets::LILEX_REGULAR),
            Cow::Borrowed(assets::LILEX_BOLD),
            Cow::Borrowed(assets::LILEX_ITALIC),
            Cow::Borrowed(assets::LILEX_BOLD_ITALIC),
        ];
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let application_fonts: Vec<Cow<'static, [u8]>> = Vec::new();
        let theme_json: Cow<'static, str> = if translucent_canvas_enabled(cx) {
            Cow::Borrowed(tcode_ui::THEME_JSON)
        } else {
            Cow::Owned(tcode_ui::flattened_theme_json())
        };

        let client_options = ShellOptions {
            fonts: application_fonts,
            theme_json,
            system_locale: None,
            ..ShellOptions::default()
        };
        tcode_ui::init_client(cx, native_client.as_ref(), &client_options);
        #[cfg(target_os = "macos")]
        {
            cx.set_menus([
                gpui::Menu::new(tcode_ui::tr!("app.name")).items([gpui::MenuItem::action(
                    tcode_ui::tr!("quit.menu_item"),
                    Quit,
                )]),
                gpui::Menu::new(tcode_ui::tr!("app.window_menu")).items([gpui::MenuItem::action(
                    tcode_ui::tr!("app.name"),
                    ShowMainWindow,
                )]),
            ]);
            cx.bind_keys([gpui::KeyBinding::new("cmd-0", ShowMainWindow, None)]);
        }
        cx.on_action(|_: &ShowMainWindow, cx| MainWindow::show(cx));
        let appearance = native_client
            .load_preferences()
            .ok()
            .and_then(|preferences| preferences.appearance);
        cx.on_action::<Quit>(|_, cx| request_quit(cx));

        let migrated_login_shell = login_shell_unread.clone();
        let launch = move |cx: &mut App, started: Result<LocalKernel, String>| {
            let initial_target = initial_target();
            let owned = started.and_then(|kernel| {
                let settings = kernel.own(&data_dir, cx)?;
                Ok((Rc::new(kernel), settings))
            });
            let (kernel, failure, local_settings) = match owned {
                Ok((kernel, settings)) => (Some(kernel), None, settings),
                Err(reason) => (None, Some(reason), settings::Settings::default()),
            };
            let owned: OwnedKernel = Rc::new(RefCell::new(kernel.clone()));
            let owned_kernel = owned.clone();
            let local: tcode_ui::attachment::LocalTransport = Rc::new(move |cx| {
                if let Some(kernel) = owned.borrow().as_ref() {
                    return Ok(kernel.transport());
                }
                match start_local_host(login_shell_unread.clone())? {
                    LocalStart::Started(kernel) => {
                        kernel.own(&data_dir, cx)?;
                        let transport = kernel.transport();
                        *owned.borrow_mut() = Some(Rc::new(kernel));
                        cx.defer(tray::sync);
                        Ok(transport)
                    }
                    LocalStart::Migrate(_) => {
                        Err(tcode_ui::tr!("hosts.local.needs_migration").into_owned())
                    }
                    LocalStart::InUse(reason) => Err(reason),
                }
            });

            let main_window = MainWindow::install(
                native_client.clone(),
                local,
                owned_kernel,
                !local_settings.inactive_frame_throttle_disabled,
                cx,
            );
            if at_login
                && kernel.is_some()
                && tcode_ui::starts_in_tray(native_client.clone(), cx)
                && tray::start(cx)
            {
                cx.set_activation_policy(ActivationPolicy::Accessory);
                return;
            }
            let shell = main_window.open(
                ShellSetup {
                    local_failure: failure,
                    initial: initial_target,
                    local_settings: kernel.is_some().then_some(local_settings),
                    ..ShellSetup::default()
                },
                None,
                cx,
            );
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
            Ok(LocalStart::Started(kernel)) => launch(cx, Ok(kernel)),
            Ok(LocalStart::Migrate(store)) => {
                let options = window_options(cx, true);
                let kernel_store = store.clone();
                migration::run(cx, store, options, appearance, move |cx| {
                    launch(
                        cx,
                        Ok(LocalKernel::start(kernel_store, migrated_login_shell)?),
                    );
                    Ok(())
                });
            }
            Ok(LocalStart::InUse(reason)) | Err(reason) => {
                log::error!("the local host did not start: {reason}");
                launch(cx, Err(reason))
            }
        }
    });
}
