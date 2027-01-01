use crate::{
    ui::{Node, Tree, TreeRef},
    *,
};
use std::{ops::Range, rc::Rc};
mod window;
pub use window::*;
mod accessibility;
pub use accessibility::*;
mod engine;
pub use engine::LayoutChildren;
pub(crate) use engine::LayoutNode;
mod drag;
mod geometry;
pub use geometry::*;
mod gestures;
pub(crate) use drag::DragSource;
pub use drag::{DragData, DragPhase};
mod caret;
mod input;
mod layout;
mod route;
mod shortcuts;
pub use shortcuts::{ActionBinding, Shortcuts};
mod text_geometry;
pub use text_geometry::TextGeometry;

/// A mounted window's UI runtime. Headless and native hosts use the same entry points.
pub struct App {
    rt: Runtime,
    pub(crate) tree: TreeRef,
    fonts: Rc<dyn TextSystem>,
    widths: crate::text::CanvasWidths,
    size: Size,
    scale: f32,
    focus: Option<NodeId>,
    follow_caret: Option<NodeId>,
    focus_path: Vec<NodeId>,
    hover: Option<NodeId>,
    pressed: Option<NodeId>,
    pointer: gestures::Pointers,
    key: Option<std::rc::Rc<KeyInput>>,
    drag: drag::DragState,
    hover_path: Vec<NodeId>,
    clipboard: Option<String>,
    transfer: Option<(NodeId, edit::Transfer)>,
    focus_stack: Vec<(NodeId, Option<NodeId>)>,
    after_requests: Vec<ui::AfterRequests>,
    placements: Vec<NodeId>,
    clear: Color,
    window_focused: bool,
    blink: caret::Blink,
}
impl App {
    /// A deterministic application with fixed test metrics.
    pub fn new(build: impl FnOnce(&mut Ui)) -> Self {
        Self::with_text_system(TestFonts, build)
    }
    /// Mount the initial tree with the host's text system already available.
    pub fn with_text_system(fonts: impl TextSystem + 'static, build: impl FnOnce(&mut Ui)) -> Self {
        let fonts: Rc<dyn TextSystem> = Rc::new(fonts);
        let mut rt = Runtime::new();
        let scope = rt.root();
        let requests = rt.state(scope, Vec::new());
        let tree = Tree::new(
            scope,
            requests,
            WindowHandle::new(&mut rt, requests, fonts.clone()),
        );
        let mut app = Self {
            rt,
            tree,
            fonts,
            widths: Default::default(),
            size: WindowInfo::default().size,
            scale: 1.,
            focus: None,
            follow_caret: None,
            focus_path: vec![],
            hover: None,
            pressed: None,
            pointer: Default::default(),
            key: None,
            drag: Default::default(),
            hover_path: vec![],
            clipboard: None,
            transfer: None,
            focus_stack: vec![],
            after_requests: Vec::new(),
            placements: Vec::new(),
            clear: Color::WHITE,
            window_focused: true,
            blink: Default::default(),
        };
        app.mount(build);
        app
    }

    /// Append content or register services on the existing window root.
    /// The builder runs once and can return handles. Call [App::flush]
    /// after the last mount to obtain geometry. For removable regions,
    /// mount a structural binding and change its input.
    pub fn mount<T>(&mut self, build: impl FnOnce(&mut Ui) -> T) -> T {
        let parent = self.tree.borrow().root;
        let tree = self.tree.clone();
        self.rt.enter(|rt| {
            let scope = rt.root();
            let result = build(&mut Ui {
                rt,
                scope,
                tree: tree.clone(),
                parent,
            });
            tree.borrow_mut().change(parent, true);
            result
        })
    }

