use crate::session::{Notification, SystemRequest};
use crate::{
    scene::{Component, Decorate, IntoWidget, block, stroke},
    session::{Access, ClientUi, Model, ModelCx, Page, Surface, SurfaceAccess},
};
use fuju::{
    App, Button, Edges, Event, KeyInput, KeyMatch, Modifiers, Point, PointerKind, Rect, Size,
    Touch, WindowRequest,
};
use smol_str::SmolStr;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{cell::RefCell, rc::Rc, time::Duration};

#[derive(Default)]
struct System {
    url: Option<String>,
    shown: Vec<Notification>,
    dismissed: Vec<SmolStr>,
    delivered: std::collections::HashSet<SmolStr>,
}
impl System {
    fn receive(&mut self, request: SystemRequest) {
        match request {
            SystemRequest::Url(url) => self.url = Some(url),
            SystemRequest::Notify(note) => {
                self.delivered.insert(note.tag.clone());
                self.shown.push(note);
            }
            SystemRequest::Withdraw(tag) => {
                self.delivered.remove(&tag);
                self.dismissed.push(tag);
            }
            _ => {}
        }
    }
}

thread_local! {
    static RUNNING: Arc<()> = Arc::new(());
    static PAUSED: RefCell<Option<async_channel::Receiver<()>>> = const { RefCell::new(None) };

}

pub(crate) fn hold_background() -> async_channel::Sender<()> {
    let (resume, gate) = async_channel::bounded(1);
    PAUSED.with(|paused| paused.replace(Some(gate)));
    resume
}

pub(super) async fn start_job() -> Arc<()> {
    let gate = PAUSED.with(|paused| paused.borrow().clone());
    if let Some(gate) = gate {
        let _ = gate.recv().await;
    }
    RUNNING.with(Arc::clone)
}

const FRAME: Duration = Duration::from_millis(16);

type Root = Option<(crate::session::ModelId, Rc<dyn Fn(&mut fuju::Ui)>)>;
pub(crate) struct Driver {
    root: fuju::State<Root>,
    app: App,
    page: Page,
    awake: Arc<AtomicBool>,
    system: Rc<RefCell<System>>,
    clipboard: Option<String>,
    clipboard_image: Option<Vec<u8>>,
    title: Option<String>,
    retained: Vec<Box<dyn std::any::Any>>,
}

impl Driver {
    pub(crate) fn new() -> Self {
        Self::with_fonts(fuju::TestFonts)
    }
    pub(crate) fn with_fonts(fonts: impl fuju::TextSystem + 'static) -> Self {
        let mut page = None;
        let mut app = App::with_text_system(fonts, |ui| page = Some(Page::attach(ui)));
        let root = app.mount(|ui| {
            let root = ui.state(None::<(crate::session::ModelId, Rc<dyn Fn(&mut fuju::Ui)>)>);
            ui.compose(
                move |rx| root.cloned(rx),
                |branch, active| {
                    if let Some((id, build)) = active {
                        branch.once(id, move |ui| build(ui));
                    }
                },
            );
            root
        });
        let awake = Arc::new(AtomicBool::new(false));
        let ready = awake.clone();
        let thread = std::thread::current();
        app.set_waker(move || {
            ready.store(true, Ordering::Release);
            thread.unpark();
        });
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        app.set_editing_convention(fuju::EditingConvention::Apple);
        app.advance(Duration::ZERO);
        let page = page.unwrap();
        let system = Rc::new(RefCell::new(System::default()));
        let log = system.clone();
        page.update(|_, cx| {
            cx.on_system_request(move |req| log.borrow_mut().receive(req));
            cx.set_global(crate::session::files::Prompts::default());
        });
        Self {
            app,
            root,
            awake,
            retained: Vec::new(),
            page,
            system,
            clipboard: None,
            clipboard_image: None,
            title: None,
        }
    }
    pub(crate) fn saving(&self) -> bool {
        use crate::session::files::{Picker, Prompts};
        self.inspect(|cx| matches!(&cx.global::<Prompts>().0, Some((Picker::Save { .. }, _))))
    }
    pub(crate) fn choose_destination(&mut self, path: std::path::PathBuf) {
        use crate::session::files::{Picker, Prompts};
        self.with_client(|cx| {
            let (picker, answer) = cx
                .default_global::<Prompts>()
                .0
                .take()
                .expect("opened file prompt");
            let (directory, name) = match picker {
                Picker::Save { directory, name } => (directory, name),
                #[cfg(feature = "native-dialogs")]
                Picker::Folder(_) | Picker::Attachments => panic!("expected save panel"),
            };
            assert!(!name.is_empty());
            answer.try_send(vec![directory.join(path)]).unwrap();
        });
        self.flush();
    }
    #[cfg(feature = "native-dialogs")]
    pub(crate) fn choose_attachments(&mut self, paths: Vec<std::path::PathBuf>) {
        use crate::session::files::{Picker, Prompts};
        self.with_client(|cx| {
            let (Picker::Attachments, answer) = cx
                .default_global::<Prompts>()
                .0
                .take()
                .expect("opened file prompt")
            else {
                panic!("expected multiple attachments")
            };
            answer.try_send(paths).unwrap();
        });
        self.flush();
    }
    pub(crate) fn opened_url(&self) -> Option<String> {
        self.system.borrow().url.clone()
    }
    pub(crate) fn shown_system_notifications(&self) -> Vec<Notification> {
        self.system.borrow().shown.clone()
    }
    pub(crate) fn delivered_system_notifications(&self) -> std::collections::HashSet<SmolStr> {
        self.system.borrow().delivered.clone()
    }
    pub(crate) fn dismissed_system_notifications(&self) -> Vec<SmolStr> {
        self.system.borrow().dismissed.clone()
    }

