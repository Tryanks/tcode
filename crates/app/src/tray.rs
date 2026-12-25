use crate::local_threads::{LocalThreads, Watch};
use crate::{MainWindow, Stop};
use gpui::{App, Global, QuitMode, Task};

mod menu;
use menu::{Action, Menu};

#[cfg_attr(target_os = "macos", path = "tray/macos.rs")]
#[cfg_attr(target_os = "windows", path = "tray/windows.rs")]
#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows")),
    path = "tray/linux.rs"
)]
mod native;

#[cfg(target_os = "linux")]
pub(crate) use native::activate;
#[cfg(not(target_os = "macos"))]
pub(crate) use native::{in_front, raise_running};

enum Event {
    Available(bool),
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    Lost,
    #[cfg(not(target_os = "macos"))]
    Clicked,
    Chosen(Action),
}

struct Tray {
    icon: native::Icon,
    available: bool,
    shown: Menu,
    threads: LocalThreads,
    watch: Option<(Watch, Task<()>)>,
    _events: Task<()>,
}

impl Global for Tray {}

pub(crate) fn keeps_running(cx: &App) -> bool {
    cx.try_global::<Tray>().is_some_and(|tray| tray.available)
}

pub(crate) fn remove(cx: &mut App) {
    if cx.has_global::<Tray>() {
        drop(cx.remove_global::<Tray>());
        cx.set_quit_mode(QuitMode::Default);
    }
}

pub(crate) fn sync(cx: &mut App) {
    if !tcode_ui::tray_enabled(cx) {
        remove(cx);
        return;
    }
    if !cx.has_global::<Tray>() {
        let (events, received) = async_channel::unbounded();
        let icon = match native::Icon::new(events) {
            Ok(icon) => icon,
            Err(error) => {
                log::error!("the tray icon could not be shown: {error}");
                return;
            }
        };
        let events = cx.spawn(async move |cx| {
            while let Ok(event) = received.recv().await {
                cx.update(|cx| handle(event, cx));
            }
        });
        cx.set_global(Tray {
            icon,
            available: false,
            shown: Menu::default(),
            threads: LocalThreads::default(),
            watch: None,
            _events: events,
        });
    }
    if cx.global::<Tray>().watch.is_none()
        && let Some(mux) = MainWindow::local_mux(cx)
    {
        match Watch::open(&mux) {
            Ok(watch) => {
                let events = watch.events();
                let follow = cx.spawn(async move |cx| {
                    while let Ok(envelope) = events.recv().await {
                        cx.update(|cx| {
                            if !cx.has_global::<Tray>() {
                                return;
                            }
                            let threads = &mut cx.global_mut::<Tray>().threads;
                            threads.apply(envelope.event);
                            while let Ok(envelope) = events.try_recv() {
                                threads.apply(envelope.event);
                            }
                            refresh(cx);
                        });
                    }
                });
                cx.global_mut::<Tray>().watch = Some((watch, follow));
            }
            Err(error) => log::error!("the tray could not read this machine's threads: {error}"),
        }
    }
    refresh(cx);
}

pub(crate) fn start(cx: &mut App) -> bool {
    sync(cx);
    cx.has_global::<Tray>()
}

pub(crate) fn restart_to_update(cx: &App) {
    if let Some((watch, _)) = cx.try_global::<Tray>().and_then(|tray| tray.watch.as_ref()) {
        watch.restart_to_update();
    }
}

fn refresh(cx: &mut App) {
    let tray = cx.global_mut::<Tray>();
    let menu = Menu::new(&tray.threads);
    if menu != tray.shown {
        tray.icon.show(&menu);
        tray.shown = menu;
    }
}

fn set_available(available: bool, cx: &mut App) {
    if !cx.has_global::<Tray>() {
        return;
    }
    cx.global_mut::<Tray>().available = available;
    cx.set_quit_mode(if available {
        QuitMode::Explicit
    } else {
        QuitMode::Default
    });
}

fn handle(event: Event, cx: &mut App) {
    match event {
        Event::Available(available) => set_available(available, cx),
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        Event::Lost => {
            set_available(false, cx);
            if MainWindow::shell(cx).is_none() {
                MainWindow::show(cx);
            }
        }
        #[cfg(not(target_os = "macos"))]
        Event::Clicked => MainWindow::toggle(cx),
        Event::Chosen(Action::Open) => MainWindow::show(cx),
        Event::Chosen(Action::Thread(id)) => MainWindow::with_local(cx, move |_, store, cx| {
            store.update(cx, |store, cx| store.show_thread(id, cx));
        }),
        Event::Chosen(Action::NewThread(id)) => {
            let Some(root) = cx
                .try_global::<Tray>()
                .and_then(|tray| tray.threads.project(&id))
                .map(|project| project.root.clone())
            else {
                return;
            };
            MainWindow::with_local(cx, move |_, store, cx| {
                store.update(cx, |store, cx| store.start_draft(id, root, cx));
            });
        }
        Event::Chosen(Action::NewQuickThread) => MainWindow::with_local(cx, |_, store, cx| {
            store.update(cx, |store, cx| store.start_scratch_draft(cx));
        }),
        Event::Chosen(Action::Settings) => MainWindow::with_local(cx, |shell, _, cx| {
            let window_state = shell.read(cx).window_state();
            window_state.update(cx, |state, cx| {
                state.open_settings_on(tcode_ui::store::HostKey::Local, cx)
            });
        }),
        Event::Chosen(Action::RestartToUpdate) => {
            let Some((threads, continues)) = cx
                .try_global::<Tray>()
                .map(|tray| (tray.threads.at_work(), tray.threads.continues_on_restart()))
            else {
                return;
            };
            crate::stop(Stop::Update, threads, continues, cx);
        }
        Event::Chosen(Action::Quit) => crate::request_quit(cx),
    }
}
