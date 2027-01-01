use super::*;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorScheme {
    #[default]
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub colors: ColorScheme,
    pub high_contrast: bool,
    pub reduce_motion: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowInfo {
    pub size: Size,
    pub scale: f32,
    pub safe_area: Edges,
    pub keyboard: Edges,
    pub preferences: Preferences,
    pub convention: EditingConvention,
    pub focused: bool,
    pub fullscreen: bool,
    pub maximized: bool,
    pub occluded: bool,
    pub suspended: bool,
}
impl Default for WindowInfo {
    fn default() -> Self {
        Self {
            size: Size::new(800., 600.),
            scale: 1.,
            safe_area: Edges::ZERO,
            keyboard: Edges::ZERO,
            preferences: Preferences::default(),
            convention: EditingConvention::default(),
            focused: true,
            fullscreen: false,
            maximized: false,
            occluded: false,
            suspended: false,
        }
    }
}
impl WindowInfo {
    pub fn visual_viewport(self) -> Rect {
        let a = self.safe_area;
        let b = self.keyboard;
        let left = a.left.max(b.left).max(0.).min(self.size.width);
        let top = a.top.max(b.top).max(0.).min(self.size.height);
        Rect::new(
            left,
            top,
            (self.size.width - left - a.right.max(b.right).max(0.)).max(0.),
            (self.size.height - top - a.bottom.max(b.bottom).max(0.)).max(0.),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseDecision {
    Allow,
    KeepOpen,
}

type Check = Box<dyn FnMut(&mut Cx) -> CloseDecision>;
type Guards = Vec<(ScopeId, Rc<RefCell<Check>>)>;

pub enum WindowRequest {
    Title(String),
    Fullscreen(bool),
    Focus,
    ShowKeyboard(NodeId),
    Redraw,
    ReadClipboard {
        format: ClipboardFormat,
        reply: Reply<Option<String>>,
    },
    WriteClipboardPng {
        png: Vec<u8>,
        reply: Reply<bool>,
    },
    WriteClipboard {
        text: String,
        html: Option<String>,
        reply: Option<Reply<bool>>,
    },
    RequestClose,
    Close,
    Host(Box<dyn std::any::Any>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputDevice {
    Keyboard,
    Pointer(PointerKind),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputStatus {
    pub device: Option<InputDevice>,
    pub modifiers: Modifiers,
    pub focused: Option<NodeId>,
    pub hovered: Option<NodeId>,
    pub pressed: Option<NodeId>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanOrigin {
    pub target: NodeId,
    pub position: Point,
    pub horizontal: bool,
    pub vertical: bool,
}

#[derive(Clone, Copy)]
pub struct WindowHandle {
    info: State<WindowInfo>,
    input: State<InputStatus>,
    pointer: State<Option<Point>>,
    middle: State<Option<PanOrigin>>,
    drag: State<Option<DragData>>,
    pub(super) fonts: State<Rc<dyn TextSystem>>,
    language: State<String>,
    requests: State<Vec<ui::Request>>,
}
impl WindowHandle {
    pub(crate) fn new(
        rt: &mut Runtime,
        requests: State<Vec<ui::Request>>,
        fonts: Rc<dyn TextSystem>,
    ) -> Self {
        let root = rt.root();
        Self {
            info: rt.state(root, WindowInfo::default()),
            input: rt.state(root, InputStatus::default()),
            pointer: rt.state(root, None),
            middle: rt.state(root, None),
            drag: rt.state(root, None),
            fonts: rt.state(root, fonts),
            language: rt.state(root, String::new()),
            requests,
        }
    }
    pub fn info(self) -> Read<WindowInfo> {
        self.info.read()
    }
    pub fn input(self) -> Read<InputStatus> {
        self.input.read()
    }
    pub fn pointer(self) -> Read<Option<Point>> {
        self.pointer.read()
    }
    pub fn middle_scroll(self) -> Read<Option<PanOrigin>> {
        self.middle.read()
    }
    pub fn drag(self) -> Read<Option<DragData>> {
        self.drag.read()
    }
    pub fn text_system(self) -> Read<Rc<dyn TextSystem>> {
        self.fonts.read()
    }
    pub fn language(self) -> Read<String> {
        self.language.read()
    }
    pub fn action(self, cx: &mut Cx, action: impl std::any::Any) {
        self.dispatch(cx, Box::new(action));
    }
    pub fn dispatch(self, cx: &mut Cx, action: Box<dyn std::any::Any>) {
        self.requests
            .update(cx, |q| q.push(ui::Request::FocusAction(action)));
    }
    pub fn after_requests(self, cx: &mut Cx, f: impl FnOnce(&mut Cx) + 'static) {
        self.requests
            .update(cx, |q| q.push(ui::Request::After(Box::new(f))));
    }
    pub fn request(self, cx: &mut Cx, request: WindowRequest) {
        self.requests
            .update(cx, |q| q.push(ui::Request::Window(request)));
    }
    pub fn copy(self, cx: &mut Cx, text: impl Into<String>) {
        self.request(
            cx,
            WindowRequest::WriteClipboard {
                text: text.into(),
                html: None,
                reply: None,
            },
        );
    }
    pub fn write_clipboard(
        self,
        cx: &mut Cx,
        text: impl Into<String>,
        html: Option<String>,
        done: impl FnOnce(&mut Cx, bool) + 'static,
    ) {
        let reply = Some(cx.reply(done));
        self.request(
            cx,
            WindowRequest::WriteClipboard {
                text: text.into(),
                html,
                reply,
            },
        );
    }
    pub fn write_clipboard_png(
        self,
        cx: &mut Cx,
        png: Vec<u8>,
        done: impl FnOnce(&mut Cx, bool) + 'static,
    ) {
        let reply = cx.reply(done);
        self.request(cx, WindowRequest::WriteClipboardPng { png, reply });
    }
    pub fn read_clipboard(
        self,
        cx: &mut Cx,
        format: ClipboardFormat,
        done: impl FnOnce(&mut Cx, Option<String>) + 'static,
    ) {
        let reply = cx.reply(done);
        self.request(cx, WindowRequest::ReadClipboard { format, reply });
    }
    pub fn title(self, cx: &mut Cx, title: impl Into<String>) {
        self.request(cx, WindowRequest::Title(title.into()));
    }
    pub fn fullscreen(self, cx: &mut Cx, enabled: bool) {
        self.request(cx, WindowRequest::Fullscreen(enabled));
    }
    pub fn request_close(self, cx: &mut Cx) {
        self.request(cx, WindowRequest::RequestClose);
    }
    pub fn close(self, cx: &mut Cx) {
        self.request(cx, WindowRequest::Close);
    }
}

#[derive(Default)]
pub(crate) struct WindowHost {
    pub(super) shortcuts: Option<shortcuts::ShortcutWatch>,
    requests: Vec<WindowRequest>,
    guards: Rc<RefCell<Guards>>,
}

impl Ui<'_> {
    pub fn window(&self) -> WindowHandle {
        self.tree.borrow().window
    }

    pub fn on_close_requested(&mut self, guard: impl FnMut(&mut Cx) -> CloseDecision + 'static) {
        let guards = self.tree.borrow().host.guards.clone();
        let handle: Rc<RefCell<Check>> = Rc::new(RefCell::new(Box::new(guard)));
        guards.borrow_mut().push((self.scope, handle.clone()));
        let guards = Rc::downgrade(&guards);
        self.on_dispose(move || {
            if let Some(guards) = guards.upgrade() {
                guards.borrow_mut().retain(|(_, g)| !Rc::ptr_eq(g, &handle));
            }
        });
    }
}

impl App {
    pub fn window(&self) -> WindowHandle {
        self.tree.borrow().window
    }
    pub(super) fn publish_input(&mut self) {
        let w = self.window();
        let status = InputStatus {
            device: self.pointer.device,
            modifiers: self.modifiers(),
            focused: self.focus,
            hovered: self.hover,
            pressed: self.pressed,
        };
        let point = self.pointer.present.then(|| self.pointer_position());
        let middle = self.pointer.middle;
        let drag = self.drag_data().cloned();
        self.rt.run(self.rt.root(), |cx| {
            w.input.set(cx, status);
            w.pointer.set(cx, point);
            w.middle.set(cx, middle);
            w.drag.set(cx, drag);
        });
    }
    pub fn window_info(&self) -> WindowInfo {
        let info = self.window().info();
        self.peek(|rx| info.get(rx))
    }
    pub fn update_window(&mut self, update: impl FnOnce(&mut WindowInfo)) {
        if self.rt.is_failed() {
            return;
        }
        let old = self.window_info();
        let mut next = old;
        update(&mut next);
        let size = next.size;
        if size.width < 0.
            || size.height < 0.
            || !size.width.is_finite()
            || !size.height.is_finite()
            || next.scale <= 0.
            || !next.scale.is_finite()
        {
            return;
        }
        if next == old {
            return;
        }
        if next.visual_viewport() != old.visual_viewport()
            && let Some(id) = self.focus
            && let Some(caret) = self.caret()
            && self.tree.borrow().nodes[id].viewport.intersects(caret)
            && old.visual_viewport().intersects(caret)
        {
            self.follow_caret = Some(id);
            self.tree.borrow_mut().changed = true;
        }
        if next.size != old.size || next.scale != old.scale {
            self.size = next.size;
            self.scale = next.scale;
            let mut tree = self.tree.borrow_mut();
            tree.layout_dirty |= next.size != old.size;
            tree.changed = true;
        }
        if next.convention != old.convention {
            self.apply_convention(next.convention);
        }
        self.publish_info(next);
        if next.focused != old.focused {
            self.event(Event::WindowFocus(next.focused));
        } else if next.occluded != old.occluded || next.suspended != old.suspended {
            self.sync_caret(false);
        }
    }
    pub(super) fn publish_info(&mut self, next: WindowInfo) {
        let info = self.window().info;
        self.rt.run(self.rt.root(), |cx| info.set(cx, next));
    }
    pub fn set_language(&mut self, language: impl Into<String>) {
        let value = self.window().language;
        self.rt
            .run(self.rt.root(), |cx| value.set(cx, language.into()));
    }
    pub fn allow_close(&mut self) -> bool {
        if !self.begin_input() {
            return true;
        }
        let guards = self.tree.borrow().host.guards.clone();
        let allowed = guards.borrow().iter().rev().all(|(scope, guard)| {
            self.rt.run(*scope, |cx| guard.borrow_mut()(cx)) == CloseDecision::Allow
        });
        self.flush();
        allowed
    }
    pub fn take_window_requests(&mut self) -> Vec<WindowRequest> {
        let mut t = self.tree.borrow_mut();
        std::mem::take(&mut t.host.requests)
    }
    pub(super) fn queue_window_request(&mut self, request: WindowRequest) {
        self.tree.borrow_mut().host.requests.push(request);
    }
    pub fn has_window_requests(&self) -> bool {
        !self.tree.borrow().host.requests.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardFormat {
    Text,
    Html,
}

type Answer<T> = Box<dyn FnOnce(&mut Cx, T)>;

#[must_use = "a reply is consumed by resolve"]
pub struct Reply<T> {
    owner: ScopeId,
    receive: Answer<T>,
}
impl<T> Reply<T> {
    pub fn is_live(&self, app: &App) -> bool {
        app.rt.is_alive(self.owner)
    }
    pub fn resolve(self, app: &mut App, value: T) -> bool {
        app.flush();
        if !self.is_live(app) {
            return false;
        }
        app.rt.run(self.owner, |cx| (self.receive)(cx, value));
        app.flush();
        true
    }
}
impl Cx<'_> {
    pub fn reply<T>(&self, receive: impl FnOnce(&mut Cx, T) + 'static) -> Reply<T> {
        Reply {
            owner: self.scope(),
            receive: Box::new(receive),
        }
    }
}
