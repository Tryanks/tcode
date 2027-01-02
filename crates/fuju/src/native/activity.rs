use super::*;
use android::{devices, environment, frame, ime};
use android_activity::{AndroidApp, AndroidAppWaker, MainEvent, PollEvent};
use ndk::native_window::NativeWindow;
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle};
use std::{
    cell::Cell,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

pub struct Window {
    surface: NativeWindow,
    wake: AndroidAppWaker,
    redraw: AtomicBool,
}

impl std::fmt::Debug for Window {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Window")
            .field("surface", &self.surface)
            .finish_non_exhaustive()
    }
}
impl HasWindowHandle for Window {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, HandleError> {
        self.surface.window_handle()
    }
}
impl HasDisplayHandle for Window {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::android())
    }
}
impl Window {
    pub fn request_redraw(&self) {
        if !self.redraw.swap(true, Ordering::AcqRel) {
            self.wake.wake();
        }
    }
}

pub struct WindowContext<'a> {
    pub window: &'a Window,
    pub app: &'a mut App,
    pub events: &'a AndroidApp,
    pub clipboard: &'a mut Clipboard,
    #[cfg(feature = "webview")]
    pub webviews: &'a mut webview::WebViews,
    pub(super) fonts: &'a mut Fonts,
    pub(super) renderer: &'a mut Renderer,
    exit: &'a Cell<bool>,
}

impl WindowContext<'_> {
    pub fn quit(&self) {
        self.exit.set(true);
    }
}

pub(super) enum Message {
    Input(input::Update),
    Back,
    Access,
    RefreshRate(f32),
    Action(accesskit::ActionRequest),
}

#[derive(Clone)]
pub(super) struct Events {
    sender: mpsc::Sender<Message>,
    wake: AndroidAppWaker,
}

impl Events {
    pub(super) fn post(&self, message: Message) {
        if self.sender.send(message).is_ok() {
            self.wake.wake();
        }
    }
}

struct Surface {
    renderer: Renderer,
    window: Arc<Window>,
    scene: Scene,
    refresh: frame::Refresh,
}

struct Activity {
    spec: WindowSpec,
    surface: Option<Surface>,
    events: Events,
    messages: mpsc::Receiver<Message>,
    clipboard: Clipboard,
    keyboard: Option<ime::Keyboard>,
    devices: devices::Devices,
    adapter: Option<accesskit_android::InjectingAdapter>,
    #[cfg(feature = "webview")]
    webviews: webview::WebViews,
    max_rate: f32,
    resumed: bool,
    exit: Cell<bool>,
}

pub fn run_android(activity: AndroidApp, mut spec: WindowSpec) -> Result<(), String> {
    let wake = activity.create_waker();
    spec.app.set_waker(move || wake.wake());
    spec.app.update_window(|info| info.focused = false);
    let (sender, messages) = mpsc::channel();
    let mut host = Activity {
        spec,
        surface: None,
        events: Events {
            sender,
            wake: activity.create_waker(),
        },
        messages,
        clipboard: Clipboard::default(),
        keyboard: None,
        devices: Default::default(),
        adapter: None,
        #[cfg(feature = "webview")]
        webviews: Default::default(),
        max_rate: 0.,
        resumed: false,
        exit: Cell::new(false),
    };
    #[cfg(feature = "webview")]
    host.webviews.set_activity(&activity);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut timeout = None;
        while !host.exit.get() {
            let mut result = Ok(());
            activity.poll_events(timeout, |event| {
                if let PollEvent::Main(event) = event {
                    result = host.handle(&activity, event);
                }
            });
            result?;
            if !host.exit.get() {
                timeout = host.service(&activity)?;
            }
        }
        host.notify(&activity, NativeEvent::Closing);
        Ok(())
    }));
    result.unwrap_or_else(|_| {
        host.spec.app.mark_failed();
        Err("Android window callback panicked".into())
    })
}

impl Activity {
    fn context<'a>(&'a mut self, activity: &'a AndroidApp) -> Option<WindowContext<'a>> {
        let surface = self.surface.as_mut()?;
        Some(WindowContext {
            window: &surface.window,
            app: &mut self.spec.app,
            events: activity,
            clipboard: &mut self.clipboard,
            #[cfg(feature = "webview")]
            webviews: &mut self.webviews,
            fonts: &mut self.spec.fonts,
            renderer: &mut surface.renderer,
            exit: &self.exit,
        })
    }

