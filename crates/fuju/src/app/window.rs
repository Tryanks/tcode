//! Environment supplied by a window, including a browser window or a custom host.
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
    /// Safe area and on-screen keyboard insets both start at the window edges.
    pub safe_area: Edges,
    pub keyboard: Edges,
    pub preferences: Preferences,
    /// Keyboard and text editing conventions of the client displaying this window.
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

/// Requests are executed after UI borrows end. A custom host drains them
/// with App::take_window_requests.
pub enum WindowRequest {
    Title(String),
    Fullscreen(bool),
    Focus,
    /// Reopen a soft keyboard dismissed without changing editor focus.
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
    /// Ask each live guard. Kept distinct from an already confirmed close.
    RequestClose,
    Close,
    /// A host-specific operation with owned arguments.
    Host(Box<dyn std::any::Any>),
}

/// The device that most recently produced a key press or pointer activity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputDevice {
    Keyboard,
    Pointer(PointerKind),
}

/// Window-local input state. Pointer coordinates have their own signal so
/// that moving inside a view does not invalidate keyboard hints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputStatus {
    pub device: Option<InputDevice>,
    pub modifiers: Modifiers,
    pub focused: Option<NodeId>,
    pub hovered: Option<NodeId>,
    pub pressed: Option<NodeId>,
}

/// A held middle button. The origin is fixed in window coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanOrigin {
    pub target: NodeId,
    pub position: Point,
    pub horizontal: bool,
    pub vertical: bool,
}

