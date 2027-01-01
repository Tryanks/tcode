//! Application-level lifetime for menus, background services and reopen
//! requests. A window proxy is deliberately shorter lived.
use super::*;

pub(super) type Posted = Box<dyn FnOnce(&mut ApplicationContext<'_>) + Send>;
type Hook = Box<dyn FnMut(&mut ApplicationContext<'_>, ApplicationEvent)>;

/// Notifications for the native event loop. For window input, use
/// [WindowSpec::on_event]. A surface may be recreated on Android.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ApplicationEvent {
    /// First activation, before opening the initial windows.
    Started,
    Resumed,
    Suspended,
    LowMemory,
    WindowOpened(WindowId),
    /// The surface has been dropped. Its window proxy has expired.
    WindowClosed(WindowId),
    /// Final synchronous notification. The host cannot run more posted work.
    Exiting,
}

/// Configure native application lifetime. By default the last window closes
/// the application. Use [Application::keep_alive] when a tray, a menu or a
/// background service can open another window.
#[derive(Default)]
pub struct Application {
    pub(super) keep_alive: bool,
    hook: Option<Hook>,
}

impl Application {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn keep_alive(mut self, value: bool) -> Self {
        self.keep_alive = value;
        self
    }

    pub fn on_event(
        mut self,
        handler: impl FnMut(&mut ApplicationContext<'_>, ApplicationEvent) + 'static,
    ) -> Self {
        self.hook = Some(Box::new(handler));
        self
    }

    #[cfg(not(target_os = "android"))]
    pub fn run(self, windows: Vec<WindowSpec>) -> Result<(), String> {
        let events = EventLoop::<HostEvent>::with_user_event()
            .build()
            .map_err(|e| e.to_string())?;
        self.launch(events, windows)
    }

    /// Use an existing platform-configured loop. A startup hook may open
    /// the first window even when the initial list is empty.
    pub fn launch(
        self,
        events: EventLoop<HostEvent>,
        windows: Vec<WindowSpec>,
    ) -> Result<(), String> {
        let mut host = Host {
            application: self,
            started: false,
            proxy: events.create_proxy(),
            clipboard: Clipboard::default(),
            #[cfg(target_os = "linux")]
            portal: environment::Portal::new(events.create_proxy()),
            windows: vec![],
            pending: windows.into(),
            active: false,
            error: None,
        };
        events.run_app(&mut host).map_err(|e| e.to_string())?;
        host.error.map_or(Ok(()), Err)
    }
}

/// A thread-safe address for the whole application. It remains usable when
/// the last window closes in a resident application.
#[derive(Clone)]
pub struct ApplicationProxy(pub(super) EventLoopProxy<HostEvent>);

impl ApplicationProxy {
    /// Create the address before [Application::launch], for example when
    /// installing an application delegate that handles incoming URLs.
    pub fn new(events: &EventLoop<HostEvent>) -> Self {
        Self(events.create_proxy())
    }

    /// Schedule work on the UI thread. Acceptance means the event was
    /// queued. Work still in the queue when the loop exits may be dropped.
    pub fn post(
        &self,
        work: impl FnOnce(&mut ApplicationContext<'_>) + Send + 'static,
    ) -> Result<(), Gone> {
        self.0
            .send_event(HostEvent(Message::Application(Box::new(work))))
            .map_err(|_| Gone)
    }

    /// Construct the window on the UI thread.
    pub fn open(&self, create: impl FnOnce() -> WindowSpec + Send + 'static) -> Result<(), Gone> {
        self.post(move |cx| cx.open(create()))
    }

    /// Request an orderly exit, respecting each window's close guard.
    pub fn quit(&self) -> Result<(), Gone> {
        self.0
            .send_event(HostEvent(Message::Quit))
            .map_err(|_| Gone)
    }
}

/// Short-lived UI thread access to the application and its windows.
pub struct ApplicationContext<'a> {
    host: &'a mut Host,
    pub events: &'a ActiveEventLoop,
}

impl ApplicationContext<'_> {
    pub fn proxy(&self) -> ApplicationProxy {
        ApplicationProxy(self.host.proxy.clone())
    }

    /// Set this after learning whether a tray or background service is available.
    pub fn set_keep_alive(&mut self, keep_alive: bool) {
        self.host.application.keep_alive = keep_alive;
    }

    pub fn open(&mut self, spec: WindowSpec) {
        self.host.pending.push_back(spec);
    }

    pub fn windows(&self) -> impl ExactSizeIterator<Item = WindowId> + '_ {
        self.host.windows.iter().map(|s| s.window.id())
    }

    pub fn focused_window(&self) -> Option<WindowId> {
        self.host
            .windows
            .iter()
            .find(|s| s.window.has_focus())
            .map(|s| s.window.id())
    }

    pub fn window(&mut self, id: WindowId) -> Option<WindowContext<'_>> {
        let i = self.host.windows.iter().position(|s| s.window.id() == id)?;
        Some(self.host.context(self.events, i))
    }

    pub fn quit(&self) {
        let _ = self.proxy().quit();
    }
}

impl Host {
    pub(super) fn application_event(&mut self, events: &ActiveEventLoop, event: ApplicationEvent) {
        if let Some(mut notify) = self.application.hook.take() {
            notify(&mut ApplicationContext { host: self, events }, event);
            self.application.hook = Some(notify);
        }
    }

    pub(super) fn application_work(&mut self, events: &ActiveEventLoop, work: Posted) {
        work(&mut ApplicationContext { host: self, events });
    }
}
