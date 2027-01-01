#[cfg(any(feature = "native-dialogs", test))]
pub(crate) mod files;
mod focus;
mod model;
pub use focus::{Focus, Focusable, WeakFocus};
mod surface;

pub use model::{Access, Emits, Model, ModelCx, ModelId, Subscription, SurfaceAccess, WeakModel};
pub use smol::Task;
pub(crate) use surface::Projection;
pub use surface::Surface;

use crate::time::Clock;
use fuju::{Addr, Cx, Gone, Rx, Ui, WindowHandle};
use model::{Models, Services};
use smol::LocalExecutor;
use std::{
    cell::RefCell,
    collections::VecDeque,
    future::{Future, pending},
    rc::{Rc, Weak},
};

type Work = Box<dyn FnOnce(&mut Surface, &mut ClientUi)>;
type Command = Box<dyn FnOnce(&mut Cx)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Haptic {
    LongPress,
    Threshold,
    Selection,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SystemRequest {
    Haptic(Haptic),
    #[cfg(any(target_os = "android", target_os = "ios"))]
    DarkAppearance(bool),
    #[cfg(target_os = "ios")]
    PasteControl(fuju::NodeId),
    Bell,
    Url(String),
    Reveal(std::path::PathBuf),
    Open(std::path::PathBuf),
    Notify(Notification),
    Withdraw(SmolStr),
}

use smol_str::SmolStr;

#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    pub tag: SmolStr,
    pub title: SmolStr,
    pub body: SmolStr,
}

#[derive(Clone)]
struct System(Rc<dyn Fn(SystemRequest)>);

#[derive(Debug, Clone, Copy)]
pub(crate) enum WindowAction {
    Move,
    Zoom,
    Minimize,
    Attention,
}

pub struct ClientUi {
    pub(crate) drag_owner: Option<ModelId>,
    popups: Rc<RefCell<std::collections::HashMap<fuju::NodeId, bool>>>,
    models: Models,
    services: Services,
    pub(crate) local: Rc<LocalExecutor<'static>>,
    clock: Clock,
    page: AsyncUi,
    work: VecDeque<Work>,
    commands: Vec<Command>,
    window: WindowHandle,
    reduce_motion: bool,
    scheme: fuju::ColorScheme,
    pub convention: fuju::EditingConvention,
    pub(crate) commands_ui: crate::scene::Commands,
    pub(crate) propagation: crate::scene::Propagation,
}

pub struct Session {
    pub surface: Surface,
    pub client: ClientUi,
    wake: Addr<()>,
    scheduled: bool,
}

#[derive(Clone)]
pub struct Page(Rc<RefCell<Session>>);

#[derive(Clone)]
pub struct AsyncUi(Weak<RefCell<Session>>);

impl Page {
    #[cfg(feature = "native")]
    pub fn native(ui: &mut Ui, send: impl Fn(SystemRequest) + 'static) -> Self {
        let page = Self::attach(ui);
        page.update(|_, cx| {
            crate::pasteboard::native(cx);
            cx.on_system_request(send);
        });
        page
    }

    #[cfg(feature = "browser")]
    pub fn browser(
        ui: &mut Ui,
        browser: fuju::remote::Browser,
        send: impl Fn(SystemRequest) + 'static,
        fetch: impl AsyncFn(String) -> Result<Vec<u8>, String> + 'static,
    ) -> Self {
        let page = Self::attach(ui);
        page.update(|_, cx| {
            let fetch = Rc::new(fetch);
            cx.set_global(crate::store::images::Download(Rc::new(move |url| {
                let fetch = fetch.clone();
                Box::pin(async move { fetch(url).await })
            })));
            cx.on_system_request(send);
            crate::pasteboard::browser(cx, browser.clone());
            cx.set_global(browser);
        });
        page
    }