    fn notify(&mut self, activity: &AndroidApp, event: NativeEvent<'_>) {
        if let Some(mut hook) = self.spec.hook.take() {
            if let Some(mut cx) = self.context(activity) {
                hook(&mut cx, event);
            }
            self.spec.hook = Some(hook);
        }
    }

    fn refresh(&mut self, activity: &AndroidApp) {
        let Some(surface) = self.surface.as_ref() else {
            return;
        };
        let scale = activity.config().density().unwrap_or(160) as f32 / 160.;
        let w = &surface.window.surface;
        let size = Size::new(w.width() as f32 / scale, w.height() as f32 / scale);
        self.spec.app.resize(size, scale);
        let bars = self.keyboard.as_ref().and_then(|k| k.mirror.safe_area);
        environment::refresh(&mut self.spec.app, activity, bars);
        surface.window.request_redraw();
    }

    fn lifecycle(&mut self, activity: &AndroidApp, suspended: bool) -> Result<(), String> {
        if suspended == self.spec.app.window_info().suspended {
            return Ok(());
        }
        self.spec
            .app
            .update_window(|info| info.suspended = suspended);
        self.spec.app.flush();
        #[cfg(feature = "webview")]
        self.webviews.pause(suspended)?;
        if suspended {
            if let Some(s) = &mut self.surface {
                s.refresh.pause(&s.window.surface);
            }
            self.notify(activity, NativeEvent::Suspended);
        } else {
            self.notify(activity, NativeEvent::Resumed);
        }
        Ok(())
    }

    fn handle(&mut self, activity: &AndroidApp, event: MainEvent<'_>) -> Result<(), String> {
        self.notify(activity, NativeEvent::Window(&event));
        match event {
            MainEvent::InitWindow { .. } => {
                let window = Arc::new(Window {
                    surface: activity
                        .native_window()
                        .ok_or("Android did not supply its surface")?,
                    wake: activity.create_waker(),
                    redraw: AtomicBool::new(true),
                });
                if self.keyboard.is_none() {
                    self.keyboard = ime::Keyboard::new(activity, self.events.clone());
                }
                if self.adapter.is_none() {
                    self.adapter = android::accessibility::attach(activity, self.events.clone())?;
                }
                self.surface = Some(Surface {
                    renderer: Renderer::with_backend(
                        window.clone(),
                        self.spec.fonts.clone(),
                        self.spec.backend,
                    )?,
                    window,
                    scene: Scene::default(),
                    refresh: Default::default(),
                });
                self.refresh(activity);
                self.notify(activity, NativeEvent::Opened);
                self.lifecycle(activity, !self.resumed)?;
            }
            MainEvent::TerminateWindow { .. } => {
                self.lifecycle(activity, true)?;
                self.surface = None;
            }
            MainEvent::Resume { .. } | MainEvent::Pause | MainEvent::Stop => {
                self.resumed = matches!(event, MainEvent::Resume { .. });
                if self.surface.is_some() {
                    if self.resumed {
                        self.refresh(activity);
                    }
                    self.lifecycle(activity, !self.resumed)?;
                }
            }
            MainEvent::Destroy => self.exit.set(true),
            MainEvent::WindowResized { .. }
            | MainEvent::ConfigChanged { .. }
            | MainEvent::ContentRectChanged { .. }
            | MainEvent::InsetsChanged { .. } => self.refresh(activity),
            MainEvent::RedrawNeeded { .. } => {
                if let Some(s) = &self.surface {
                    s.window.request_redraw();
                }
            }
            MainEvent::LostFocus | MainEvent::GainedFocus => {
                if matches!(event, MainEvent::LostFocus) {
                    self.devices = Default::default();
                }
                self.spec
                    .app
                    .event(Event::WindowFocus(matches!(event, MainEvent::GainedFocus)));
                self.refresh(activity);
            }
            MainEvent::LowMemory => self.notify(activity, NativeEvent::LowMemory),
            MainEvent::InputAvailable => {
                if let Some(s) = &mut self.surface {
                    s.refresh.input();
                }
                self.devices
                    .drain(activity, &mut self.spec.app, &mut self.clipboard)?
            }
            _ => {}
        }
        Ok(())
    }

