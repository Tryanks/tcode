use super::*;
use std::{
    any::{Any, TypeId},
    collections::{HashMap, VecDeque},
};

#[derive(Clone, Debug)]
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
    pub transform: Affine,
    pub color: Option<Color>,
    pub background: Color,
    pub gradient: Option<LinearGradient>,
    pub hover: Option<Color>,
    pub pressed: Option<Color>,
    pub opacity: f32,
    pub border: Edges,
    pub border_color: Color,
    pub corners: Corners,
    pub shadows: Vec<BoxShadow>,
    pub text: Option<Arc<str>>,
    pub editor: Option<EditBuffer>,
    pub placeholder: String,
    pub font: Option<Font>,
    pub text_options: TextOptions,
    pub spans: Vec<TextSpan>,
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
            transform: Affine::IDENTITY,
            color: None,
            background: Color::TRANSPARENT,
            gradient: None,
            hover: None,
            pressed: None,
            opacity: 1.,
            border: Edges::ZERO,
            border_color: Color::TRANSPARENT,
            corners: Corners::ZERO,
            shadows: Vec::new(),
            text: None,
            editor: None,
            placeholder: String::new(),
            font: None,
            text_options: TextOptions::default(),
            spans: Vec::new(),
            image: None,
            image_options: ImageOptions::default(),
        }
    }
}

impl Presentation {
    fn update(mut self, tree: &mut Tree, id: NodeId) {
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
            let mut e = editor.edit();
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
            (Some(a), Some(b)) => !a.same(b),
            (None, None) => false,
            _ => true,
        };
        let layout = replaced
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
            || n.clip != self.clip
            || n.user_scroll != self.user_scroll
            || n.transform != self.transform
            || n.color != self.color
            || n.bg != self.background
            || n.gradient != self.gradient
            || n.hot != self.hover
            || n.active != self.pressed
            || n.opacity != self.opacity
            || n.border != self.border
            || n.border_color != self.border_color
            || n.corners != self.corners
            || n.shadows != self.shadows
            || n.image_options != self.image_options
            || match (&n.image, &self.image) {
                (Some(a), Some(b)) => !Arc::ptr_eq(&a.pixels, &b.pixels),
                _ => false,
            };
        n.key = self.test_id;
        n.actions.clear();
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
        n.clip = self.clip;
        n.user_scroll = self.user_scroll;
        n.transform = self.transform;
        n.color = self.color;
        n.bg = self.background;
        n.gradient = self.gradient;
        n.hot = self.hover;
        n.active = self.pressed;
        n.opacity = self.opacity;
        n.border = self.border;
        n.border_color = self.border_color;
        n.corners = self.corners;
        n.shadows = self.shadows;
        n.image = self.image;
        n.image_options = self.image_options;
        tree.change(id, layout)
    }
}

struct Slot<K> {
    id: NodeId,
    scope: ScopeId,
    children: VecDeque<(K, Slot<K>)>,
    mount: Option<Box<dyn Any>>,
}

pub struct Branch<'a, K> {
    rt: &'a mut Runtime,
    tree: &'a TreeRef,
    parent: NodeId,
    old: VecDeque<(K, Slot<K>)>,
    moved: HashMap<K, VecDeque<Slot<K>>>,
    next: &'a mut VecDeque<(K, Slot<K>)>,
}

impl Ui<'_> {
    pub fn compose<K: Eq + Hash + 'static, T: 'static>(
        &mut self,
        input: impl Input<T>,
        mut build: impl FnMut(&mut Branch<K>, T) + 'static,
    ) {
        let v = self.add().modify(|n| n.fragment = true);
        let mut roots = VecDeque::new();
        v.rt.structure_input(v.scope, input, move |rt, data| {
            Branch::patch(rt, &v.tree, v.id, &mut roots, |branch| build(branch, data));
        });
    }
}

