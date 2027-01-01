//! One-shot builders. Each property subscribes only to its own input.
use crate::*;
use slotmap::{Key, SlotMap};
use std::{cell::RefCell, hash::Hash, rc::Rc, sync::Arc};
use taffy::{
    Style,
    prelude::{length, percent},
};
slotmap::new_key_type! {pub struct NodeId;}
impl NodeId {
    pub fn to_u64(self) -> u64 {
        self.data().as_ffi()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub min: Size,
    pub max: Size,
}
impl Limits {
    pub const UNBOUNDED: Self = Self::loose(Size::new(f32::INFINITY, f32::INFINITY));
    pub const fn loose(max: Size) -> Self {
        Self {
            min: Size::new(0., 0.),
            max,
        }
    }
    pub const fn tight(size: Size) -> Self {
        Self {
            min: size,
            max: size,
        }
    }
    pub fn constrain(self, s: Size) -> Size {
        Size::new(
            s.width.max(self.min.width).min(self.max.width),
            s.height.max(self.min.height).min(self.max.height),
        )
    }
}
#[derive(Default)]
pub struct Invalidate {
    pub(crate) layout: bool,
    pub(crate) paint: bool,
}
impl Invalidate {
    pub fn layout(&mut self) {
        self.layout = true;
        self.paint = true
    }
    pub fn paint(&mut self) {
        self.paint = true
    }
}

/// Local coordinates. A canvas is valid for one paint invocation.
pub struct Canvas<'a> {
    pub size: Size,
    pub fonts: &'a dyn TextSystem,
    pub font: &'a Font,
    pub color: Color,
    pub(crate) commands: &'a mut Vec<LocalPaint>,
    pub(crate) widths: &'a mut crate::text::CanvasWidths,
    pub(crate) transform: Affine,
    pub(crate) opacity: f32,
    pub(crate) clips: Arc<[ClipShape]>,
}
impl Canvas<'_> {
    pub fn draw(&mut self, op: Paint) {
        self.commands.push(LocalPaint {
            paint: op,
            transform: self.transform,
            opacity: self.opacity,
            clips: self.clips.clone(),
        })
    }
    pub fn fill(&mut self, rect: Rect, color: Color, radius: f32) {
        self.draw(Paint::Quad {
            rect,
            color,
            radius,
            border: 0.,
            border_color: Color::TRANSPARENT,
        })
    }
    pub fn text(&mut self, baseline: Point, text: impl Into<Arc<str>>, font: Font, color: Color) {
        let text = text.into();
        let width = self.widths.get(self.fonts, &text, &font);
        self.draw(Paint::Text {
            origin: baseline,
            text,
            font,
            color,
            width,
        })
    }
    pub fn path(&mut self, path: Path, color: Color, stroke: f32) {
        self.draw(Paint::Path {
            path,
            color,
            stroke,
        })
    }
    pub fn image(&mut self, image: Image, rect: Rect, radius: f32) {
        self.draw(Paint::Image {
            rect,
            image,
            radius,
        })
    }
}