    pub(crate) fn with_client<R>(&mut self, f: impl FnOnce(&mut ClientUi) -> R) -> R {
        self.update(|_, cx| f(cx))
    }
    pub(crate) fn model<T>(&mut self, build: impl FnOnce(&mut ModelCx<T>) -> T) -> Model<T> {
        self.page.update(|_, cx| cx.model(build))
    }

    pub(crate) fn mount<T: Component>(
        &mut self,
        build: impl FnOnce(&mut Surface, &mut ModelCx<T>) -> T,
    ) -> (Model<T>, &mut Driver) {
        let owner = self.update(|surface, cx| cx.model(|cx| build(surface, cx)));
        let page = self.page.clone();
        self.app.mount(|ui| page.bind_commands(ui));
        let mounted = owner.clone();
        self.app.update(|cx| {
            self.root.update(cx, |slot| {
                *slot = Some((owner.id(), Rc::new(move |ui| mounted.mount(ui, &page))))
            })
        });
        (owner, self)
    }

    pub(crate) fn unmount(&mut self) {
        self.app
            .update(|cx| self.root.update(cx, |slot| *slot = None));
        self.flush();
    }

    pub(crate) fn keep<T: 'static>(&mut self, value: T) {
        self.retained.push(Box::new(value));
    }
    pub(crate) fn set_clipboard(&mut self, text: String) {
        self.clipboard = Some(text);
        self.clipboard_image = None;
    }
    pub(crate) fn window_title(&self) -> Option<String> {
        self.title.clone()
    }

    pub(crate) fn click_count(&mut self, position: Point, count: u8) {
        let button = Button::Primary;
        let modifiers = Modifiers::default();
        self.app.pointer_event(
            PointerKind::Mouse,
            count,
            Event::PointerDown {
                position,
                button,
                modifiers,
            },
        );
        self.flush();
        self.app.pointer_event(
            PointerKind::Mouse,
            count,
            Event::PointerUp {
                position,
                button,
                modifiers,
            },
        );
        self.flush();
    }

    pub(crate) fn empty_window(&mut self) -> &mut Driver {
        self.mount(|_, _| EmptyRoot).1
    }
}

impl Access for Driver {
    fn inspect<R>(&self, f: impl FnOnce(&ClientUi) -> R) -> R {
        self.page.inspect(|_, cx| f(cx))
    }
    fn change<R>(&mut self, f: impl FnOnce(&mut ClientUi) -> R) -> R {
        self.update(|_, cx| f(cx))
    }
}

impl SurfaceAccess for Driver {
    fn on_surface<R>(&mut self, f: impl FnOnce(&mut Surface, &mut ClientUi) -> R) -> R {
        self.update(f)
    }
}

impl Driver {
    pub(crate) fn update<R>(&mut self, f: impl FnOnce(&mut Surface, &mut ClientUi) -> R) -> R {
        let result = self.page.update(f);
        self.flush();
        result
    }

    pub(crate) fn advance(&mut self, dt: Duration) {
        self.app.advance(dt);
        self.flush();
    }

    pub(crate) fn until<T>(&mut self, mut ready: impl FnMut(&Driver) -> Option<T>) -> T {
        loop {
            self.flush();
            if let Some(value) = ready(self) {
                return value;
            }
            std::thread::park();
        }
    }