impl<K: Eq + Hash> Branch<'_, K> {
    fn patch(
        rt: &mut Runtime,
        tree: &TreeRef,
        parent: NodeId,
        nodes: &mut VecDeque<(K, Slot<K>)>,
        f: impl FnOnce(&mut Branch<K>),
    ) {
        let mut branch = Branch {
            rt,
            tree,
            parent,
            old: std::mem::take(nodes),
            moved: HashMap::new(),
            next: nodes,
        };
        f(&mut branch);
        let order = branch.next.iter().map(|(_, entry)| entry.id).collect();
        list::reorder(tree, parent, order);
        for slot in branch
            .old
            .into_iter()
            .map(|(_, v)| v)
            .chain(branch.moved.into_values().flatten())
        {
            list::unmount(rt, tree, slot.id, true);
        }
    }

    fn take(&mut self, key: &K) -> Option<Slot<K>> {
        if let Some(slot) = self.moved.get_mut(key).and_then(VecDeque::pop_front) {
            return Some(slot);
        }
        while let Some((k, slot)) = self.old.pop_front() {
            if k == *key {
                return Some(slot);
            }
            self.moved.entry(k).or_default().push_back(slot);
        }
        None
    }

    fn retain(&mut self, key: &K, kind: Option<TypeId>) -> (Slot<K>, bool) {
        if let Some(slot) = self.take(key) {
            if slot.mount.as_deref().map(Any::type_id) == kind {
                return (slot, false);
            }
            list::unmount(self.rt, self.tree, slot.id, false);
        }
        let id = list::mount(self.rt, self.tree, self.parent, kind.is_some(), |_| {});
        let scope = self.tree.borrow().nodes[id].scope;
        (
            Slot {
                id,
                scope,
                children: VecDeque::new(),
                mount: None,
            },
            true,
        )
    }

    pub fn node(
        &mut self,
        key: K,
        properties: Presentation,
        configure: impl FnOnce(View<'_>, bool),
        contents: impl FnOnce(&mut Branch<K>),
    ) {
        let (mut slot, fresh) = self.retain(&key, None);
        let (id, scope) = (slot.id, slot.scope);
        properties.update(&mut self.tree.borrow_mut(), id);
        configure(
            View {
                tree: self.tree.clone(),
                rt: self.rt,
                scope,
                id,
            },
            fresh,
        );
        Self::patch(self.rt, self.tree, id, &mut slot.children, contents);
        self.next.push_back((key, slot));
    }

    pub fn once(&mut self, key: K, build: impl FnOnce(&mut Ui)) {
        let (mut slot, fresh) = self.retain(&key, Some(TypeId::of::<()>()));
        if fresh {
            slot.mount = Some(Box::new(()));
            build(&mut Ui {
                rt: self.rt,
                tree: self.tree.clone(),
                scope: slot.scope,
                parent: slot.id,
            });
        }
        self.next.push_back((key, slot));
    }

    pub fn bind<T: 'static>(&mut self, key: K, value: T, build: impl FnOnce(&mut Ui, Read<T>)) {
        self.bind_by(key, value, |_, _| false, build)
    }

    pub fn bind_by<T: 'static>(
        &mut self,
        key: K,
        value: T,
        same: impl FnOnce(&T, &T) -> bool,
        build: impl FnOnce(&mut Ui, Read<T>),
    ) {
        let (mut slot, fresh) = self.retain(&key, Some(TypeId::of::<State<T>>()));
        if fresh {
            let state = self.rt.state(slot.scope, value);
            slot.mount = Some(Box::new(state));
            build(
                &mut Ui {
                    rt: self.rt,
                    tree: self.tree.clone(),
                    scope: slot.scope,
                    parent: slot.id,
                },
                state.read(),
            );
        } else {
            let state = *slot
                .mount
                .as_ref()
                .unwrap()
                .downcast_ref::<State<T>>()
                .unwrap();
            if !self
                .rt
                .peek(|rx| state.with(rx, |previous| same(previous, &value)))
            {
                self.rt
                    .run(slot.scope, |cx| state.update(cx, |item| *item = value));
            }
        }
        self.next.push_back((key, slot));
    }
}

impl View<'_> {
    pub fn on_dispose(&mut self, f: impl FnOnce() + 'static) {
        self.rt.on_dispose(self.scope, f);
    }

    pub fn watch<T: 'static>(
        &mut self,
        read: impl Fn(&Rx) -> T + 'static,
        f: impl FnMut(&mut Cx, T) + 'static,
    ) {
        self.rt.effect(self.scope, read, f)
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
    pub fn inbox<T: Send + 'static>(&mut self, f: impl FnMut(&mut Cx, T) + 'static) -> Addr<T> {
        self.rt.inbox(self.scope, f)
    }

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
        self.watch(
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
        self.watch(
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