/// A weak, UI-thread-local address for the containing window.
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
    /// Observe window size, scale, focus, insets and host preferences together.
    pub fn info(self) -> Read<WindowInfo> {
        self.info.read()
    }
    /// The latest input status after event dispatch. For the event
    /// currently being routed use [Cx::event_info] or [Cx::key_input].
    pub fn input(self) -> Read<InputStatus> {
        self.input.read()
    }
    /// Last pointer position in the window. Cleared on exit, cancellation,
    /// focus loss, and when touch ends.
    pub fn pointer(self) -> Read<Option<Point>> {
        self.pointer.read()
    }
    /// Use this to draw a marker for [View::middle_scroll].
    pub fn middle_scroll(self) -> Read<Option<PanOrigin>> {
        self.middle.read()
    }
    /// The active drag payload. A drag may outlive its source view.
    pub fn drag(self) -> Read<Option<DragData>> {
        self.drag.read()
    }
    /// The text system used by this window's layout. Read the signal inside
    /// a binding to follow replacement of application fonts.
    pub fn text_system(self) -> Read<Rc<dyn TextSystem>> {
        self.fonts.read()
    }
    /// Observe the language tag supplied by the host. An empty tag means none was supplied.
    pub fn language(self) -> Read<String> {
        self.language.read()
    }
    /// Dispatch an action at the current focus after earlier queued changes.
    pub fn action(self, cx: &mut Cx, action: impl std::any::Any) {
        self.dispatch(cx, Box::new(action));
    }
    /// Dispatch a command that has already been boxed by a menu or command palette.
    pub fn dispatch(self, cx: &mut Cx, action: Box<dyn std::any::Any>) {
        self.requests
            .update(cx, |q| q.push(ui::Request::FocusAction(action)));
    }
    /// Run once when the window's current UI requests, including follow-up
    /// focus changes, commands and layout, have settled. Callbacks run in
    /// registration order in the window's root scope, even if the command
    /// removed the sender. Use weak access for captured view state. This
    /// does not wait for host replies or for a frame to be presented.
    pub fn after_requests(self, cx: &mut Cx, f: impl FnOnce(&mut Cx) + 'static) {
        self.requests
            .update(cx, |q| q.push(ui::Request::After(Box::new(f))));
    }
    /// Queue a window operation for the host after the current callback returns.
    pub fn request(self, cx: &mut Cx, request: WindowRequest) {
        self.requests
            .update(cx, |q| q.push(ui::Request::Window(request)));
    }
    /// Write a plain-text selection. Use write_clipboard when a cut
    /// depends on the system accepting the write.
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
    /// Offer plain text and optional HTML. The host reports success to `done` if the caller's
    /// scope still lives.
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
    /// Offer an encoded PNG. Reports false if the host cannot place
    /// images on this clipboard or the browser refuses the write.
    pub fn write_clipboard_png(
        self,
        cx: &mut Cx,
        png: Vec<u8>,
        done: impl FnOnce(&mut Cx, bool) + 'static,
    ) {
        let reply = cx.reply(done);
        self.request(cx, WindowRequest::WriteClipboardPng { png, reply });
    }
    /// Request text in the specified format. The reply is `None` if that format is unavailable.
    pub fn read_clipboard(
        self,
        cx: &mut Cx,
        format: ClipboardFormat,
        done: impl FnOnce(&mut Cx, Option<String>) + 'static,
    ) {
        let reply = cx.reply(done);
        self.request(cx, WindowRequest::ReadClipboard { format, reply });
    }
    /// Request a new window title from the host.
    pub fn title(self, cx: &mut Cx, title: impl Into<String>) {
        self.request(cx, WindowRequest::Title(title.into()));
    }
    /// Ask the host to enter or leave full screen. Observe [Self::info] for the actual result.
    pub fn fullscreen(self, cx: &mut Cx, enabled: bool) {
        self.request(cx, WindowRequest::Fullscreen(enabled));
    }
    /// Start a normal close request, including any registered close guards.
    pub fn request_close(self, cx: &mut Cx) {
        self.request(cx, WindowRequest::RequestClose);
    }
    /// Close after confirmation without asking the same guards again.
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
    /// Get a handle to observe this window and queue requests to its host.
    pub fn window(&self) -> WindowHandle {
        self.tree.borrow().window
    }

    /// Ask newest first. A guard leaves with its mount scope. To confirm
    /// asynchronously, keep the window open and call WindowHandle::close
    /// once the user has decided.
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
    /// Get a handle for observing and addressing this window from application code.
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
    /// Read the latest window metrics, preferences and host flags.
    pub fn window_info(&self) -> WindowInfo {
        let info = self.window().info();
        self.peek(|rx| info.get(rx))
    }
    /// Publish host changes together. Use resize for a size-only update.
    /// Changes are visible to bindings on the next flush.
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
        // A keyboard or a smaller window can cover the focused field
        // without changing the size of the field itself. Do not undo a
        // deliberate scroll away from the caret.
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
            // A hidden window may not get a further draw to retire its timer.
            self.sync_caret(false);
        }
    }
    pub(super) fn publish_info(&mut self, next: WindowInfo) {
        let info = self.window().info;
        self.rt.run(self.rt.root(), |cx| info.set(cx, next));
    }
    /// Publish the host's language tag to observers of [WindowHandle::language].
    pub fn set_language(&mut self, language: impl Into<String>) {
        let value = self.window().language;
        self.rt
            .run(self.rt.root(), |cx| value.set(cx, language.into()));
    }
    /// Ask close guards from newest to oldest. The first refusal stops the close.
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
    /// Drain the operations ready for the host, in request order.
    pub fn take_window_requests(&mut self) -> Vec<WindowRequest> {
        let mut t = self.tree.borrow_mut();
        std::mem::take(&mut t.host.requests)
    }
    pub(super) fn queue_window_request(&mut self, request: WindowRequest) {
        self.tree.borrow_mut().host.requests.push(request);
    }
    /// Check whether any host operations are ready to drain.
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

/// One response from a window host. Resolving it after the requester's
/// mount scope has gone drops the response without calling the handler.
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
    /// Make a one-shot UI-thread callback for a host request.
    /// For messages from worker threads use an inbox.
    pub fn reply<T>(&self, receive: impl FnOnce(&mut Cx, T) + 'static) -> Reply<T> {
        Reply {
            owner: self.scope(),
            receive: Box::new(receive),
        }
    }
}