/// A retained application-defined element. Reads in update are tracked.
/// Paint may be replayed, so keep all state changes outside paint.
pub trait Element: 'static {
    fn update(&mut self, _rx: &Rx, _inv: &mut Invalidate) {}
    fn measure(&mut self, limits: Limits, _fonts: &dyn TextSystem) -> Size {
        limits.min
    }
    /// Lay out children in the content box. The final call supplies a tight
    /// size. Trial calls may happen in any order and must have no side effects.
    fn layout(&mut self, limits: Limits, children: &mut LayoutChildren<'_>) -> Size {
        let mut size = limits.min;
        for i in 0..children.len() {
            let measured = children.measure(i, Limits::loose(limits.max));
            size.width = size.width.max(measured.width);
            size.height = size.height.max(measured.height);
            children.place(i, measured.into());
        }
        limits.constrain(size)
    }
    /// Called with the final content size, including for an explicitly
    /// sized leaf which required no measurement. Save layout-dependent
    /// state for hit testing and input method queries here.
    fn arrange(&mut self, _size: Size, _font: &Font, _fonts: &dyn TextSystem) {}
    fn paint(&self, _canvas: &mut Canvas<'_>) {}
    /// Draw above the children, for instance a selection or a focus ring.
    fn paint_after(&self, _canvas: &mut Canvas<'_>) {}
    /// Override the inherited cursor on a region such as an inline link.
    fn cursor(&self, _point: Point) -> Option<Cursor> {
        None
    }
    /// Refine the hit area within this element's local bounds.
    fn hit_test(&self, _point: Point, _size: Size) -> bool {
        true
    }
    fn event(&mut self, _cx: &mut Cx, _event: &Event, _inv: &mut Invalidate) -> bool {
        false
    }
    /// Supply the displayed buffer and marked text of a custom client.
    /// Handle Event::Edit, Text and Preedit in the element's event method.
    fn text_input(&self) -> Option<TextInputState> {
        None
    }
    /// Local selection rectangles for a platform text query.
    fn text_rects(&self, _range: std::ops::Range<usize>) -> Vec<Rect> {
        self.caret().into_iter().collect()
    }
    fn text_position(&self, _point: Point) -> Option<TextHit> {
        None
    }
    /// Caret for a custom input client, relative to its top left.
    fn caret(&self) -> Option<Rect> {
        None
    }
}
impl<E: Element> From<E> for Box<dyn Element> {
    fn from(element: E) -> Self {
        Box::new(element)
    }
}

struct Painted<F>(F);
impl<F: Fn(&mut Canvas<'_>) + 'static> Element for Painted<F> {
    fn paint(&self, canvas: &mut Canvas<'_>) {
        (self.0)(canvas)
    }
}

pub(crate) type TreeRef = Rc<RefCell<Tree>>;
pub(crate) type EditHandler = Box<dyn FnMut(&mut Cx)>;
pub(crate) type Handler = Box<dyn FnMut(&mut Cx, &Event) -> bool>;
type Adjustment = Box<dyn Fn(&mut Arrangement)>;
mod inline;
mod properties;
use properties::{Properties, Property};

pub(crate) struct Node {
    properties: Properties,
    pub font_size: Option<f32>,
    #[cfg(all(feature = "composition", not(target_os = "android")))]
    pub native_layer: Option<crate::native::composition::Factory>,
    #[cfg(feature = "webview")]
    pub webview: Option<crate::webview::Mount>,
    pub overlay: Option<Overlay>,
    pub list: Option<Box<list::ListState>>,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub layout: Box<crate::app::LayoutNode>,
    pub scope: ScopeId,
    pub dirty: bool,
    pub arrange: bool,
    pub redraw: bool,
    pub fragment: bool,
    pub stack: bool,
    pub hidden: bool,
    pub key: String,
    pub role: Role,
    pub access: Option<Arc<Accessibility>>,
    pub name: String,
    pub enabled: bool,
    pub focusable: bool,
    pub focus_on_press: bool,
    pub tab_index: i32,
    pub tab_scope: bool,
    pub selected: bool,
    pub actions: Vec<ActionHandler>,
    pub shortcuts: Vec<Binding>,
    pub captured_keys: Vec<CapturedKey>,
    pub drag_source: Option<crate::app::DragSource>,
    pub events: Vec<Handler>,
    pub watches_outside: bool,
    pub watches_paste: bool,
    pub capture: Vec<Handler>,
    pub clickable: bool,
    pub input: Interaction,
    pub skip_input: bool,
    pub pointer_events: PointerEvents,
    pub cursor: Option<Cursor>,
    pub clip: bool,
    pub clips: Arc<[ClipShape]>,
    pub scrollable: bool,
    pub user_scroll: bool,
    pub middle_scroll: bool,
    pub scroll: Point,
    pub scroll_max: Point,
    pub scroll_source: ScrollSource,
    pub reported_scroll: (f32, f64),
    pub transform: Affine,
    pub world: Affine,
    pub bounds: Rect,
    pub viewport: Rect,
    pub draw_clip: Rect,
    pub color: Option<Color>,
    pub bg: Color,
    pub gradient: Option<LinearGradient>,
    pub hot: Option<Color>,
    pub active: Option<Color>,
    pub opacity: f32,
    pub border: Edges,
    pub border_color: Color,
    pub dashed: bool,
    pub annotations: Option<Box<presentation::Annotations>>,
    pub corners: Corners,
    pub shadows: Vec<BoxShadow>,
    pub text: Option<Arc<str>>,
    pub font: Option<Font>,
    pub inherited_font: Font,
    pub inherited_color: Color,
    pub text_options: TextOptions,
    pub spans: Vec<TextSpan>,
    pub inline: Option<Box<inline::InlineData>>,
    pub text_layout: Rc<TextLayout>,
    pub text_geometry: Option<State<Option<TextGeometry>>>,
    pub text_width: f32,
    pub text_revision: Option<Box<TextRevision>>,
    pub editor: Option<edit::SharedEditor>,
    pub edits: Vec<EditHandler>,
    pub edit_buffer: Option<EditBuffer>,
    pub editing: Option<State<Option<TextInputState>>>,
    pub value: Option<State<String>>,
    pub placeholder: String,
    pub image: Option<Image>,
    pub image_options: ImageOptions,
    pub custom: Option<Box<dyn Element>>,
    pub cache: Vec<LocalPaint>,
    pub foreground: usize,
    pub padding: Point,
    pub local_size: Size,
    pub content_size: Size,
    pub effective_opacity: f32,
    pub effective_enabled: bool,
    pub painted_as_field: bool,
    pub styled_text: bool,
    pub interaction: Option<State<Interaction>>,
    pub layout_sample: Option<Rc<RefCell<LayoutSample>>>,
    pub geometry: Option<State<Geometry>>,
    pub child_geometry: Option<State<Rc<[ChildGeometry]>>>,
    pub adjust: Option<Adjustment>,
    pub observations: Option<Box<crate::app::Observations>>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Interaction {
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
    pub focus_within: bool,
    pub focus_visible: bool,
}
pub(crate) struct Tree {
    empty_text: Rc<TextLayout>,
    pub editing_convention: EditingConvention,
    pub requests: State<Vec<Request>>,
    pub window: WindowHandle,
    pub host: crate::app::WindowHost,
    pub nodes: SlotMap<NodeId, Node>,
    pub root: NodeId,
    pub paint_order: Vec<(NodeId, bool)>,
    /// Placement is pending. A purely local paint change can skip this work.
    pub changed: bool,
    /// A primary frame is due even if the layout has already settled.
    pub redraw_pending: bool,
    pub structure: bool,
    pub layout_dirty: bool,
    pub overlays: Vec<NodeId>,
    pub order: Vec<NodeId>,
}
impl Tree {
    pub fn new(scope: ScopeId, requests: State<Vec<Request>>, window: WindowHandle) -> TreeRef {
        let mut tree = Tree {
            empty_text: Rc::default(),
            editing_convention: Default::default(),
            requests,
            window,
            host: Default::default(),
            nodes: SlotMap::with_key(),
            root: NodeId::default(),
            paint_order: vec![],
            changed: true,
            redraw_pending: false,
            structure: true,
            layout_dirty: true,
            overlays: vec![],
            order: vec![],
        };
        tree.root = tree.insert(None, scope);
        Rc::new(RefCell::new(tree))
    }
    fn insert(&mut self, parent: Option<NodeId>, scope: ScopeId) -> NodeId {
        let style = presentation::column_style();
        let id = self.nodes.insert(Node {
            properties: Properties::default(),
            font_size: None,
            #[cfg(all(feature = "composition", not(target_os = "android")))]
            native_layer: None,
            #[cfg(feature = "webview")]
            webview: None,
            overlay: None,
            list: None,
            parent,
            scope,
            children: vec![],
            layout: Box::new(crate::app::LayoutNode::new(style)),
            dirty: true,
            arrange: true,
            redraw: true,
            fragment: false,
            stack: false,
            hidden: false,
            key: String::new(),
            role: Role::Group,
            access: None,
            name: String::new(),
            enabled: true,
            focusable: false,
            focus_on_press: true,
            tab_index: Default::default(),
            tab_scope: false,
            selected: false,
            actions: vec![],
            shortcuts: vec![],
            captured_keys: vec![],
            drag_source: None,
            events: vec![],
            watches_outside: false,
            watches_paste: false,
            capture: vec![],
            clickable: false,
            input: Interaction::default(),
            skip_input: Default::default(),
            pointer_events: Default::default(),
            cursor: Default::default(),
            clip: false,
            clips: Default::default(),
            scrollable: false,
            user_scroll: true,
            middle_scroll: false,
            scroll: Point::ZERO,
            scroll_max: Point::ZERO,
            scroll_source: Default::default(),
            reported_scroll: Default::default(),
            transform: Affine::IDENTITY,
            world: Affine::IDENTITY,
            bounds: Rect::default(),
            viewport: Rect::default(),
            draw_clip: Rect::default(),
            color: None,
            bg: Color::TRANSPARENT,
            gradient: None,
            hot: None,
            active: None,
            opacity: 1.,
            border: Edges::ZERO,
            border_color: Color::TRANSPARENT,
            dashed: false,
            annotations: None,
            corners: Corners::ZERO,
            shadows: vec![],
            text: None,
            font: None,
            inherited_font: Font::default(),
            inherited_color: Color::BLACK,
            text_options: TextOptions::default(),
            spans: Vec::new(),
            inline: None,
            text_layout: self.empty_text.clone(),
            text_geometry: None,
            text_width: f32::NAN,
            text_revision: None,
            editor: None,
            edits: Vec::new(),
            edit_buffer: None,
            editing: None,
            value: None,
            placeholder: String::new(),
            image: None,
            image_options: Default::default(),
            custom: None,
            cache: vec![],
            foreground: 0,
            padding: Point::ZERO,
            local_size: Size::default(),
            content_size: Size::default(),
            effective_opacity: 1.,
            effective_enabled: true,
            painted_as_field: false,
            styled_text: false,
            interaction: None,
            layout_sample: None,
            geometry: None,
            child_geometry: None,
            adjust: None,
            observations: None,
        });
        if let Some(parent) = parent {
            self.nodes[parent].children.push(id)
        }
        self.structure = true;
        self.changed = true;
        self.layout_dirty = true;
        id
    }
    // Structural fragments own scopes but do not participate in layout,
    // hit testing or focus. Both popups and child builders see the same box.
    pub(crate) fn containing_box(&self, mut id: NodeId) -> NodeId {
        while self.nodes[id].fragment {
            id = self.nodes[id].parent.expect("a fragment has a parent");
        }
        id
    }
    pub(crate) fn repaint(&mut self, id: NodeId) {
        self.nodes[id].redraw = true;
        self.redraw_pending = true;
    }
    pub(crate) fn change(&mut self, id: NodeId, layout: bool) {
        if let Some(n) = self.nodes.get_mut(id) {
            n.redraw = true;
            n.dirty |= layout;
            self.changed = true;
            self.layout_dirty |= layout;
            if layout {
                n.text_width = f32::NAN
            }
        }
    }
    fn drop_branch(&mut self, id: NodeId) {
        if let Some(n) = self.nodes.remove(id) {
            for child in n.children {
                self.drop_branch(child)
            }
        }
        self.structure = true;
        self.changed = true;
        self.layout_dirty = true;
    }
    fn remove(&mut self, id: NodeId) {
        if let Some(p) = self.nodes[id].parent {
            self.nodes[p].children.retain(|&v| v != id);
        }
        self.drop_branch(id)
    }
}

/// The build phase. A nested builder may borrow local variables; stored handlers must own captures.
pub struct Ui<'a> {
    pub(crate) rt: &'a mut Runtime,
    pub(crate) tree: TreeRef,
    pub(crate) parent: NodeId,
    pub(crate) scope: ScopeId,
}
impl Ui<'_> {
    /// Allocate a writable value in this build scope. Dropping a handle leaves the value alive
    /// until the scope is disposed.
    pub fn state<T: 'static>(&mut self, v: T) -> State<T> {
        self.rt.state(self.scope, v)
    }
    /// Create an ordered collection with separate subscriptions to its order and to individual
    /// keys.
    pub fn keyed<K: Eq + Hash + Clone + 'static, V: 'static>(&mut self) -> Keyed<K, V> {
        self.rt.keyed(self.scope)
    }
    /// Cache a derived value. Read dependencies through the supplied [Rx]. Equal results stop
    /// propagation to consumers.
    pub fn memo<T: PartialEq + 'static>(&mut self, f: impl Fn(&Rx) -> T + 'static) -> Read<T> {
        self.rt.memo(self.scope, f)
    }
    /// Track reads in `f` and run `apply` with its result on the first flush and after
    /// invalidation. Only `apply` has write access.
    pub fn effect<T: 'static>(
        &mut self,
        f: impl Fn(&Rx) -> T + 'static,
        apply: impl FnMut(&mut Cx, T) + 'static,
    ) {
        self.rt.effect(self.scope, f, apply)
    }
    /// Read a snapshot during construction without subscribing the view to changes.
    pub fn peek<T>(&self, read: impl FnOnce(&Rx) -> T) -> T {
        self.rt.peek(read)
    }
    /// Receive messages in order on this UI thread. Return a weak address that can cross threads
    /// and expires with the scope.
    pub fn inbox<T: Send + 'static>(&mut self, f: impl FnMut(&mut Cx, T) + 'static) -> Addr<T> {
        self.rt.inbox(self.scope, f)
    }
    /// Poll a local future on the UI thread. Removing the scope drops the future, including a
    /// pending wait.
    pub fn task(&mut self, f: impl Future<Output = ()> + 'static) {
        self.rt.task(self.scope, f);
    }
    /// A weak, local clock for an asynchronous operation owned by this scope.
    pub fn clock(&self) -> Clock {
        self.rt.clock(self.scope)
    }

    /// Run on the UI turn after a primary frame has been drawn.
    pub fn after_frame(&mut self, f: impl FnOnce(&mut Cx) + 'static) -> Timer {
        self.rt.run(self.scope, |cx| cx.after_frame(f))
    }

    /// A callback for the first frame of this scope.
    pub fn next_frame(&mut self, f: impl FnOnce(&mut Cx) + 'static) -> Timer {
        self.rt.run(self.scope, |cx| cx.next_frame(f))
    }
    /// Schedule a one-shot callback owned by this scope. The returned [Timer] can cancel it
    /// early.
    pub fn after(
        &mut self,
        delay: std::time::Duration,
        f: impl FnOnce(&mut Cx) + 'static,
    ) -> Timer {
        self.rt.run(self.scope, |cx| cx.after(delay, f))
    }
    /// Register cleanup for normal scope removal. Callbacks in a scope run in reverse order
    /// after its children.
    pub fn on_dispose(&mut self, f: impl FnOnce() + 'static) {
        self.rt.on_dispose(self.scope, f)
    }
    /// Give a group of builders a child lifetime without adding a layout box.
    pub fn scope(&mut self, build: impl FnOnce(&mut Ui)) {
        let scope = self.rt.child(self.scope);
        build(&mut Ui {
            rt: self.rt,
            tree: self.tree.clone(),
            scope,
            parent: self.parent,
        })
    }
    pub(crate) fn add(&mut self) -> View<'_> {
        let id = self.tree.borrow_mut().insert(Some(self.parent), self.scope);
        View {
            refreshed: false,
            tree: self.tree.clone(),
            id,
            rt: self.rt,
            scope: self.scope,
        }
    }
    fn container(&mut self, f: impl FnOnce(&mut Ui)) -> View<'_> {
        let v = self.add();
        f(&mut Ui {
            rt: v.rt,
            tree: v.tree.clone(),
            parent: v.id,
            scope: v.scope,
        });
        v
    }
    /// Observe the enclosing layout box while building its children.
    /// Skips structural fragments such as [Ui::show] and [Ui::each].
    /// At the window root this refers to the root itself.
    pub fn parent(&mut self) -> Parent<'_> {
        let tree = self.tree.borrow();
        let id = tree.containing_box(self.parent);
        Parent(View {
            refreshed: false,
            rt: self.rt,
            tree: self.tree.clone(),
            id,
            scope: tree.nodes[id].scope,
        })
    }

    /// Register window-wide key and action handlers, including when no
    /// child is focused. Only the root builder can modify the window root.
    pub fn root(&mut self) -> View<'_> {
        assert_eq!(
            self.parent,
            self.tree.borrow().root,
            "expected a window builder"
        );
        View {
            refreshed: false,
            rt: self.rt,
            tree: self.tree.clone(),
            id: self.parent,
            scope: self.scope,
        }
    }
    /// Arrange children from top to bottom in a flex container.
    pub fn column(&mut self, f: impl FnOnce(&mut Ui)) -> View<'_> {
        self.container(f)
    }
    /// Arrange children along the inline axis of a flex container.
    pub fn row(&mut self, f: impl FnOnce(&mut Ui)) -> View<'_> {
        self.container(f)
            .layout(|s| s.flex_direction = taffy::FlexDirection::Row)
    }
    /// Place children in a grid with equally weighted columns. A count of zero creates one
    /// column.
    pub fn grid(&mut self, columns: usize, f: impl FnOnce(&mut Ui)) -> View<'_> {
        self.container(f).layout(|s| {
            s.display = taffy::Display::Grid;
            s.grid_template_columns = vec![taffy::prelude::fr(1.); columns.max(1)]
        })
    }
    /// Place children in the same grid cell. Later siblings paint over earlier ones.
    pub fn stack(&mut self, f: impl FnOnce(&mut Ui)) -> View<'_> {
        self.grid(1, f).modify(|n| n.stack = true)
    }
    /// Clip a vertical flow to a scrollable viewport. Constrain its height to allow overflow.
    pub fn scroll(&mut self, f: impl FnOnce(&mut Ui)) -> View<'_> {
        self.container(f).modify(|n| {
            n.scrollable = true;
            n.role = Role::Scroll;
            n.clip = true;
            n.layout.style.flex_shrink = 1.;
            n.layout.style.overflow.y = taffy::Overflow::Scroll;
            n.layout.style.min_size.height = length(0.);
        })
    }
    /// Create a horizontal scrolling viewport. Use a row inside it for a horizontal flow.
    pub fn scroll_x(&mut self, f: impl FnOnce(&mut Ui)) -> View<'_> {
        self.scroll(f).layout(|s| {
            s.overflow.y = taffy::Overflow::Visible;
            s.overflow.x = taffy::Overflow::Scroll;
            s.min_size.width = length(0.);
            s.flex_direction = taffy::FlexDirection::Row;
        })
    }
    /// Allow content to overflow and scroll along both axes.
    pub fn scroll_both(&mut self, f: impl FnOnce(&mut Ui)) -> View<'_> {
        self.scroll(f).layout(|s| {
            s.overflow.x = taffy::Overflow::Scroll;
            s.min_size.width = length(0.);
        })
    }
    /// Add an empty box that takes a share of the remaining space on the flex axis.
    pub fn spacer(&mut self) -> View<'_> {
        self.add().grow()
    }
    /// Display plain text from a literal, read handle or tracked expression.
    pub fn text(&mut self, text: impl TextInput) -> View<'_> {
        let mut v = self.add().role(Role::Text);
        v.set_text(text);
        v
    }
    /// Draw an image with intrinsic dimensions. Use [View::image_options] to control fitting.
    pub fn image(&mut self, image: impl Input<Image>) -> View<'_> {
        self.add()
            .role(Role::Image)
            .prop(image, true, |n, v| n.image = Some(v))
    }
    /// Attach an editor to an existing draft. Only one view can hold
    /// the live selection and input-method session at a time.
    pub fn editor(&mut self, buffer: EditBuffer) -> View<'_> {
        let mut v = self.field();
        let editor = buffer.mount(&mut v);
        let convention = v.tree.borrow().editing_convention;
        editor.borrow_mut().convention = convention;
        v.modify(move |n| {
            n.text = Some(editor.borrow().text().into());
            n.attach_editor(Some(editor));
            n.edit_buffer = Some(buffer);
        })
    }

    fn field(&mut self) -> View<'_> {
        self.add().role(Role::TextInput).modify(|n| {
            n.scrollable = true;
            n.cursor = Some(Cursor::Text);
            n.clip = true;
            n.focusable = true;
        })
    }
    /// Edit a string in place. Committed edits update the state, while selection and IME
    /// composition stay with the field. For a persistent draft see [Ui::editor].
    pub fn text_field(&mut self, value: State<String>) -> View<'_> {
        let mut editor = Editor::default();
        editor.convention = self.tree.borrow().editing_convention;
        let mut v = self.field().modify(|n| {
            n.attach_editor(Some(Rc::new(RefCell::new(editor))));
            n.value = Some(value);
        });
        v.set_text(value);
        v
    }
    /// Add a custom drawing leaf. Its commands can be cached, so place side effects outside the
    /// paint callback.
    pub fn canvas(&mut self, paint: impl Fn(&mut Canvas<'_>) + 'static) -> View<'_> {
        self.element(Painted(paint))
    }
    /// Mount a custom leaf. Both a concrete [Element] and a
    /// `Box<dyn Element>` from a runtime-selected factory work here.
    pub fn element(&mut self, element: impl Into<Box<dyn Element>>) -> View<'_> {
        Self::attach(self.add(), element.into())
    }
    /// Mount ordinary children under a custom element. The element controls
    /// their size, placement and drawing order through [Element::layout].
    pub fn element_with_children(
        &mut self,
        element: impl Into<Box<dyn Element>>,
        children: impl FnOnce(&mut Ui),
    ) -> View<'_> {
        let v = self
            .container(children)
            .modify(|n| n.layout.placed = Some(Vec::new()));
        Self::attach(v, element.into())
    }
    fn attach<'a>(view: View<'a>, element: Box<dyn Element>) -> View<'a> {
        let mut view = view;
        let layout = view.tree.borrow().nodes[view.id].layout.placed.is_some();
        view.set_element(element, layout);
        view
    }
}
impl View<'_> {
    /// Add custom measurement and paint to the current box. If layout is
    /// true the element also places children through Element::layout.
    pub fn set_element(&mut self, element: Box<dyn Element>, layout: bool) {
        let id = self.id;
        let tree = self.tree.clone();
        {
            let mut tree = tree.borrow_mut();
            let node = &mut tree.nodes[id];
            assert!(
                node.custom.is_none(),
                "each view can host one custom element"
            );
            node.custom = Some(element);
            if layout {
                node.layout.placed.get_or_insert_default();
            }
            tree.change(id, true);
        }
        let update = tree.clone();
        self.rt.property(
            self.scope,
            move |rx| {
                let mut t = update.borrow_mut();
                let mut inv = Invalidate::default();
                if let Some(el) = t.nodes.get_mut(id).and_then(|n| n.custom.as_mut()) {
                    el.update(rx, &mut inv)
                }
                inv
            },
            move |rt, inv| {
                if inv.layout {
                    tree.borrow_mut().change(id, true)
                } else if inv.paint {
                    let mut t = tree.borrow_mut();
                    t.repaint(id);
                    // Custom clients can move their selection without a layout
                    // pass. Publish it before observers of this update run.
                    t.nodes[id].publish_editing(rt);
                }
            },
        );
    }
}
impl Ui<'_> {
    /// Swap a branch when its key changes. Only the mounted branch owns resources.
    pub fn switch<K: Clone + PartialEq + 'static>(
        &mut self,
        key: impl Into<Read<K>>,
        build: impl FnMut(&mut Ui, &K) + 'static,
    ) {
        self.branch::<K>(key.into(), build)
    }
    fn branch<K: PartialEq + 'static>(
        &mut self,
        key: impl Input<K>,
        mut build: impl FnMut(&mut Ui, &K) + 'static,
    ) {
        let v = self.add().modify(|n| n.fragment = true);
        let (id, tree) = (v.id, v.tree);
        let mut branch: Option<(K, ScopeId)> = None;
        v.rt.structure_input(v.scope, key, move |rt, key| {
            if branch.as_ref().is_some_and(|(old, _)| *old == key) {
                return;
            }
            if let Some((_, scope)) = branch.take() {
                let children = std::mem::take(&mut tree.borrow_mut().nodes[id].children);
                for child in children {
                    tree.borrow_mut().drop_branch(child)
                }
                rt.dispose(scope);
            }
            let scope = rt.child(v.scope);
            build(
                &mut Ui {
                    rt,
                    tree: tree.clone(),
                    scope,
                    parent: id,
                },
                &key,
            );
            branch = Some((key, scope));
        });
    }
    /// Mount a branch while the condition is true. Hiding it disposes its scope. Use
    /// [View::visible] to keep the subtree mounted instead.
    pub fn show(&mut self, visible: impl Input<bool>, mut build: impl FnMut(&mut Ui) + 'static) {
        self.branch::<bool>(visible, move |ui, show| {
            if *show {
                build(ui)
            }
        })
    }
}

