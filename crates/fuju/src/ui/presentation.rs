//! A value-based adapter for application-owned render trees.
use super::*;
use std::ops::Range;

/// The current properties of one [Branch::node]. Use ordinary builders
/// for views whose properties can subscribe directly to their inputs.
///
/// The layout defaults to a column with `flex_shrink = 0`. A panel that
/// should compress in a narrow parent can set `layout.flex_shrink = 1.`.
/// Border widths describe painting.
/// Reserve space for a border with the corresponding layout properties.
#[derive(Clone)]
pub struct Presentation {
    pub layout: Style,
    pub hidden: bool,
    pub opacity: f32,
    pub transform: Affine,
    pub clip: bool,
    pub middle_scroll: bool,
    pub popup: Option<PopupOptions>,
    pub test_id: String,
    pub enabled: bool,
    /// Accept activation. If neither this view nor any ancestor takes
    /// focus, pressing it leaves the current input session in place.
    pub clickable: bool,
    pub focusable: bool,
    pub focus_on_press: bool,
    pub tab_index: i32,
    pub tab_scope: bool,
    pub pointer_events: PointerEvents,
    pub cursor: Option<Cursor>,
    pub role: Role,
    pub name: String,
    pub selected: bool,
    pub access: Option<Arc<Accessibility>>,
    pub background: Color,
    pub gradient: Option<LinearGradient>,
    pub hover: Option<Color>,
    pub pressed: Option<Color>,
    pub corners: Corners,
    pub border: Edges,
    pub border_color: Color,
    pub dashed: bool,
    pub shadows: Vec<BoxShadow>,
    pub image: Option<Image>,
    pub image_options: ImageOptions,
    pub color: Option<Color>,
    pub font: Option<Font>,
    pub text: Option<Arc<str>>,
    pub text_options: TextOptions,
    pub spans: Vec<TextSpan>,
    /// Highlight backgrounds in UTF-8 byte ranges. Changing a mark does
    /// not invalidate paragraph shaping or line breaks.
    pub text_marks: Vec<(Range<usize>, Color)>,
    /// UTF-8 ranges where the pointer indicates an interactive link.
    pub links: Vec<Range<usize>>,
    /// Byte offsets of U+FFFC, in the order of the inline child boxes.
    pub inline_offsets: Vec<usize>,
    /// The application owns the buffer and undo history. Mount a given
    /// editor in one view at a time and emit again after external writes.
    pub editor: Option<Rc<RefCell<Editor>>>,
    pub placeholder: String,
}

pub(super) fn column_style() -> Style {
    Style {
        // Absolute children resolve against their immediate layout box,
        // including boxes arranged by a custom Element.
        position: taffy::Position::Relative,
        flex_direction: taffy::FlexDirection::Column,
        flex_shrink: 0.,
        ..Default::default()
    }
}

impl Default for Presentation {
    fn default() -> Self {
        Self {
            layout: column_style(),
            hidden: false,
            opacity: 1.,
            transform: Affine::IDENTITY,
            clip: false,
            middle_scroll: false,
            popup: None,
            test_id: String::new(),
            enabled: true,
            clickable: false,
            focusable: false,
            focus_on_press: true,
            tab_index: 0,
            tab_scope: false,
            pointer_events: PointerEvents::Auto,
            cursor: None,
            role: Role::Group,
            name: String::new(),
            selected: false,
            access: None,
            background: Color::TRANSPARENT,
            gradient: None,
            hover: None,
            pressed: None,
            corners: Corners::ZERO,
            border: Edges::ZERO,
            border_color: Color::TRANSPARENT,
            dashed: false,
            shadows: Vec::new(),
            image: None,
            image_options: ImageOptions::default(),
            color: None,
            font: None,
            text: None,
            text_options: TextOptions::default(),
            spans: Vec::new(),
            text_marks: Vec::new(),
            links: Vec::new(),
            inline_offsets: Vec::new(),
            editor: None,
            placeholder: String::new(),
        }
    }
}

pub(crate) struct Annotations {
    pub marks: Vec<(Range<usize>, Color)>,
    pub links: Vec<Range<usize>>,
}