    /// Replace the text system and invalidate font measurements for the next layout.
    pub fn set_text_system(&mut self, fonts: impl TextSystem + 'static) {
        self.fonts = Rc::new(fonts);
        self.widths = Default::default();
        let slot = self.window().fonts;
        self.rt.run(self.rt.root(), |cx| {
            slot.update(cx, |f| *f = self.fonts.clone())
        });
        let mut t = self.tree.borrow_mut();
        for n in t.nodes.values_mut() {
            n.dirty = true;
            n.redraw = true;
            n.text_revision = None;
            n.text_width = f32::NAN
        }
        t.layout_dirty = true;
        t.changed = true;
    }
    /// Stop callbacks after catching an unwinding application panic in a custom host.
    pub fn mark_failed(&mut self) {
        self.rt.mark_failed()
    }
    /// Set the color behind the root and request a redraw.
    pub fn set_clear(&mut self, c: Color) {
        self.clear = c;
        self.tree.borrow_mut().redraw_pending = true
    }
    /// Install a thread-safe callback that wakes the host event loop when background work
    /// arrives. The callback can run on a worker thread.
    pub fn set_waker(&mut self, f: impl Fn() + Send + Sync + 'static) {
        self.rt.set_waker(f)
    }
    /// Supply the logical viewport size and device scale. Layout updates on the next flush.
    pub fn resize(&mut self, size: Size, scale: f32) {
        self.update_window(|info| {
            info.size = size;
            info.scale = scale;
        });
    }
    /// Return the logical size supplied by the host.
    pub fn size(&self) -> Size {
        self.size
    }
    /// Get the number of device pixels per logical pixel.
    pub fn scale(&self) -> f32 {
        self.scale
    }
    /// Run a write callback in the root scope and flush its changes before returning.
    pub fn update<R>(&mut self, f: impl FnOnce(&mut Cx) -> R) -> R {
        self.rt.flush();
        let result = self.rt.run(self.rt.root(), f);
        self.flush();
        result
    }
    /// Read local state without subscribing or flushing pending messages.
    pub fn peek<R>(&self, f: impl FnOnce(&Rx) -> R) -> R {
        self.rt.peek(f)
    }
    /// Check whether work is due now. Use [Self::next_wake] to sleep until a future deadline.
    pub fn needs_frame(&self) -> bool {
        self.next_wake() == Some(std::time::Duration::ZERO)
    }
    /// Next timer deadline, or zero when this window needs a frame now.
    pub fn next_wake(&self) -> Option<std::time::Duration> {
        if !self.rt.is_failed() && (self.has_window_requests() || self.rt.has_pending()) {
            return Some(std::time::Duration::ZERO);
        }
        self.frame_delay()
    }

    pub(crate) fn frame_delay(&self) -> Option<std::time::Duration> {
        let tree = self.tree.borrow();
        if (tree.redraw_pending || tree.changed) && !self.rt.is_failed() {
            Some(std::time::Duration::ZERO)
        } else {
            self.rt.frame_delay()
        }
    }
    /// Advance timers by elapsed wall time and settle the UI before drawing.
    pub fn tick(&mut self) {
        self.rt.tick();
        self.settle(false)
    }
    /// Advance timers by exactly `dt` for a deterministic frame. The clock stays manual until
    /// [Self::tick].
    pub fn advance(&mut self, dt: std::time::Duration) {
        self.rt.advance(dt);
        self.settle(false)
    }
    fn layout(&mut self) {
        let mut t = self.tree.borrow_mut();
        t.redraw_pending = true;
        t.changed = false;
        if t.layout_dirty || t.structure {
            t.compute(self.fonts.as_ref(), self.size);
        }
        // Placing an editor consumes its one-shot request to follow the
        // insertion point. Its containing scroll views need that request too.
        if let Some(id) = self.focus
            && let Some(editor) = t.nodes.get(id).and_then(|n| n.editor.as_ref())
            && editor.borrow().follow
        {
            self.follow_caret = Some(id);
        }
        t.place_all(self.fonts.as_ref(), self.size);
    }
    /// Receive one batch, then resolve bindings, geometry and visible rows.
    /// New inbox messages wait for the next turn, regardless of how many
    /// layout passes this batch requires.
    pub fn flush(&mut self) {
        self.settle(true)
    }

    // A host can still have queued input and frame work between catching
    // an application panic and retiring the window.
    fn begin_input(&mut self) -> bool {
        self.flush();
        !self.rt.is_failed()
    }

    fn settle(&mut self, receive: bool) {
        if self.rt.is_failed() {
            return;
        }
        self.settle_inner(receive);
        self.sync_caret(false);
    }