    pub(crate) fn flush(&mut self) {
        for pass in 0.. {
            assert!(pass < 1024, "the UI event queue did not settle");
            self.awake.store(false, Ordering::Release);
            self.app.flush();
            let requests = self.app.take_window_requests();
            if requests.is_empty() && !self.awake.load(Ordering::Acquire) {
                if RUNNING.with(|jobs| Arc::strong_count(jobs) == 1) {
                    break;
                }
                std::thread::park();
                continue;
            }
            for request in requests {
                match request {
                    WindowRequest::WriteClipboard { text, reply, .. } => {
                        self.clipboard = Some(text);
                        self.clipboard_image = None;
                        if let Some(reply) = reply {
                            reply.resolve(&mut self.app, true);
                        }
                    }
                    WindowRequest::ReadClipboard { reply, .. } => {
                        reply.resolve(&mut self.app, self.clipboard.clone());
                    }
                    WindowRequest::Focus => self.app.update_window(|w| w.focused = true),
                    WindowRequest::Title(title) => self.title = Some(title),
                    WindowRequest::WriteClipboardPng { png, reply } => {
                        self.clipboard = None;
                        self.clipboard_image = Some(png);
                        reply.resolve(&mut self.app, true);
                    }
                    WindowRequest::Fullscreen(value) => {
                        self.app.update_window(|info| info.fullscreen = value)
                    }
                    _ => {}
                }
            }
        }
    }

    pub(crate) fn semantics(&mut self) -> Vec<fuju::SemanticNode> {
        self.flush();
        self.app.semantics()
    }

    pub(crate) fn access(&mut self, name: &str, action: fuju::AccessAction) -> bool {
        let node = self
            .semantics()
            .into_iter()
            .find(|n| n.name == name)
            .expect("named accessible control");
        let result = self.app.access(node.id, action);
        self.flush();
        result
    }
    pub(crate) fn text_input(&self) -> Option<fuju::TextInputState> {
        self.app.text_input(self.app.focused()?)
    }
    pub(crate) fn scene(&mut self) -> fuju::Scene {
        self.app.scene()
    }
    pub(crate) fn clipboard_text(&self) -> Option<String> {
        self.clipboard.clone()
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub(crate) fn clipboard_png(&self) -> Option<&[u8]> {
        self.clipboard_image.as_deref()
    }

    pub(crate) fn bounds(&self, selector: &str) -> Option<Rect> {
        self.app.find(selector).and_then(|id| self.app.bounds(id))
    }

    pub(crate) fn visible_bounds(&self, selector: &str) -> Option<Rect> {
        let rect = self.app.geometry(self.app.find(selector)?)?.visible;
        (!rect.is_empty()).then_some(rect)
    }

    pub(crate) fn resize(&mut self, size: Size) {
        self.app.resize(size, self.app.scale());
        self.flush();
    }

    pub(crate) fn event(&mut self, event: Event) -> bool {
        let handled = self.app.event(event);
        if let Some(value) = self.app.take_clipboard() {
            self.clipboard = Some(value);
        }
        self.flush();
        handled
    }

    pub(crate) fn drop_files(&mut self, position: Point, paths: Vec<std::path::PathBuf>) {
        self.app.drop_files(paths, position);
        self.flush();
    }
    pub(crate) fn drag_files(&mut self, position: Point, paths: Vec<std::path::PathBuf>) {
        self.app.drag_external(fuju::DragData::new(paths), position);
        self.flush();
    }
    pub(crate) fn cancel_drag(&mut self) {
        self.app.cancel_drag();
        self.flush();
    }
    pub(crate) fn set_reduce_motion(&mut self, enabled: bool) {
        self.app
            .update_window(|info| info.preferences.reduce_motion = enabled);
        self.flush();
    }
    pub(crate) fn set_active(&mut self, active: bool) {
        self.app.update_window(|w| w.focused = active);
        self.flush();
    }
    pub(crate) fn set_scale(&mut self, scale: f32) {
        self.app.resize(self.app.window_info().size, scale);
        self.flush();
    }
    pub(crate) fn wheel(&mut self, position: Point, delta: Point, phase: Option<Touch>) {
        self.app.wheel(
            position,
            delta,
            Modifiers::default(),
            phase.map_or(fuju::WheelInput::Notch, fuju::WheelInput::Trackpad),
        );
        self.flush();
    }
    pub(crate) fn frame(&mut self) -> bool {
        let asked = self.page.inspect(|w, _| w.animating());
        self.advance(FRAME);
        self.app.scene();
        self.flush();
        asked
    }
    pub(crate) fn press(&mut self, position: Point, button: Button, modifiers: Modifiers) {
        self.app.pointer_event(
            PointerKind::Mouse,
            1,
            Event::PointerDown {
                position,
                button,
                modifiers,
            },
        );
        self.flush();
    }

    pub(crate) fn release(&mut self, position: Point, button: Button, modifiers: Modifiers) {
        self.app.pointer_event(
            PointerKind::Mouse,
            1,
            Event::PointerUp {
                position,
                button,
                modifiers,
            },
        );
        self.flush();
    }

    pub(crate) fn click_at(&mut self, position: Point, modifiers: Modifiers) {
        self.press(position, Button::Primary, modifiers);
        self.release(position, Button::Primary, modifiers);
    }

    pub(crate) fn move_to(&mut self, position: Point, modifiers: Modifiers) {
        if self.app.modifiers() != modifiers {
            self.event(Event::ModifiersChanged(modifiers));
        }
        self.event(Event::PointerMove(position));
    }

    pub(crate) fn keys(&mut self, description: &str) {
        for name in description.split_ascii_whitespace() {
            let spec = stroke(name);
            let modifiers = spec.resolved_modifiers(self.app.editing_convention());
            let key = match spec.key {
                KeyMatch::Logical(s) | KeyMatch::Unmodified(s) | KeyMatch::Physical(s) => s,
            };
            let mut input = KeyInput::press(&key, modifiers);
            input.unmodified = Some(key.clone());
            if key.chars().count() == 1 && !modifiers.ctrl && !modifiers.meta {
                input.text = Some(key.clone());
            }
            let handled = self.app.key_input(input.clone());
            if !handled && let Some(text) = input.text.clone() {
                self.event(Event::Text(text));
            }
            input.down = false;
            self.app.key_input(input);
            if let Some(value) = self.app.take_clipboard() {
                self.clipboard = Some(value);
            }
            self.flush();
        }
    }

    pub(crate) fn type_text(&mut self, text: &str) {
        self.event(Event::Text(text.to_owned()));
    }

    pub(crate) fn dispatch_action<A: 'static>(&mut self, action: A) {
        self.app.action(action);
        self.flush();
    }