/// Read-only access to the layout box enclosing a child builder.
/// Its signals belong to the container and can outlive a conditional child.
/// Apply modifiers and handlers to the [View] returned by the container.
pub struct Parent<'a>(View<'a>);

impl Parent<'_> {
    /// Hover, press and focus state, including focus within the container.
    pub fn interaction(&mut self) -> Read<Interaction> {
        self.0.interaction()
    }
    /// The container's latest placement, refreshed after layout.
    pub fn geometry(&mut self) -> Read<Geometry> {
        self.0.geometry()
    }
    /// Address requests such as focus or scroll to the enclosing box.
    pub fn target(&self) -> Target {
        self.0.target()
    }
}

/// A mounted box. Chained modifiers apply to this box in declaration order.
pub struct View<'a> {
    pub(crate) rt: &'a mut Runtime,
    pub(crate) tree: TreeRef,
    pub(crate) id: NodeId,
    pub(crate) scope: ScopeId,
    refreshed: bool,
}
impl View<'_> {
    /// Get this mount's window-local identity for host queries such as [App::bounds].
    pub fn id(&self) -> NodeId {
        self.id
    }
    /// Like [Ui::effect] in the scope that built this view. A decorator can
    /// subscribe to placement or interaction and still return the same view.
    pub fn effect<T: 'static>(
        &mut self,
        read: impl Fn(&Rx) -> T + 'static,
        apply: impl FnMut(&mut Cx, T) + 'static,
    ) {
        self.rt.effect(self.scope, read, apply)
    }
    /// Attach a weak delivery address without borrowing the parent builder.
    /// The address closes with the current mounting scope, as in [Ui::inbox].
    pub fn inbox<T: Send + 'static>(
        &mut self,
        receive: impl FnMut(&mut Cx, T) + 'static,
    ) -> Addr<T> {
        self.rt.inbox(self.scope, receive)
    }
    /// Register cleanup with this view's existing scope. Hiding or moving
    /// a view does not dispose the scope.
    pub fn on_dispose(&mut self, cleanup: impl FnOnce() + 'static) {
        self.rt.on_dispose(self.scope, cleanup)
    }
    /// Observe hover, press and focus, including focus within the subtree. Multiple readers
    /// share one signal.
    pub fn interaction(&mut self) -> Read<Interaction> {
        let mut t = self.tree.borrow_mut();
        let n = &mut t.nodes[self.id];
        n.interaction
            .get_or_insert_with(|| self.rt.state(self.scope, n.input))
            .read()
    }
    fn modify(self, f: impl FnOnce(&mut Node)) -> Self {
        f(&mut self.tree.borrow_mut().nodes[self.id]);
        self
    }
    fn prop<T: 'static>(
        self,
        value: impl Input<T>,
        layout: bool,
        f: impl Fn(&mut Node, T) + 'static,
    ) -> Self {
        let (tree, id) = (self.tree.clone(), self.id);
        self.rt.bind(self.scope, value, move |v| {
            let mut tree = tree.borrow_mut();
            if let Some(n) = tree.nodes.get_mut(id) {
                f(n, v);
                tree.change(id, layout)
            }
        });
        self
    }
    fn set_text(&mut self, text: impl TextInput) {
        let (tree, id) = (self.tree.clone(), self.id);
        self.rt.bind_text(self.scope, text, move |s| {
            let mut tree = tree.borrow_mut();
            let Some(n) = tree.nodes.get_mut(id) else {
                return;
            };
            if n.text.as_deref() != Some(&s) {
                if let Some(editor) = n.editor.as_mut() {
                    editor.borrow_mut().sync(&s)
                }
                n.text = Some(s.into());
                tree.change(id, true);
            }
        })
    }
    // A retained box may already have valid layout and draw caches
    // when a decorator first appears in its configuration.
    fn restyle(self, layout: bool, f: impl FnOnce(&mut Node)) -> Self {
        {
            let mut tree = self.tree.borrow_mut();
            f(&mut tree.nodes[self.id]);
            if self.refreshed {
                tree.change(self.id, layout);
            }
        }
        self
    }
    /// Edit the underlying Taffy style once during construction. Use [Self::layout_with] for
    /// changing inputs.
    pub fn layout(self, f: impl FnOnce(&mut Style)) -> Self {
        self.restyle(true, |n| f(&mut n.layout.style))
    }
    /// Bind a subset of the layout properties without rebuilding this view.
    pub fn layout_with<T: 'static>(
        self,
        input: impl Input<T>,
        set: impl Fn(&mut Style, T) + 'static,
    ) -> Self {
        self.prop(input, true, move |n, value| set(&mut n.layout.style, value))
    }
    /// Set the preferred width in logical pixels, subject to the layout constraints.
    pub fn width(self, w: impl Input<f32>) -> Self {
        self.property(Property::Width, w, |n, v| {
            n.layout.style.size.width = length(v)
        })
    }
    /// Set the preferred height in logical pixels, subject to the layout constraints.
    pub fn height(self, h: impl Input<f32>) -> Self {
        self.property(Property::Height, h, |n, v| {
            n.layout.style.size.height = length(v)
        })
    }
    /// Set both preferred dimensions in logical pixels.
    pub fn size(self, w: f32, h: f32) -> Self {
        self.width(w).height(h)
    }
    /// Set both dimensions to 100% of the containing block. For a share of the remaining space
    /// along one axis use [Self::grow].
    pub fn fill(mut self) -> Self {
        self.replace(Property::Width);
        self.replace(Property::Height);
        self.layout(|s| {
            s.size = taffy::Size {
                width: percent(1.),
                height: percent(1.),
            }
        })
    }
    /// Share surplus space along the flex axis with other growing children. Sets growth and
    /// shrink factors to one, with zero basis and minimum dimensions.
    pub fn grow(self) -> Self {
        self.layout(|s| {
            s.flex_grow = 1.;
            s.flex_shrink = 1.;
            s.flex_basis = length(0.);
            s.min_size = taffy::Size {
                width: length(0.),
                height: length(0.),
            }
        })
    }
    /// Set spacing between adjacent rows and columns in logical pixels. For space at the
    /// container edges use [Self::padding].
    pub fn gap(self, gap: impl Input<f32>) -> Self {
        self.property(Property::Gap, gap, |n, v| {
            n.layout.style.gap = taffy::Size {
                width: length(v),
                height: length(v),
            }
        })
    }
    /// Inset the contents by the same number of logical pixels on each side.
    pub fn padding(self, p: impl Input<f32>) -> Self {
        self.property(Property::Padding, p, |n, v| {
            n.layout.style.padding = taffy::Rect {
                left: length(v),
                right: length(v),
                top: length(v),
                bottom: length(v),
            }
        })
    }
    /// Independent logical insets, for example the safe area of a window.
    pub fn padding_edges(self, edges: impl Input<Edges>) -> Self {
        self.property(Property::Padding, edges, |n, e| {
            n.layout.style.padding = taffy::Rect {
                left: length(e.left),
                right: length(e.right),
                top: length(e.top),
                bottom: length(e.bottom),
            }
        })
    }
    /// Set horizontal and vertical insets independently in logical pixels.
    pub fn padding_xy(mut self, x: f32, y: f32) -> Self {
        self.replace(Property::Padding);
        self.layout(|s| {
            s.padding = taffy::Rect {
                left: length(x),
                right: length(x),
                top: length(y),
                bottom: length(y),
            }
        })
    }
    /// Center the children along the main and cross axes of this container.
    pub fn center(self) -> Self {
        self.layout(|s| {
            s.align_items = taffy::AlignItems::CENTER;
            s.justify_content = taffy::JustifyContent::CENTER
        })
    }
    /// Remove this box from normal flow and position it at a left and top offset in its
    /// containing block.
    pub fn position(self, p: impl Input<Point>) -> Self {
        self.property(Property::Position, p, |n, v| {
            n.layout.style.position = taffy::Position::Absolute;
            n.layout.style.inset.left = length(v.x);
            n.layout.style.inset.top = length(v.y)
        })
    }
    /// Fill this box with a solid color.
    pub fn background(self, c: impl Input<Color>) -> Self {
        self.property(Property::Background, c, |n, c| n.bg = c)
    }
    /// A size-relative background above the solid base and below the border.
    pub fn gradient(self, gradient: impl Input<LinearGradient>) -> Self {
        self.property(Property::Gradient, gradient, |n, v| n.gradient = Some(v))
    }
    /// Use this background while the pointer is over the view.
    pub fn hover(self, c: Color) -> Self {
        self.restyle(false, |n| n.hot = Some(c))
    }
    /// Use this background while the view is pressed.
    pub fn pressed(self, c: Color) -> Self {
        self.restyle(false, |n| n.active = Some(c))
    }
    /// Set the foreground color inherited by text and custom drawing in this subtree.
    pub fn color(self, c: impl Input<Color>) -> Self {
        self.property(Property::Color, c, |n, c| n.color = Some(c))
    }
    /// Set the font inherited by this view and its descendants.
    pub fn font(self, font: impl Input<Font>) -> Self {
        self.property(Property::Font, font, |n, f| n.font = Some(f))
    }
    /// Override the inherited font size in logical pixels.
    pub fn font_size(self, px: impl Input<f32>) -> Self {
        self.property(Property::FontSize, px, |n, v| {
            n.font_size = Some(v.max(0.1))
        })
    }
    /// Apply styles to ranges of the text in UTF-8 bytes.
    pub fn spans(self, spans: impl Input<Vec<TextSpan>>) -> Self {
        self.modify(|n| n.styled_text = true)
            .property(Property::Spans, spans, |n, spans| {
                if n.spans != spans {
                    n.spans = spans;
                    n.text_revision = None;
                }
            })
    }
    /// Bind paragraph settings for the text on this view.
    pub fn text_options(self, options: impl Input<TextOptions>) -> Self {
        self.property(Property::TextOptions, options, |n, mut options| {
            if n.properties.line_height {
                options.line_height = n.text_options.line_height;
            }
            if n.properties.align {
                options.align = n.text_options.align;
            }
            if n.properties.wrap {
                options.wrap = true;
            }
            if n.properties.clamp {
                options.ellipsis = true;
                options.max_lines = n.text_options.max_lines;
            }
            n.text_options = options;
            if options.wrap || options.ellipsis {
                n.layout.style.flex_shrink = 1.;
                n.layout.style.min_size.width = length(0.);
            }
        })
    }
    /// Set line height in logical pixels, independently of the font size.
    pub fn line_height(self, px: impl Input<f32>) -> Self {
        self.property(Property::LineHeight, px, |n, height| {
            n.text_options.line_height = Some(height)
        })
    }
    /// Align each line of text within its available width.
    pub fn text_align(self, align: impl Input<TextAlign>) -> Self {
        self.property(Property::TextAlign, align, |n, align| {
            n.text_options.align = align
        })
    }
    /// Show up to this many wrapped lines and truncate the rest with an ellipsis.
    pub fn line_clamp(self, count: usize) -> Self {
        self.wrap().modify(|n| {
            n.properties.clamp = true;
            n.text_options.ellipsis = true;
            n.text_options.max_lines = count;
        })
    }
    /// Allow the view to shrink and its text to wrap onto multiple lines. In an editor use
    /// [Self::multiline] to also accept line breaks.
    pub fn wrap(self) -> Self {
        self.restyle(true, |n| {
            n.properties.wrap = true;
            n.text_options.wrap = true;
            n.layout.style.flex_shrink = 1.;
            n.layout.style.min_size.width = length(0.)
        })
    }
    /// Draw the current border as dashes, following the corner radii.
    pub fn dashed(self) -> Self {
        self.restyle(false, |n| n.dashed = true)
    }
    /// Paint a uniform border on all four edges. Use padding to reserve space for it.
    pub fn border(self, w: f32, c: Color) -> Self {
        self.borders(Edges::all(w), c)
    }
    /// Append one exterior shadow to this box, after the shadows bound by [Self::shadows].
    pub fn shadow(self, offset: Point, blur: f32, c: Color) -> Self {
        self.restyle(false, |n| {
            n.properties.appended_shadows += 1;
            n.shadows.push(BoxShadow {
                offset,
                blur,
                color: c,
                ..Default::default()
            })
        })
    }
    /// Set the radii of the four corners independently.
    pub fn corners(self, value: impl Input<Corners>) -> Self {
        self.property(Property::Corners, value, |n, c| n.corners = c)
    }
    /// Paint each edge with its own width and a shared color. These widths do not change layout.
    pub fn borders(self, widths: impl Input<Edges>, color: impl Input<Color>) -> Self {
        self.property(Property::Border, widths, |n, w| n.border = w)
            .property(Property::BorderColor, color, |n, c| n.border_color = c)
    }
    /// Bind the shadow list, preserving any individual shadows added by [Self::shadow].
    pub fn shadows(self, value: impl Input<Vec<BoxShadow>>) -> Self {
        self.property(Property::Shadows, value, |n, mut s| {
            let suffix = n.shadows.len() - n.properties.appended_shadows;
            s.extend_from_slice(&n.shadows[suffix..]);
            n.shadows = s;
        })
    }
    /// Set how an image fits and aligns within the content box.
    pub fn image_options(self, value: impl Input<ImageOptions>) -> Self {
        self.property(Property::ImageOptions, value, |n, o| n.image_options = o)
    }
    /// Round all four corners by the same amount in logical pixels.
    pub fn radius(self, r: impl Input<f32>) -> Self {
        self.property(Property::Corners, r, |n, v| n.corners = Corners::all(v))
    }
    /// Multiply the opacity of this view and its descendants.
    pub fn opacity(self, v: impl Input<f32>) -> Self {
        self.property(Property::Opacity, v, |n, v| n.opacity = v.clamp(0., 1.))
    }
    /// Apply an affine transform to painting and hit testing after layout.
    pub fn transform(self, m: impl Input<Affine>) -> Self {
        self.property(Property::Transform, m, |n, v| n.transform = v)
    }
    /// Clip child drawing and hit testing to this box, respecting its rounded corners.
    pub fn clip(self) -> Self {
        self.modify(|n| n.clip = true)
    }
    /// Show or hide this subtree while keeping its state mounted. Hidden boxes take no layout
    /// space.
    pub fn visible(self, v: impl Input<bool>) -> Self {
        self.property(Property::Visible, v, |n, v| n.hidden = !v)
    }
    /// Publish the current selection state to assistive technology.
    pub fn selected(self, v: impl Input<bool>) -> Self {
        self.property(Property::Selected, v, |n, v| n.selected = v)
    }
    /// Disable input for the subtree while this value is false.
    pub fn enabled(self, v: impl Input<bool>) -> Self {
        self.property(Property::Enabled, v, |n, v| n.enabled = v)
    }
    /// Request the pointer cursor over this view.
    pub fn cursor(self, cursor: impl Input<Cursor>) -> Self {
        self.property(Property::Cursor, cursor, |n, c| n.cursor = Some(c))
    }
    /// Control whether this view and its children participate in pointer hit testing.
    pub fn pointer_events(self, mode: impl Input<PointerEvents>) -> Self {
        self.property(Property::PointerEvents, mode, |n, m| n.pointer_events = m)
    }
    /// Hold the middle mouse button to pan an overflowing viewport. Off by default.
    pub fn middle_scroll(self, enabled: impl Input<bool>) -> Self {
        self.property(Property::MiddleScroll, enabled, |n, b| n.middle_scroll = b)
    }
    /// Disable user scrolling while allowing programmatic movement.
    pub fn user_scroll(self, enabled: impl Input<bool>) -> Self {
        self.property(Property::UserScroll, enabled, |n, b| n.user_scroll = b)
    }
    /// Positive indices precede ordinary tab stops. Negative indices opt out
    /// of tab traversal while remaining focusable by code.
    pub fn tab_index(self, index: i32) -> Self {
        self.modify(|n| {
            n.focusable = true;
            n.tab_index = index
        })
    }
    /// Keep Tab and Shift+Tab within this subtree while it contains focus.
    pub fn tab_scope(self) -> Self {
        self.modify(|n| n.tab_scope = true)
    }
    /// Allow this view to receive keyboard focus.
    pub fn focusable(self) -> Self {
        self.modify(|n| n.focusable = true)
    }
    /// Set whether a primary press moves focus to this view or an ancestor.
    /// Disable this on editing tools to keep the text field active during
    /// a click or tap. Tab and explicit focus requests still work.
    pub fn focus_on_press(self, enabled: bool) -> Self {
        self.modify(|n| n.focus_on_press = enabled)
    }
    /// Metadata for the platform accessibility tree. The visual layout is unchanged.
    pub fn accessibility(self, info: impl Input<Accessibility>) -> Self {
        self.property(Property::Accessibility, info, |n, info| {
            n.access = Some(Arc::new(info))
        })
    }
    /// Handle an accessibility action during event routing. Return true to consume it.
    pub fn on_access(
        self,
        mut handler: impl FnMut(&mut Cx, &AccessAction) -> bool + 'static,
    ) -> Self {
        self.on_event(move |cx, event| match event {
            Event::Access(action) => handler(cx, action),
            _ => false,
        })
    }
    /// Describe the function of this view to assistive technology.
    pub fn role(self, r: Role) -> Self {
        self.modify(|n| n.role = r)
    }
    /// Set the accessible name. This does not draw a visible label.
    pub fn name(self, label: impl TextInput) -> Self {
        self.assign(Property::Name, |rt, scope, tree, id| {
            rt.bind_text(scope, label, move |v| {
                let mut tree = tree.borrow_mut();
                if let Some(n) = tree.nodes.get_mut(id) {
                    n.name = v;
                    tree.change(id, false)
                }
            });
        })
    }
    /// Set a lookup key for [App::find]. Use a unique key within the window.
    pub fn test_id(self, id: impl Into<String>) -> Self {
        self.modify(|n| n.key = id.into())
    }
    /// Configure input purpose, editing limits, selection and caret for a built-in editor.
    pub fn field_options(self, options: impl Input<FieldOptions>) -> Self {
        self.property(Property::FieldOptions, options, |n, mut options| {
            if let Some(mut e) = n.editor.as_deref().map(RefCell::borrow_mut) {
                if n.properties.read_only {
                    options.read_only = e.options.read_only;
                }
                if options.read_only || options.purpose != e.options.purpose {
                    e.apply(&TextEdit::Cancel);
                }
                e.options = options;
            }
        })
    }
    /// Allow selection without editing. Switching to read-only cancels active composition.
    pub fn read_only(self, read_only: impl Input<bool>) -> Self {
        self.property(Property::ReadOnly, read_only, |n, read_only| {
            if let Some(mut e) = n.editor.as_deref().map(RefCell::borrow_mut) {
                e.options.read_only = read_only;
                if read_only && e.is_composing() {
                    e.apply(&TextEdit::Cancel);
                    n.text_width = f32::NAN;
                }
            }
        })
    }
    /// Validate a complete candidate value. Preedit remains private until commit.
    pub fn filter_edit(self, accept: impl Fn(&str) -> bool + 'static) -> Self {
        self.modify(|n| {
            if let Some(mut e) = n.editor.as_deref().map(RefCell::borrow_mut) {
                e.set_filter(accept)
            }
        })
    }
    /// Enable wrapping and line breaks in a built-in editor.
    pub fn multiline(self) -> Self {
        self.wrap().modify(|n| {
            if let Some(mut e) = n.editor.as_deref().map(RefCell::borrow_mut) {
                e.multiline = true
            }
        })
    }
    /// Show a hint in an empty text field without changing the bound value.
    pub fn placeholder(self, s: impl Into<String>) -> Self {
        self.restyle(true, |n| n.placeholder = s.into())
    }
    /// Receive paste commands from this node and its descendants, including
    /// the browser's own menu in a native field. Return true to take over
    /// (for example to read files), false to continue toward the default
    /// text insertion. Keyboard shortcuts get the first chance to handle it.
    pub fn on_paste(self, mut f: impl FnMut(&mut Cx) -> bool + 'static) -> Self {
        self.modify(|n| n.watches_paste = true)
            .on_event(move |cx, event| {
                matches!(event, Event::TextCommand(TextCommand::Paste)) && f(cx)
            })
    }
    /// Listen at the target or during bubbling. Return true to consume the event.
    pub fn on_event(self, f: impl FnMut(&mut Cx, &Event) -> bool + 'static) -> Self {
        self.modify(|n| n.events.push(Box::new(f)))
    }
    /// Observe presses outside this subtree, even when the pressed target
    /// cannot take focus. Return true to consume the press.
    pub fn on_pointer_down_outside(
        self,
        mut handle: impl FnMut(&mut Cx, Button, Point) -> bool + 'static,
    ) -> Self {
        self.modify(|n| n.watches_outside = true).on_event(move |cx, event| {
            matches!(event, Event::PointerDownOutside { button, position, .. } if handle(cx, *button, *position))
        })
    }
    /// Listen on the way from the root to the event target. Return true to consume the event
    /// before it reaches descendants.
    pub fn on_capture(self, f: impl FnMut(&mut Cx, &Event) -> bool + 'static) -> Self {
        self.modify(|n| n.capture.push(Box::new(f)))
    }
    /// Make this view focusable and handle activation by pointer, keyboard or accessibility. A
    /// plain group or label receives the button role.
    pub fn on_activate(self, mut f: impl FnMut(&mut Cx) + 'static) -> Self {
        self.modify(|n| {
            n.clickable = true;
            n.focusable = true;
            if matches!(n.role, Role::Group | Role::Text) {
                n.role = Role::Button
            }
        })
        .on_event(move |cx, e| {
            if *e == Event::Activate {
                f(cx);
                true
            } else {
                false
            }
        })
    }
}
mod canvas;
pub(crate) use canvas::LocalPaint;
mod branch;
mod presentation;
pub use branch::Branch;
pub use presentation::Presentation;
mod list;
mod list_control;
pub use list::ListMetrics;
pub(crate) use list::refresh_lists;
use list_control::ListRequest;
pub use list_control::{ListAlign, ListInfo, ListPosition, ListRow};