    fn settle_inner(&mut self, receive: bool) {
        enum Phase {
            Idle,
            LaidOut,
            Published,
        }
        let mut phase = Phase::Idle;
        for pass in 0..32 {
            self.publish_input();
            self.rt.settle(receive && pass == 0);
            if self.tree.borrow().changed {
                self.layout();
                phase = Phase::LaidOut;
                if ui::refresh_lists(&mut self.rt, &self.tree, &self.focus_path) {
                    continue;
                }
            } else if matches!(phase, Phase::Idle)
                && self.after_requests.is_empty()
                && !self.has_requests()
            {
                return;
            }
            // Focus, scroll and host callbacks can queue writes without
            // moving any node. Finish publication even in that case.
            if self.sync_overlays()
                || self.release_inactive_targets()
                || self.reveal_caret()
                || self.deliver_requests()
            {
                continue;
            }
            // A placement can invalidate a view which reads list metrics.
            // Publish the whole viewport and let its bindings run first.
            if !matches!(phase, Phase::Published) && self.publish_geometry() {
                phase = Phase::Published;
                continue;
            }
            if self.report_scroll() {
                phase = Phase::Published;
                continue;
            }
            if self.notify_placements() {
                phase = Phase::Idle;
                continue;
            }
            if self.after_requests.is_empty() {
                return;
            }
            // A command can queue focus and edits of its own. Let those
            // settle and publish their geometry before running callbacks.
            for f in std::mem::take(&mut self.after_requests) {
                self.rt.run(self.rt.root(), f);
            }
            phase = Phase::LaidOut;
        }
        // Last-pass virtualization may have removed nodes from the old paint order.
        // Defer further row changes, but always publish a valid layout to the host.
        self.rt.settle(false);
        self.layout();
        self.release_inactive_targets();
        self.tree.borrow_mut().changed = true;
    }
    fn publish_geometry(&mut self) -> bool {
        self.placements.clear();
        let mut changed = self.publish_shortcuts();
        let t = self.tree.borrow();
        t.visit(t.root, &mut |id, n| {
            if n.list.is_some() {
                changed |= t.publish_list(&mut self.rt, id);
            }
            if let Some(buffer) = n.edit_buffer {
                changed |= buffer.placed(&mut self.rt, n.scope, id);
            }
            changed |= n.publish_editing(&mut self.rt);
            if let Some(state) = n.text_geometry {
                changed |= self.rt.run(n.scope, |cx| state.set(cx, n.text_geometry()));
            }
            if let Some(signal) = n.geometry {
                changed |= self.rt.run(n.scope, |cx| signal.set(cx, n.geometry()));
            }
            if let Some(signal) = n.child_geometry {
                changed |= t.publish_children(&mut self.rt, id, signal);
            }
            if n.observations.is_some() {
                self.placements.push(id);
            }
        });
        changed
    }
    fn notify_placements(&mut self) -> bool {
        let mut changed = false;
        let t = self.tree.borrow();
        for id in self.placements.drain(..) {
            if let Some(n) = t.nodes.get(id)
                && let Some(watch) = &n.observations
            {
                changed |= self.rt.run(n.scope, |cx| watch.publish(&t, id, cx));
            }
        }
        changed
    }
    /// Paint a primary frame and acknowledge the window's redraw request.
    pub fn paint(&mut self, target: &mut dyn PaintTarget) {
        self.flush();
        self.paint_current(target);
    }
    /// A built-in host already settled the frame in tick. A second input
    /// batch here could even move focus after the host sampled its target.
    pub(crate) fn paint_current(&mut self, target: &mut dyn PaintTarget) {
        self.draw(target);
        self.tree.borrow_mut().redraw_pending = false;
        self.rt.frame_finished();
    }
    /// Visit the current frame without acknowledging a pending window redraw.
    /// This does not advance animation time or deliver frame callbacks.
    pub fn paint_snapshot(&mut self, target: &mut dyn PaintTarget) {
        self.flush();
        self.draw(target);
    }
    fn draw(&mut self, target: &mut dyn PaintTarget) {
        if self.rt.is_failed() {
            return;
        }
        let mut t = self.tree.borrow_mut();
        let tree = &mut *t;
        target.begin(self.clear);
        let fields = target.places_fields();
        for &(id, after) in &tree.paint_order {
            let n = &mut tree.nodes[id];
            if n.effective_opacity <= 0. {
                continue;
            }
            if n.viewport.is_empty() {
                // A native input owns its composition. Scrolling it outside
                // the clip must not destroy the input before the next edit.
                if fields
                    && !after
                    && self.focus == Some(id)
                    && !n.styled_text
                    && let Some(field) = tree.field(id)
                {
                    target.field(id, &field);
                }
                continue;
            }
            if !after
                && let Some(overlay) = n.overlay
                && overlay.options.backdrop.a > 0
            {
                target.draw(&Draw {
                    node: id,
                    origin: Point::ZERO,
                    transform: Affine::IDENTITY,
                    clip: self.size.into(),
                    clips: Default::default(),
                    opacity: 1.,
                    paint: Paint::Quad {
                        rect: self.size.into(),
                        color: overlay.options.backdrop,
                        radius: 0.,
                        border: 0.,
                        border_color: Color::TRANSPARENT,
                    },
                });
            }
            let active = self.focus_stack.last().is_none_or(|&(scope, _)| {
                let mut current = Some(id);
                while let Some(node) = current {
                    if node == scope {
                        return true;
                    }
                    current = tree.nodes[node].parent;
                }
                false
            });
            let n = &mut tree.nodes[id];
            // A native plain input would obscure styled runs and inline
            // children. Keep the editing path stable even for empty spans.
            let native = fields && n.editor.is_some() && !n.styled_text && active;
            if !native && !after {
                n.prepare_text_paint();
            }
            if n.redraw || n.painted_as_field != native {
                n.rebuild(
                    self.fonts.as_ref(),
                    &mut self.widths,
                    self.window_focused && self.focus == Some(id),
                    !self.blink.dimmed,
                    native,
                );
                n.painted_as_field = native;
            }
            let (base, foreground) = n.cache.split_at(n.foreground);
            for op in if after { foreground } else { base } {
                op.emit(id, n, target);
            }
            #[cfg(all(feature = "composition", not(target_os = "android")))]
            if !after
                && n.native_layer.is_some()
                && crate::native::composition::visible(n, self.scale)
            {
                target.native_layer(id);
            }
            if !after
                && native
                && let Some(field) = tree.field(id)
            {
                target.field(id, &field)
            }
        }
        target.end();
    }
    /// Return a secondary frame for capture or inspection.
    pub fn snapshot(&mut self) -> Scene {
        let mut scene = Scene::default();
        self.paint_snapshot(&mut scene);
        scene
    }
    /// Produce a primary frame, consuming the pending redraw.
    pub fn scene(&mut self) -> Scene {
        let mut scene = Scene::default();
        self.paint(&mut scene);
        scene
    }
    /// Look up a test ID, preferring the frontmost match in the viewport
    /// in the same order as hit testing. A hidden or not yet placed view can still be found
    /// when no visible instance matches.
    pub fn find(&self, key: &str) -> Option<NodeId> {
        let tree = self.tree.borrow();
        let mut placed = None;
        for &id in tree.order.iter().rev() {
            let Some(n) = tree.nodes.get(id) else {
                continue;
            };
            if n.key == key {
                if !n.viewport.is_empty() {
                    return Some(id);
                }
                placed.get_or_insert(id);
            }
        }
        placed.or_else(|| {
            tree.nodes
                .iter()
                .find_map(|(id, n)| (n.key == key).then_some(id))
        })
    }
    /// Get the last arranged box in logical window coordinates. Hidden or missing nodes return
    /// `None`.
    pub fn bounds(&self, id: NodeId) -> Option<Rect> {
        self.tree
            .borrow()
            .nodes
            .get(id)
            .filter(|n| n.layout.visible)
            .map(|n| n.bounds)
    }
    /// Read the node's current scroll offset in logical pixels.
    pub fn scroll_offset(&self, id: NodeId) -> Option<Point> {
        self.tree.borrow().nodes.get(id).map(|n| n.scroll)
    }
    /// Set a programmatic scroll offset. Call [Self::flush] before querying the new placement.
    pub fn scroll_to(&mut self, id: NodeId, p: Point) {
        let mut t = self.tree.borrow_mut();
        if let Some(n) = t.nodes.get_mut(id)
            && n.scrollable
        {
            n.scroll_to(p);
            n.scroll_source = ScrollSource::Program;
            t.changed = true
        }
    }
    /// Return the view that owns keyboard focus within this window, if any.
    pub fn focused(&self) -> Option<NodeId> {
        self.focus
    }
    /// Read the host-facing description of a built-in field. For custom input clients use
    /// [Self::text_input].
    pub fn field(&self, id: NodeId) -> Option<Field> {
        self.tree.borrow().field(id)
    }
    /// Submit the entire text and selection to a built-in field. Both selection endpoints must
    /// be UTF-8 boundaries. Returns false on rejection.
    pub fn edit(&mut self, id: NodeId, text: String, selection: Range<usize>) -> bool {
        if !self.begin_input() {
            return false;
        }
        if !self.in_scope(id)
            || !text.is_char_boundary(selection.start)
            || !text.is_char_boundary(selection.end)
        {
            return false;
        }
        let mut t = self.tree.borrow_mut();
        if !t.order.contains(&id) {
            return false;
        }
        let n = &mut t.nodes[id];
        let Some(editor) = n.editor.as_mut() else {
            return false;
        };
        if !n.effective_enabled {
            return false;
        }
        let selection = TextSelection::new(selection.start, selection.end);
        let mut editor = editor.borrow_mut();
        let changed = editor.is_composing()
            || editor.text() != text
            || editor.presented_selection() != selection;
        if !editor.submit(text, selection) {
            return false;
        }
        drop(editor);
        self.rt.run(n.scope, |cx| n.publish_edit(cx, changed));
        t.change(id, true);
        drop(t);
        self.flush();
        true
    }
    /// Take the text collected by the most recent copy or cut handled through the in-memory
    /// clipboard.
    pub fn take_clipboard(&mut self) -> Option<String> {
        self.clipboard.take()
    }
    /// Get the focused editable client's caret rectangle in logical window coordinates. A blink
    /// never changes the rectangle reported to the IME.
    pub fn caret(&self) -> Option<Rect> {
        let t = self.tree.borrow();
        let n = t.nodes.get(self.focus?)?;
        let r = if let Some(e) = &n.editor {
            let e = e.borrow();
            if e.options.read_only {
                return None;
            }
            n.text_layout
                .caret_rect(e.caret_hit())
                .offset(n.padding - e.offset)
        } else {
            let custom = n.custom.as_ref()?;
            if custom
                .text_input()
                .is_some_and(|state| state.options.read_only)
            {
                return None;
            }
            custom.caret()?
        };
        Some(n.world.bounds(r))
    }
}
impl Tree {
    // Placement callbacks follow the source tree even after a keyed reorder
    // or a slot reuse. Hidden children also publish their loss of geometry.
    fn visit(&self, id: NodeId, f: &mut impl FnMut(NodeId, &Node)) {
        let n = &self.nodes[id];
        f(id, n);
        for &child in &n.children {
            self.visit(child, f);
        }
    }
    fn field(&self, id: NodeId) -> Option<Field> {
        let node = self.nodes.get(id)?;
        node.editor.as_ref()?;
        let reports_paste = std::iter::successors(Some(node), |n| n.parent.map(|p| &self.nodes[p]))
            .any(|n| n.watches_paste);
        node.field(reports_paste)
    }
}

