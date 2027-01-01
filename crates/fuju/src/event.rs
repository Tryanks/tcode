use crate::{Color, Font, NodeId, Point, Rect};
use std::ops::Range;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Primary,
    Secondary,
    Middle,
    Other(u16),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A presented popup closed due to its dismissal policy. Update the
    /// source model to remove it from the next presentation.
    Dismiss,
    PointerDown {
        position: Point,
        button: Button,
        modifiers: Modifiers,
    },
    /// Direct notification for a surface watching presses outside its subtree.
    PointerDownOutside {
        position: Point,
        button: Button,
        modifiers: Modifiers,
    },
    PointerUp {
        position: Point,
        button: Button,
        modifiers: Modifiers,
    },
    PointerMove(Point),
    PointerLeave,
    PointerCancel,
    ModifiersChanged(Modifiers),
    Touch {
        id: u64,
        phase: Touch,
        position: Point,
    },
    /// Offered once a single contact crosses the drag threshold. Consume
    /// Start to own this pan. Both points use window coordinates so moving
    /// the receiving view cannot change the measured displacement.
    Pan {
        phase: Touch,
        origin: Point,
        travel: Point,
    },
    /// Scale is relative to gesture start, rotation is clockwise in radians.
    Pinch {
        phase: Touch,
        center: Point,
        scale: f32,
        rotation: f32,
    },
    LongPress {
        position: Point,
    },
    Scrolled {
        offset: Point,
        source: ScrollSource,
    },
    FocusWithin(bool),
    Scroll {
        position: Point,
        delta: Point,
    },
    Key {
        key: String,
        down: bool,
        modifiers: Modifiers,
        repeat: bool,
    },
    Text(String),
    Edit(crate::TextEdit),
    TextCommand(crate::TextCommand),
    Preedit {
        text: String,
        selection: Option<Range<usize>>,
    },
    Paste(String),
    Copy,
    Cut,
    Drag {
        phase: crate::DragPhase,
        position: Point,
        data: crate::DragData,
    },
    DragFinished {
        accepted: bool,
    },
    Files(Vec<std::path::PathBuf>),
    WindowFocus(bool),
    Focus(bool),
    Hover(bool),
    Activate,
    Access(crate::AccessAction),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub options: crate::FieldOptions,
    /// Report paste intentions to the application before inserting text.
    pub reports_paste: bool,
    pub line_height: f32,
    pub align: crate::TextAlign,
    pub rtl: bool,
    pub reversed: bool,
    pub text: String,
    pub selection: Range<usize>,
    pub bounds: Rect,
    pub multiline: bool,
    pub disabled: bool,
    pub clip: Rect,
    pub clips: std::sync::Arc<[crate::ClipShape]>,
    pub transform: crate::Affine,
    pub local_bounds: Rect,
    pub opacity: f32,
    pub placeholder: String,
    pub font: Font,
    pub color: Color,
}

/// Phases of a contact on a touch surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touch {
    Start,
    Move,
    End,
    Cancel,
}

/// A pointer device. The same buttons and activation behavior work with
/// mouse, pen and touch, while applications can still distinguish them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PointerKind {
    #[default]
    Mouse,
    Touch,
    Pen,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScrollSource {
    #[default]
    Layout,
    Program,
    Focus,
    Wheel,
    Trackpad,
    MiddleButton,
    Touch,
    Keyboard,
    Accessibility,
}
impl ScrollSource {
    pub fn is_user(self) -> bool {
        matches!(
            self,
            Self::Wheel
                | Self::Trackpad
                | Self::MiddleButton
                | Self::Touch
                | Self::Keyboard
                | Self::Accessibility
        )
    }
}

/// Pointer shape. An absent cursor inherits the nearest ancestor's choice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Cursor {
    #[default]
    Default,
    Pointer,
    Text,
    VerticalText,
    Crosshair,
    Grab,
    Grabbing,
    NotAllowed,
    Copy,
    Alias,
    ContextMenu,
    Help,
    Wait,
    Progress,
    Move,
    ResizeHorizontal,
    ResizeVertical,
    ResizeNwSe,
    ResizeNeSw,
    ResizeColumn,
    ResizeRow,
    ZoomIn,
    ZoomOut,
    Hidden,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PointerEvents {
    #[default]
    Auto,
    /// Only descendants may become a hit target.
    Children,
    /// Ignore this subtree when finding a hit.
    None,
}

/// Additional context for an event as it travels through the tree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EventInfo {
    pub target: NodeId,
    pub current: NodeId,
    /// Border box of the current handler in window coordinates, like `position`.
    pub bounds: Rect,
    /// Nearest caret in the current text node, including editor scroll.
    pub text_hit: Option<crate::TextHit>,
    pub capture: bool,
    pub position: Point,
    pub pointer: PointerKind,
    pub modifiers: Modifiers,
    pub clicks: u8,
    pub scroll_source: ScrollSource,
    pub pressed: bool,
    pub hovered: Option<NodeId>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GestureSettings {
    pub double_click: std::time::Duration,
    pub click_distance: f32,
    pub long_press: std::time::Duration,
    pub touch_slop: f32,
}
impl Default for GestureSettings {
    fn default() -> Self {
        Self {
            double_click: std::time::Duration::from_millis(500),
            click_distance: 4.,
            long_press: std::time::Duration::from_millis(500),
            touch_slop: 8.,
        }
    }
}
