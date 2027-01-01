use super::*;
#[derive(Clone)]
pub struct Presentation {
    pub layout: Style,
    pub stack: bool,
    pub popup: Option<PopupOptions>,
    pub hidden: bool,
    pub test_id: String,
    pub role: Role,
    pub access: Option<Arc<Accessibility>>,
    pub name: String,
    pub enabled: bool,
    pub focusable: bool,
    pub tab_index: i32,
    pub tab_scope: bool,
    pub selected: bool,
    pub clickable: bool,
    pub pointer_events: PointerEvents,
    pub cursor: Option<Cursor>,
    pub clip: bool,
    pub user_scroll: bool,
    pub middle_scroll: bool,
    pub transform: Affine,
    pub color: Option<Color>,
    pub background: Color,
    pub gradient: Option<LinearGradient>,
    pub hover: Option<Color>,
    pub pressed: Option<Color>,
    pub opacity: f32,
    pub border: Edges,
    pub border_color: Color,
    pub dashed: bool,
    pub corners: Corners,
    pub shadows: Vec<BoxShadow>,
    pub text: Option<Arc<str>>,
    pub editor: Option<Rc<RefCell<Editor>>>,
    pub inline_offsets: Vec<usize>,
    pub placeholder: String,
    pub font: Option<Font>,
    pub text_options: TextOptions,
    pub spans: Vec<TextSpan>,
    pub text_marks: Vec<(std::ops::Range<usize>, Color)>,
    pub links: Vec<std::ops::Range<usize>>,
    pub image: Option<Image>,
    pub image_options: ImageOptions,
}

impl Default for Presentation {
    fn default() -> Self {
        Self {
            layout: Style {
                flex_direction: taffy::FlexDirection::Column,
                flex_shrink: 0.,
                ..Default::default()
            },
            stack: false,
            popup: None,
            hidden: false,
            test_id: String::new(),
            role: Role::Group,
            access: None,
            name: String::new(),
            enabled: true,
            focusable: false,
            tab_index: 0,
            tab_scope: false,
            selected: false,
            clickable: false,
            pointer_events: PointerEvents::Auto,
            cursor: None,
            clip: false,
            user_scroll: true,
            middle_scroll: false,
            transform: Affine::IDENTITY,
            color: None,
            background: Color::TRANSPARENT,
            gradient: None,
            hover: None,
            pressed: None,
            opacity: 1.,
            border: Edges::ZERO,
            dashed: false,
            border_color: Color::TRANSPARENT,
            corners: Corners::ZERO,
            shadows: Vec::new(),
            text: None,
            editor: None,
            inline_offsets: Vec::new(),
            placeholder: String::new(),
            font: None,
            text_options: TextOptions::default(),
            spans: Vec::new(),
            text_marks: Vec::new(),
            links: Vec::new(),
            image: None,
            image_options: ImageOptions::default(),
        }
    }
}