impl Presentation {
    pub(super) fn apply(mut self, tree: &mut Tree, id: NodeId) {
        let n = &mut tree.nodes[id];
        let editing = self.editor.is_some();
        if let Some(editor) = &self.editor {
            let mut editor = editor.borrow_mut();
            editor.convention = tree.editing_convention;
            self.text = Some(match &n.text {
                Some(text) if text.as_ref() == editor.text() => text.clone(),
                _ => editor.text().into(),
            });
            self.focusable = true;
            self.cursor.get_or_insert(Cursor::Text);
            if self.role == Role::Group {
                self.role = Role::TextInput;
            }
        }
        if let Some(popup) = self.popup {
            self.layout.position = taffy::Position::Absolute;
            if popup.mode == PopupMode::Passive {
                self.pointer_events = PointerEvents::None;
            }
        }
        let scrollable = editing
            || self.layout.overflow.x == taffy::Overflow::Scroll
            || self.layout.overflow.y == taffy::Overflow::Scroll;
        let clip = self.clip || scrollable;
        let inline = !self.inline_offsets.is_empty();
        let reflow = n.layout.style != self.layout
            || n.hidden != self.hidden
            || n.overlay.map(|o| o.options) != self.popup
            || n.custom.is_some()
            || n.font != self.font
            || n.font_size.is_some()
            || n.text != self.text
            || n.spans != self.spans
            || n.text_options != self.text_options
            || n.editor.is_some()
            || editing
            || n.placeholder != self.placeholder
            || n.image_options != self.image_options
            || n.image.as_ref().map(|i| (i.width, i.height))
                != self.image.as_ref().map(|i| (i.width, i.height))
            || n.layout.placed.is_some() != inline
            || (inline
                && n.inline
                    .as_ref()
                    .is_none_or(|i| i.offsets != self.inline_offsets));
        let repaint = reflow
            || n.bg != self.background
            || n.gradient != self.gradient
            || n.hot != self.hover
            || n.active != self.pressed
            || n.corners != self.corners
            || n.dashed != self.dashed
            || n.border != self.border
            || n.border_color != self.border_color
            || n.shadows != self.shadows
            || n.image != self.image
            || n.annotations
                .as_ref()
                .map_or(&[][..], |a| a.marks.as_slice())
                != self.text_marks;
        let reset_keys = !n.shortcuts.is_empty() || !n.captured_keys.is_empty();
        if n.spans != self.spans
            || n.layout.placed.is_some() != inline
            || n.text.is_some() && self.text.is_none()
        {
            n.text_revision = None;
        }
        if !scrollable
            || editing != n.editor.is_some()
            || matches!((&self.editor, &n.editor), (Some(a), Some(b)) if !Rc::ptr_eq(a, b))
        {
            n.scroll = self
                .editor
                .as_ref()
                .map_or(Point::ZERO, |e| e.borrow().offset);
            n.scroll_max = Point::ZERO;
        }
        n.properties = Properties::default();
        n.actions.clear();
        n.shortcuts.clear();
        n.captured_keys.clear();
        n.events.clear();
        n.edits.clear();
        n.capture.clear();
        n.drag_source = None;
        n.watches_outside = false;
        n.watches_paste = false;
        n.adjust = None;
        if let Some(watch) = &mut n.observations {
            watch.reset();
        }
        n.custom = None;
        n.layout.style = self.layout;
        n.hidden = self.hidden;
        n.opacity = self.opacity.clamp(0., 1.);
        n.transform = self.transform;
        n.clip = clip;
        n.middle_scroll = self.middle_scroll;
        n.user_scroll = true;
        n.scrollable = scrollable;
        n.overlay = self.popup.map(|options| Overlay {
            open: None,
            options,
        });
        n.key = self.test_id;
        n.enabled = self.enabled;
        n.clickable = self.clickable;
        n.focusable = self.focusable;
        n.focus_on_press = self.focus_on_press;
        n.tab_index = self.tab_index;
        n.tab_scope = self.tab_scope;
        n.pointer_events = self.pointer_events;
        n.cursor = self.cursor;
        n.role = self.role;
        n.name = self.name;
        n.selected = self.selected;
        n.access = self.access;
        n.bg = self.background;
        n.gradient = self.gradient;
        n.hot = self.hover;
        n.active = self.pressed;
        n.corners = self.corners;
        n.border = self.border;
        n.border_color = self.border_color;
        n.dashed = self.dashed;
        n.shadows = self.shadows;
        n.image = self.image;
        n.image_options = self.image_options;
        n.font_size = None;
        n.color = self.color;
        n.font = self.font;
        n.text = self.text;
        n.text_options = self.text_options;
        n.styled_text = inline || !self.spans.is_empty();
        n.spans = self.spans;
        n.annotations = (!self.text_marks.is_empty() || !self.links.is_empty()).then(|| {
            Box::new(Annotations {
                marks: self.text_marks,
                links: self.links,
            })
        });
        if inline {
            n.inline.get_or_insert_default().offsets = self.inline_offsets;
            n.layout.placed.get_or_insert_default();
        } else {
            n.inline = None;
            n.layout.placed = None;
        }
        n.retire_layout_refs();
        n.attach_editor(self.editor);
        n.placeholder = self.placeholder;
        tree.changed = true;
        if reset_keys {
            tree.shortcuts_changed();
        }
        if repaint {
            tree.change(id, reflow);
        }
    }
}