    fn update_access(&mut self) {
        if let Some(adapter) = &mut self.adapter {
            adapter.update_if_active(|| accessibility::update(&self.spec.app, &self.spec.title));
        }
    }

    fn receive(&mut self, activity: &AndroidApp) {
        self.spec.app.flush();
        while let Ok(message) = self.messages.try_recv() {
            match message {
                Message::Input(update) => {
                    if let Some(keyboard) = &mut self.keyboard {
                        let bars = keyboard.mirror.safe_area;
                        keyboard.mirror.receive(&mut self.spec.app, update);
                        if bars != keyboard.mirror.safe_area {
                            environment::content_area(
                                &mut self.spec.app,
                                activity,
                                keyboard.mirror.safe_area,
                            );
                        }
                    }
                }
                Message::RefreshRate(value) => self.max_rate = value,
                Message::Back => {
                    self.spec.app.go_back();
                }
                Message::Access => self.update_access(),
                Message::Action(request) => accessibility::act(&mut self.spec.app, request),
            }
        }
    }

    fn requests(&mut self, activity: &AndroidApp) -> Result<(), String> {
        for request in self.spec.app.take_window_requests() {
            let app = &mut self.spec.app;

            match request {
                WindowRequest::Title(title) => {
                    self.spec.title = title;
                    self.update_access();
                }
                WindowRequest::Fullscreen(want) => {
                    if self.keyboard.is_some() {
                        app.update_window(|info| info.fullscreen = want)
                    }
                }
                WindowRequest::Redraw => {
                    if let Some(surface) = &self.surface {
                        surface.window.request_redraw()
                    }
                }
                WindowRequest::ShowKeyboard(id) => {
                    if app.focused() == Some(id)
                        && app.input_purpose().is_some()
                        && let Some(k) = &self.keyboard
                    {
                        k.show()?;
                    }
                }
                WindowRequest::Focus => {}
                WindowRequest::RequestClose if !app.allow_close() => {}
                WindowRequest::RequestClose | WindowRequest::Close => self.exit.set(true),
                WindowRequest::Host(value) => {
                    if let Ok(work) = value.downcast::<Invoke>()
                        && let Some(mut cx) = self.context(activity)
                    {
                        work.0(&mut cx);
                    }
                }
                WindowRequest::ReadClipboard { format, reply } => {
                    self.clipboard.resolve_read(app, format, reply)
                }
                WindowRequest::WriteClipboardPng { png, reply } => {
                    reply.resolve(app, self.clipboard.write_png(&png));
                }
                WindowRequest::WriteClipboard { text, html, reply } => {
                    self.clipboard.resolve_write(app, text, html, reply)
                }
            }
        }
        Ok(())
    }

    fn service(&mut self, activity: &AndroidApp) -> Result<Option<Duration>, String> {
        self.receive(activity);
        let ready = frame::take();
        if self.spec.app.window_info().suspended || self.surface.is_none() {
            return Ok(None);
        }
        self.requests(activity)?;
        if ready
            && !self.exit.get()
            && let Some(surface) = &mut self.surface
        {
            let app = &mut self.spec.app;
            surface.window.redraw.store(false, Ordering::Release);
            app.tick();
            app.paint_current(&mut surface.scene);
            surface
                .renderer
                .render(&surface.scene, app.size(), app.scale())?;
            #[cfg(feature = "webview")]
            self.webviews.sync(&surface.window, app)?;
            if let Some(keyboard) = &mut self.keyboard {
                keyboard.sync(app)?;
            }
            self.update_access();
            self.notify(activity, NativeEvent::Presented);
            self.requests(activity)?;
        }
        let app = &self.spec.app;
        let Some(surface) = &mut self.surface else {
            return Ok(None);
        };
        if app.size().width <= 0. || app.size().height <= 0. || self.exit.get() {
            return Ok(None);
        }
        let next = app.frame_delay();
        let paint = surface.window.redraw.load(Ordering::Acquire) || next == Some(Duration::ZERO);
        if paint {
            if ready {
                surface.refresh.input();
            }
            frame::request()?;
        }
        let release = surface.refresh.sync(&surface.window.surface, self.max_rate);
        if paint {
            Ok(None)
        } else {
            Ok(next.into_iter().chain(release).min())
        }
    }
}