impl Presentation {
    pub(super) fn update(mut self, tree: &mut Tree, id: NodeId) {
        if let Some(options) = self.popup {
            self.layout.position = taffy::Position::Absolute;
            if options.mode == PopupMode::Passive {
                self.pointer_events = PointerEvents::None;
            }
            if options.mode == PopupMode::Modal && self.role == Role::Group {
                self.role = Role::Dialog;
            }
        }
        let version = self.editor.as_ref().map(|editor| {
            let mut e = editor.borrow_mut();
            e.convention = tree.editing_convention;
            self.role = Role::TextInput;
            self.cursor = Some(Cursor::Text);
            self.clip = true;
            self.focusable = true;
            self.text.get_or_insert_with(|| Arc::from(e.text()));
            FieldVersion {
                revision: e.revision,
                selection: e.presented_selection(),
                options: e.options,
                multiline: e.multiline,
            }
        });
        let n = &mut tree.nodes[id];
        let scrollable = self.editor.is_some()
            || self.layout.overflow.x == taffy::Overflow::Scroll
            || self.layout.overflow.y == taffy::Overflow::Scroll;
        let replaced = n.custom.take().is_some();
        if replaced {
            n.layout.placed = None;
        }
        let new_editor = match (&n.editor, &self.editor) {
            (Some(a), Some(b)) => !Rc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        };
        let inline = n
            .inline
            .as_deref()
            .map_or(&[][..], |i| i.offsets.as_slice())
            != self.inline_offsets;
        if inline {
            if self.inline_offsets.is_empty() {
                n.layout.placed = None;
                n.inline = None;
            } else {
                n.layout.placed.get_or_insert_default();
                n.inline.get_or_insert_default().offsets = self.inline_offsets;
            }
        }
        let layout = inline
            || replaced
            || n.overlay.is_some() != self.popup.is_some()
            || new_editor
            || match (&n.field_version, &version) {
                (Some(a), Some(b)) => {
                    a.revision != b.revision
                        || a.multiline != b.multiline
                        || a.options.purpose != b.options.purpose
                }
                _ => false,
            }
            || n.style != self.layout
            || n.stack != self.stack
            || n.hidden != self.hidden
            || n.text != self.text
            || n.font != self.font
            || n.text_options != self.text_options
            || n.spans != self.spans
            || n.image.as_ref().map(|i| (i.width, i.height))
                != self.image.as_ref().map(|i| (i.width, i.height));
        let paint = layout
            || n.overlay.map(|popup| popup.options) != self.popup
            || n.field_version != version
            || n.placeholder != self.placeholder
            || n.role != self.role
            || n.name != self.name
            || n.access != self.access
            || n.enabled != self.enabled
            || n.focusable != self.focusable
            || n.tab_scope != self.tab_scope
            || n.tab_index != self.tab_index
            || n.selected != self.selected
            || n.clickable != self.clickable
            || n.pointer_events != self.pointer_events
            || n.cursor != self.cursor
            || n.links != self.links
            || n.text_marks != self.text_marks
            || n.clip != self.clip
            || n.user_scroll != self.user_scroll
            || n.middle_scroll != self.middle_scroll
            || n.transform != self.transform
            || n.color != self.color
            || n.bg != self.background
            || n.gradient != self.gradient
            || n.hot != self.hover
            || n.active != self.pressed
            || n.opacity != self.opacity
            || n.border != self.border
            || n.border_color != self.border_color
            || n.dashed != self.dashed
            || n.corners != self.corners
            || n.shadows != self.shadows
            || n.image_options != self.image_options
            || match (&n.image, &self.image) {
                (Some(a), Some(b)) => !Arc::ptr_eq(&a.pixels, &b.pixels),
                _ => false,
            };
        n.key = self.test_id;
        n.actions.clear();
        n.layout_sample = None;
        n.adjust = None;
        n.captured_keys.clear();
        n.shortcuts.clear();
        if let Some(slot) = &n.observed {
            slot.borrow_mut().take();
        }
        if let Some(slot) = &n.observed_children {
            slot.borrow_mut().take();
        }
        n.events.clear();
        n.edit_listener = None;
        n.capture.clear();
        n.drag_source = None;
        n.watches_outside = false;
        n.watches_paste = false;
        if !paint {
            return;
        }
        if layout {
            n.style = self.layout;
            n.stack = self.stack;
            n.hidden = self.hidden;
            n.scrollable = scrollable;
            n.text = self.text;
            n.font = self.font;
            n.text_options = self.text_options;
            n.styled_text = !self.spans.is_empty() || n.inline.is_some();
            n.spans = self.spans;
            if !scrollable {
                n.scroll = Point::ZERO;
            }
        }
        n.overlay = self.popup.map(|options| Overlay {
            open: None,
            options,
        });
        n.editor = self.editor;
        n.field_version = version;
        n.placeholder = self.placeholder;
        n.role = self.role;
        n.access = self.access;
        n.name = self.name;
        n.enabled = self.enabled;
        n.focusable = self.focusable;
        n.tab_index = self.tab_index;
        n.tab_scope = self.tab_scope;
        n.selected = self.selected;
        n.clickable = self.clickable;
        n.pointer_events = self.pointer_events;
        n.cursor = self.cursor;
        n.links = self.links;
        n.text_marks = self.text_marks;
        n.clip = self.clip;
        n.user_scroll = self.user_scroll;
        n.middle_scroll = self.middle_scroll;
        n.transform = self.transform;
        n.color = self.color;
        n.bg = self.background;
        n.gradient = self.gradient;
        n.hot = self.hover;
        n.active = self.pressed;
        n.opacity = self.opacity;
        n.border = self.border;
        n.border_color = self.border_color;
        n.dashed = self.dashed;
        n.corners = self.corners;
        n.shadows = self.shadows;
        n.image = self.image;
        n.image_options = self.image_options;
        tree.change(id, layout)
    }
}

impl View<'_> {
    pub fn take_focus(&mut self) {
        let target = self.target();
        self.rt.run(self.scope, |cx| target.focus(cx));
    }
}

type OnLayout = Box<dyn FnMut(&mut Cx, Geometry)>;
pub(super) type Observed = Rc<RefCell<Option<OnLayout>>>;

impl View<'_> {
    pub fn observe_geometry(&mut self, f: impl FnMut(&mut Cx, Geometry) + 'static) {
        let mut tree = self.tree.borrow_mut();
        let node = &mut tree.nodes[self.id];
        if let Some(listener) = &node.observed {
            listener.replace(Some(Box::new(f)));
            return;
        }
        let listener: Observed = Rc::new(RefCell::new(Some(Box::new(f))));
        node.observed = Some(listener.clone());
        drop(tree);
        let geometry = self.geometry();
        self.effect(
            move |rx| geometry.get(rx),
            move |cx, layout| {
                if let Some(f) = listener.borrow_mut().as_mut() {
                    f(cx, layout);
                }
            },
        );
    }
}

type ChildrenHandler = Box<dyn FnMut(&mut Cx, &[Rect])>;
pub(super) type ObservedChildren = Rc<RefCell<Option<ChildrenHandler>>>;

impl View<'_> {
    pub fn set_element(&mut self, element: Box<dyn Element>, layout_children: bool) {
        let mut tree = self.tree.borrow_mut();
        let node = &mut tree.nodes[self.id];
        node.custom = Some(element);
        node.layout.placed = layout_children.then(Vec::new);
        tree.change(self.id, true);
    }

    pub fn observe_children(&mut self, f: impl FnMut(&mut Cx, &[Rect]) + 'static) {
        let mut tree = self.tree.borrow_mut();
        let node = &mut tree.nodes[self.id];
        if let Some(listener) = &node.observed_children {
            listener.replace(Some(Box::new(f)));
            return;
        }
        let listener: ObservedChildren = Rc::new(RefCell::new(Some(Box::new(f))));
        node.observed_children = Some(listener.clone());
        drop(tree);
        let geometry = self.child_geometry();
        self.effect(
            move |rx| {
                geometry.with(rx, |boxes| {
                    boxes
                        .iter()
                        .map(|item| item.geometry.bounds)
                        .collect::<Vec<_>>()
                })
            },
            move |cx, layout| {
                if let Some(f) = listener.borrow_mut().as_mut() {
                    f(cx, &layout);
                }
            },
        );
    }
}