mod popup;
use popup::Overlay;
pub use popup::{Placement, PopupAlign, PopupMode, PopupOptions, Side};

mod shortcuts;
pub(crate) use shortcuts::NavigateBack;
use shortcuts::{ActionHandler, Binding, CapturedKey};

pub(crate) type AfterRequests = Box<dyn FnOnce(&mut Cx)>;

pub(crate) enum Request {
    Window(WindowRequest),
    After(AfterRequests),
    Focus(NodeId),
    Edit(NodeId, TextEdit),
    Reveal(NodeId),
    Scroll(NodeId, Point),
    ScrollBy(NodeId, Point),
    ScrollAt(NodeId, Point, Point),
    List(NodeId, ListRequest),
    Action(NodeId, Box<dyn std::any::Any>),
    FocusAction(Box<dyn std::any::Any>),
    Hold(u64),
    ScrollMotion(NodeId, u64, Point),
    Blur(NodeId),
}

/// A window-local address used from events, effects and inbox callbacks.
/// Requests to an unmounted element expire, even if its slot has been reused.
#[derive(Clone, Copy)]
pub struct Target {
    id: NodeId,
    pub(crate) requests: State<Vec<Request>>,
}
impl Target {
    /// The identity of this mount, including its slot generation.
    pub fn id(self) -> NodeId {
        self.id
    }
    /// Send a typed action after the handler's borrow is released.
    pub fn action(self, cx: &mut Cx, action: impl std::any::Any) {
        self.requests
            .update(cx, |q| q.push(Request::Action(self.id, Box::new(action))))
    }
    /// Queue keyboard focus for this view if it remains focusable in the active scope.
    pub fn focus(self, cx: &mut Cx) {
        self.requests
            .update(cx, |queue| queue.push(Request::Focus(self.id)))
    }
    /// Clear keyboard focus only if this view still has it when the request runs.
    pub fn blur(self, cx: &mut Cx) {
        self.requests
            .update(cx, |queue| queue.push(Request::Blur(self.id)))
    }
    /// Queue scrolling of enclosing viewports to bring this view into sight.
    pub fn reveal(self, cx: &mut Cx) {
        self.requests
            .update(cx, |queue| queue.push(Request::Reveal(self.id)))
    }
    /// Queue relative scrolling of this viewport in logical pixels.
    pub fn scroll_by(self, cx: &mut Cx, delta: Point) {
        self.requests
            .update(cx, |queue| queue.push(Request::ScrollBy(self.id, delta)))
    }
    /// Scroll at a window point during e.g. a selection drag. Only act
    /// while the hit remains in this subtree. An enclosing scroll view
    /// can handle the request when the inner content cannot move.
    pub fn scroll_at(self, cx: &mut Cx, position: Point, delta: Point) {
        self.requests.update(cx, |queue| {
            queue.push(Request::ScrollAt(self.id, position, delta))
        })
    }
    /// Queue an absolute content offset in logical pixels. Each axis is clamped to its scroll
    /// range.
    pub fn scroll_to(self, cx: &mut Cx, offset: Point) {
        self.requests
            .update(cx, |queue| queue.push(Request::Scroll(self.id, offset)))
    }
}
impl View<'_> {
    /// Request focus after mounting and placement. The view must be focusable.
    pub fn take_focus(&mut self) {
        let target = self.target();
        self.rt.run(self.scope, |cx| target.focus(cx));
    }
    /// Get a weak destination for requests issued after construction.
    pub fn target(&self) -> Target {
        Target {
            id: self.id,
            requests: self.tree.borrow().requests,
        }
    }
}