impl Node {
    fn field(&self, reports_paste: bool) -> Option<Field> {
        let e = self.editor.as_ref()?.borrow();
        Some(Field {
            reports_paste,
            disabled: !self.effective_enabled,
            clip: self.viewport,
            clips: self.clips.clone(),
            transform: self.world,
            local_bounds: Rect::from(self.content_size).offset(self.padding),
            opacity: self.effective_opacity,
            text: e.text().to_owned(),
            selection: e.selection(),
            reversed: e.cursor() < e.selection().end,
            options: e.options,
            line_height: self
                .text_options
                .line_height
                .unwrap_or(self.inherited_font.size * 1.2),
            align: self.text_options.align,
            rtl: self.text_layout.lines.first().is_some_and(|l| l.rtl),
            bounds: self
                .world
                .bounds(Rect::from(self.content_size).offset(self.padding)),
            multiline: e.multiline && e.options.purpose != InputPurpose::Password,
            placeholder: self.placeholder.clone(),
            font: self.inherited_font.clone(),
            color: self.inherited_color,
        })
    }
}

#[test]
fn mailbox_wakes_the_host_without_requesting_a_paint_until_content_changes() {
    use std::time::Duration;
    let mut tx = None;
    let mut app = App::new(|ui| {
        let text = ui.state("first");
        tx = Some(ui.inbox(move |cx, update: Option<&'static str>| {
            if let Some(value) = update {
                text.set(cx, value);
            }
        }));
        ui.text(bind(move |rx| text.get(rx)));
    });
    let tx = tx.unwrap();
    app.resize(Size::new(200., 200.), 1.);
    app.scene();
    for message in [None, Some("second")] {
        tx.send(message).unwrap();
        assert_eq!(app.next_wake(), Some(Duration::ZERO));
        assert_eq!(app.frame_delay(), None);
        app.flush();
        assert_eq!(app.frame_delay(), message.map(|_| Duration::ZERO));
    }
    app.scene();
    app.update(|cx| cx.next_frame(|_| {}));
    assert_eq!(app.frame_delay(), Some(Duration::ZERO));
}