    pub(crate) fn contact(&mut self, id: u64, phase: Touch, position: Point) {
        self.app.touch(id, phase, position);
        self.flush();
    }
}

pub(crate) fn draw(cx: &mut Driver) {
    cx.page.update(|window, _| window.refresh());
    cx.advance(Duration::ZERO);
    cx.app.scene();
    cx.flush();
}

pub(crate) fn draw_settled(cx: &mut Driver) {
    draw(cx);
    for frame in 0.. {
        if !cx.page.inspect(|window, _| window.animating()) {
            break;
        }
        assert!(frame < 600, "the UI did not settle after 600 frames");
        cx.advance(FRAME);
        cx.app.scene();
        cx.flush();
    }
}

pub(crate) fn click_draw(cx: &mut Driver, selector: &str) {
    let center = cx.bounds(selector).expect(selector).center();
    cx.click_at(center, Modifiers::default());
    draw(cx);
}

pub(crate) fn click(cx: &mut Driver, selector: &str) {
    click_draw(cx, selector);
    draw_settled(cx);
}

pub(crate) fn touch(cx: &mut Driver, id: u64, phase: Touch, position: Point) {
    cx.contact(id, phase, position);
    draw(cx);
}

pub(crate) fn tap(cx: &mut Driver, id: u64, position: Point) {
    touch(cx, id, Touch::Start, position);
    touch(cx, id, Touch::End, position);
}

pub(crate) fn long_press(cx: &mut Driver, selector: &str) {
    let center = cx.bounds(selector).expect(selector).center();
    long_press_at(cx, center)
}

pub(crate) fn long_press_at(cx: &mut Driver, position: Point) {
    touch(cx, 1, Touch::Start, position);
    let duration = cx.app.gesture_settings().long_press;
    cx.advance(duration + Duration::from_millis(1));
    draw(cx);
    touch(cx, 1, Touch::End, position);
}

pub(crate) fn assert_shown(cx: &mut Driver, selectors: &[&str]) {
    for selector in selectors {
        assert!(cx.bounds(selector).is_some(), "expected {selector}");
    }
}

pub(crate) fn resize(cx: &mut Driver, width: f32, height: f32) {
    cx.resize(Size::new(width, height));
    draw(cx);
}

pub(crate) fn resize_phone(cx: &mut Driver) {
    resize(cx, 393., 852.);
}
pub(crate) fn resize_desktop(cx: &mut Driver) {
    resize(cx, 1200., 800.);
}
pub(crate) fn occlude(cx: &mut Driver, insets: Edges) {
    cx.app.update_window(|info| info.keyboard = insets);
    cx.flush();
}

pub(crate) const SELECT_ALL: &str = if cfg!(target_os = "macos") {
    "cmd-a"
} else {
    "ctrl-a"
};
pub(crate) struct EmptyRoot;
impl Component for EmptyRoot {
    fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
        block().fill()
    }
}
pub(crate) fn draw_ticks(cx: &mut Driver, ticks: usize) {
    for _ in 0..ticks {
        cx.advance(FRAME);
        draw(cx);
    }
}
