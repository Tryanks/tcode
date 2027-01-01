use super::*;

pub(super) type Posted = Box<dyn FnOnce(&mut ApplicationContext<'_>) + Send>;
type Hook = Box<dyn FnMut(&mut ApplicationContext<'_>, ApplicationEvent)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ApplicationEvent {
    Started,
    Resumed,
    Suspended,
    LowMemory,
    WindowOpened(WindowId),
    WindowClosed(WindowId),
    Exiting,
}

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

    pub fn run(self, windows: Vec<WindowSpec>) -> Result<(), String> {
        let events = EventLoop::<HostEvent>::with_user_event()
            .build()
            .map_err(|e| e.to_string())?;
        self.launch(events, windows)
    }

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

#[derive(Clone)]
pub struct ApplicationProxy(pub(super) EventLoopProxy<HostEvent>);

impl ApplicationProxy {
    pub fn new(events: &EventLoop<HostEvent>) -> Self {
        Self(events.create_proxy())
    }

    pub fn post(
        &self,
        work: impl FnOnce(&mut ApplicationContext<'_>) + Send + 'static,
    ) -> Result<(), Gone> {
        self.0
            .send_event(HostEvent(Message::Application(Box::new(work))))
            .map_err(|_| Gone)
    }

    pub fn open(&self, create: impl FnOnce() -> WindowSpec + Send + 'static) -> Result<(), Gone> {
        self.post(move |cx| cx.open(create()))
    }

    pub fn quit(&self) -> Result<(), Gone> {
        self.0
            .send_event(HostEvent(Message::Quit))
            .map_err(|_| Gone)
    }
}

pub struct ApplicationContext<'a> {
    host: &'a mut Host,
    pub events: &'a ActiveEventLoop,
}

impl ApplicationContext<'_> {
    pub fn proxy(&self) -> ApplicationProxy {
        ApplicationProxy(self.host.proxy.clone())
    }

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