    pub fn attach(ui: &mut Ui) -> Self {
        let window = ui.window();
        let info = window.info();
        let fonts = ui.peek(|rx| window.text_system().cloned(rx));
        let initial = ui.peek(|rx| info.get(rx));
        let local = Rc::new(LocalExecutor::new());
        let page = Self(Rc::new_cyclic(|weak: &Weak<RefCell<Session>>| {
            let receiver = weak.clone();
            let wake = ui.inbox(move |cx, ()| {
                if let Some(page) = receiver.upgrade() {
                    let mut session = page.borrow_mut();
                    session.scheduled = false;
                    session.flush(cx);
                }
            });
            let client = ClientUi {
                drag_owner: None,
                popups: Default::default(),
                models: Models::default(),
                services: Services::default(),
                local: local.clone(),
                clock: Clock::new(ui.clock()),
                page: AsyncUi(weak.clone()),
                work: VecDeque::new(),
                commands: Vec::new(),
                window,
                reduce_motion: initial.preferences.reduce_motion,
                scheme: initial.preferences.colors,
                convention: initial.convention,
                commands_ui: Default::default(),
                propagation: Default::default(),
            };
            RefCell::new(Session {
                surface: Surface::new(initial, window, fonts),
                client,
                wake,
                scheduled: false,
            })
        }));
        page.update(|_, client| {
            let environment = client.model(|_| initial);
            client.set_global(environment);
        });
        let input = page.clone();
        ui.root().on_capture(move |cx, event| {
            if matches!(event, fuju::Event::DragFinished { .. }) {
                input.event(cx, |_, client| {
                    if let Some(owner) = client.drag_owner.take() {
                        client.invalidate(owner);
                        crate::motion::drag_ghost::refresh(client);
                    }
                });
            }
            if let Some(info) = cx.event_info() {
                let mut session = input.0.borrow_mut();
                let surface = &mut session.surface;
                surface.mouse = info.position;
                surface.modifiers = info.modifiers;
                match event {
                    fuju::Event::PointerDown { .. } | fuju::Event::Touch { .. } => {
                        surface.keyboard = false;
                        surface.touch = info.pointer == fuju::PointerKind::Touch;
                    }
                    fuju::Event::Drag {
                        phase: fuju::DragPhase::Over,
                        ..
                    } => {
                        crate::motion::drag_ghost::refresh(&mut session.client);
                        session.schedule();
                    }
                    fuju::Event::Key { down: true, .. } => {
                        surface.keyboard = true;
                        surface.touch = false;
                    }
                    _ => {}
                }
            }
            false
        });
        ui.task(async move { local.run(pending::<()>()).await });
        let font_owner = page.clone();
        ui.effect(
            move |rx| window.text_system().cloned(rx),
            move |cx, fonts| {
                font_owner.event(cx, |surface, _| {
                    if !Rc::ptr_eq(&surface.fonts, &fonts) {
                        surface.fonts = fonts;
                        surface.refresh();
                    }
                });
            },
        );
        let env = page.clone();
        ui.effect(
            move |rx| info.get(rx),
            move |cx, info| {
                env.event(cx, |surface, client| {
                    client.reduce_motion = info.preferences.reduce_motion;
                    client.scheme = info.preferences.colors;
                    client.convention = info.convention;
                    surface.set_info(info, client);
                });
            },
        );
        page
    }

    pub fn update<R>(&self, f: impl FnOnce(&mut Surface, &mut ClientUi) -> R) -> R {
        let mut session = self.0.borrow_mut();
        let Session {
            surface, client, ..
        } = &mut *session;
        let result = f(surface, client);
        session.drain();
        session.schedule();
        result
    }

    pub fn event<R>(&self, cx: &mut Cx, f: impl FnOnce(&mut Surface, &mut ClientUi) -> R) -> R {
        let mut session = self.0.borrow_mut();
        let Session {
            surface, client, ..
        } = &mut *session;
        let result = f(surface, client);
        session.flush(cx);
        result
    }

    pub(crate) fn project<R>(
        &self,
        rx: &Rx,
        view: &Rc<Projection>,
        build: impl FnOnce(&mut Surface, &mut ClientUi) -> R,
    ) -> R {
        let mut session = self.0.borrow_mut();
        let Session {
            surface, client, ..
        } = &mut *session;
        surface.environment.track(rx);
        view.signal.track(rx);
        let previous = surface.projection.replace(view.clone());
        let result = client.track(rx, view.owner, |cx| build(surface, cx));
        surface.projection = previous;
        session.schedule();
        result
    }

    pub(crate) fn popup(&self, view: &mut fuju::View, mode: Option<fuju::PopupMode>) {
        let popups = self.0.borrow().client.popups.clone();
        let id = view.id();
        let active = matches!(
            mode,
            Some(fuju::PopupMode::Modal | fuju::PopupMode::NonModal)
        );
        if let Some(flag) = popups.borrow_mut().get_mut(&id) {
            *flag = active;
            return;
        }
        if !active {
            return;
        }
        popups.borrow_mut().insert(id, true);
        view.on_dispose(move || {
            popups.borrow_mut().remove(&id);
        });
    }

    pub fn inspect<R>(&self, f: impl FnOnce(&Surface, &ClientUi) -> R) -> R {
        let session = self.0.borrow();
        f(&session.surface, &session.client)
    }
}

impl Session {
    fn schedule(&mut self) {
        if !self.scheduled
            && (self.client.models.active()
                || !self.client.commands.is_empty()
                || !self.client.work.is_empty()
                || self.surface.has_pending())
        {
            self.scheduled = self.wake.send(()).is_ok();
        }
    }

    fn drain(&mut self) {
        let Self {
            surface, client, ..
        } = self;
        loop {
            client.deliver(surface);
            client.collect();
            if let Some(f) = client.work.pop_front() {
                f(surface, client);
            } else if !client.models.has_events() {
                break;
            }
        }
    }

    fn flush(&mut self, cx: &mut Cx) {
        self.drain();
        let Self {
            surface, client, ..
        } = self;
        client.models.publish(cx);
        surface.publish(cx, client);
        for command in client.commands.drain(..) {
            command(cx);
        }
    }
}

impl ClientUi {
    pub fn page(&self) -> AsyncUi {
        self.page.clone()
    }

    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    pub(crate) fn has_active_drag(&self) -> bool {
        self.drag_owner.is_some()
    }

    pub(crate) fn has_open_popup(&self) -> bool {
        self.popups.borrow().values().any(|active| *active)
    }

    pub fn window_info(&self) -> fuju::WindowInfo {
        *self.global::<Model<fuju::WindowInfo>>().read(self)
    }

    pub fn active(&self) -> bool {
        let info = self.window_info();
        info.focused && !info.occluded && !info.suspended
    }

    pub fn activate(&mut self) {
        self.request(|window, cx| window.request(cx, fuju::WindowRequest::Focus));
    }
    pub fn request_close(&mut self) {
        self.request(|window, cx| window.request_close(cx));
    }

    pub fn color_scheme(&self) -> fuju::ColorScheme {
        self.scheme
    }
    pub fn reduce_motion(&self) -> bool {
        self.reduce_motion
    }

    pub fn spawn<R: 'static>(&self, f: impl AsyncFnOnce(&mut AsyncUi) -> R + 'static) -> Task<R> {
        let mut cx = self.page();
        self.local.spawn(async move { f(&mut cx).await })
    }

    pub fn queue(&mut self, f: impl FnOnce(&mut Surface, &mut ClientUi) + 'static) {
        self.work.push_back(Box::new(f))
    }

    pub fn defer(&mut self, f: impl FnOnce(&mut ClientUi) + 'static) {
        self.queue(|_, cx| f(cx))
    }

    pub(crate) fn worker<T: Send + 'static>(
        &self,
        task: impl Future<Output = T> + Send + 'static,
    ) -> Task<T> {
        #[cfg(test)]
        {
            self.local.spawn(task)
        }
        #[cfg(not(test))]
        {
            background(task)
        }
    }

    pub fn is_browser(&self) -> bool {
        #[cfg(feature = "browser")]
        {
            self.has_global::<fuju::remote::Browser>()
        }
        #[cfg(not(feature = "browser"))]
        {
            false
        }
    }

    pub fn on_system_request(&mut self, send: impl Fn(SystemRequest) + 'static) {
        self.set_global(System(Rc::new(send)));
    }

    pub(crate) fn haptic(&self, feedback: Haptic) {
        self.system(SystemRequest::Haptic(feedback));
    }

    pub(crate) fn system(&self, request: SystemRequest) {
        if let Some(host) = self.try_global::<System>().cloned() {
            (host.0)(request);
        }
    }

    pub fn notification_clicked(&mut self, tag: &str) {
        crate::attention::open(tag, self);
    }

    #[cfg(feature = "native")]
    pub fn native(&mut self, work: impl FnOnce(&mut fuju::native::WindowContext<'_>) + 'static) {
        self.request(move |window, cx| window.native(cx, work));
    }

    pub(crate) fn window_action(&mut self, action: WindowAction) {
        #[cfg(all(feature = "native", not(any(target_os = "android", target_os = "ios"))))]
        self.native(move |host| {
            let window = host.window;
            match action {
                WindowAction::Move => {
                    let _ = window.drag_window();
                }
                WindowAction::Zoom => window.set_maximized(!window.is_maximized()),
                WindowAction::Minimize => window.set_minimized(true),
                WindowAction::Attention => window.request_user_attention(Some(
                    fuju::native::winit::window::UserAttentionType::Informational,
                )),
            }
        });
        #[cfg(any(not(feature = "native"), target_os = "android", target_os = "ios"))]
        let _ = action;
    }

    pub fn open_url(&mut self, url: &str) {
        let url = url.to_owned();
        self.system(SystemRequest::Url(url));
    }

    pub fn open_with_system(&self, path: &std::path::Path) {
        self.system(SystemRequest::Open(path.to_owned()));
    }

    pub fn reveal_path(&self, path: &std::path::Path) {
        let path = path.to_owned();
        self.system(SystemRequest::Reveal(path));
    }

    pub fn copy_text(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.request(move |window, cx| window.copy(cx, text));
    }

    pub fn write_clipboard(
        &mut self,
        text: String,
        done: impl FnOnce(bool, &mut Surface, &mut ClientUi) + 'static,
    ) {
        let page = self.page();
        self.request(move |window, cx| {
            window.write_clipboard(cx, text, None, move |cx, written| {
                if let Some(page) = page.0.upgrade() {
                    Page(page).event(cx, |w, cx| done(written, w, cx));
                }
            })
        });
    }

    pub fn copy_png(
        &mut self,
        png: Vec<u8>,
        done: impl FnOnce(bool, &mut Surface, &mut ClientUi) + 'static,
    ) {
        let page = self.page();
        self.request(move |window, cx| {
            window.write_clipboard_png(cx, png, move |cx, written| {
                if let Some(page) = page.0.upgrade() {
                    Page(page).event(cx, |w, cx| done(written, w, cx));
                }
            })
        });
    }

    pub fn read_clipboard_text(
        &mut self,
        done: impl FnOnce(Option<String>, &mut Surface, &mut ClientUi) + 'static,
    ) {
        let page = self.page();
        self.request(move |window, cx| {
            window.read_clipboard(cx, fuju::ClipboardFormat::Text, move |cx, value| {
                if let Some(page) = page.0.upgrade() {
                    Page(page).event(cx, |w, cx| done(value, w, cx));
                }
            })
        });
    }

    pub fn after_requests(&mut self, f: impl FnOnce(&mut Surface, &mut ClientUi) + 'static) {
        let page = self.page();
        self.request(move |window, cx| {
            window.after_requests(cx, move |cx| {
                if let Some(page) = page.0.upgrade() {
                    Page(page).event(cx, f);
                }
            })
        });
    }

    pub fn request(&mut self, f: impl FnOnce(WindowHandle, &mut Cx) + 'static) {
        let window = self.window;
        self.commands.push(Box::new(move |cx| f(window, cx)));
    }
}

impl AsyncUi {
    pub fn update<R>(&self, f: impl FnOnce(&mut ClientUi) -> R) -> R {
        self.with_surface(|_, cx| f(cx))
            .expect("the page owns this task")
    }

    pub fn with_surface<R>(
        &self,
        f: impl FnOnce(&mut Surface, &mut ClientUi) -> R,
    ) -> Result<R, Gone> {
        let page = self.0.upgrade().ok_or(Gone)?;
        Ok(Page(page).update(f))
    }

    pub fn clock(&self) -> Clock {
        self.inspect(|client| client.clock().clone())
    }

    pub fn spawn<R: 'static>(&self, f: impl AsyncFnOnce(&mut AsyncUi) -> R + 'static) -> Task<R> {
        self.inspect(|client| client.spawn(f))
    }
}

impl Access for AsyncUi {
    fn inspect<R>(&self, f: impl FnOnce(&ClientUi) -> R) -> R {
        Page(self.0.upgrade().expect("the page owns this task")).inspect(|_, cx| f(cx))
    }

    fn change<R>(&mut self, f: impl FnOnce(&mut ClientUi) -> R) -> R {
        self.update(f)
    }
}

impl SurfaceAccess for AsyncUi {
    fn on_surface<R>(&mut self, f: impl FnOnce(&mut Surface, &mut ClientUi) -> R) -> R {
        self.with_surface(f).expect("the page owns this task")
    }
}

pub fn completed<T: Send + 'static>(value: T) -> Task<T> {
    smol::spawn(std::future::ready(value))
}

#[allow(
    clippy::disallowed_methods,
    reason = "the UI schedules file and decoding work independently of the host"
)]
pub async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    #[cfg(test)]
    let _job = crate::test_frames::start_job().await;
    smol::unblock(work).await
}

pub fn background<T: Send + 'static>(f: impl Future<Output = T> + Send + 'static) -> Task<T> {
    smol::spawn(f)
}

#[cfg(test)]
mod tests;
