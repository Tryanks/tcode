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

/// Host input and notifications delivered to [crate::View] handlers.
/// Pass logical window coordinates to [crate::App::event]. During routing,
/// positions are local to each receiver except where a variant states otherwise.
/// [crate::Cx::event_info] retains the window position and original target.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A presented popup closed due to its dismissal policy. Update the
    /// source model to remove it from the next presentation.
    Dismiss,
    /// A mouse, pen or synthesized touch button press.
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
    /// A button release, routed to the captured view when applicable.
    PointerUp {
        position: Point,
        button: Button,
        modifiers: Modifiers,
    },
    /// A pointer moved. The point is local to the receiving view.
    PointerMove(Point),
    /// The pointer left the window. Use [Self::Hover] for a view boundary.
    PointerLeave,
    /// Cancel a pending press or drag without activating the target.
    PointerCancel,
    /// The host reported a new set of held modifier keys.
    ModifiersChanged(Modifiers),
    /// One phase of a contact. The same ID identifies all phases of that contact.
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
    /// A contact stayed within the movement threshold for the long press interval.
    LongPress { position: Point },
    /// A viewport's offset changed. The source distinguishes user input from a programmatic
    /// move.
    Scrolled { offset: Point, source: ScrollSource },
    /// Keyboard focus entered or left this subtree.
    FocusWithin(bool),
    /// Request scrolling by a logical delta at a point. [Self::Scrolled] reports the resulting
    /// position.
    Scroll { position: Point, delta: Point },
    /// A logical key was pressed or released. Use [crate::Cx::key_input] for physical key
    /// details.
    Key {
        key: String,
        down: bool,
        modifiers: Modifiers,
        repeat: bool,
    },
    /// Insert committed text from the keyboard or input method.
    Text(String),
    /// Apply an exact text edit or selection change to the receiving client.
    Edit(crate::TextEdit),
    /// Perform an editing operation such as moving one word or deleting a selection.
    TextCommand(crate::TextCommand),
    /// Update uncommitted IME text. Selection offsets are UTF-8 bytes within the composition.
    Preedit {
        text: String,
        selection: Option<Range<usize>>,
    },
    /// Insert text supplied by the clipboard.
    Paste(String),
    /// Offer the selection to the clipboard without removing it.
    Copy,
    /// Copy the selection and remove it if the write succeeds.
    Cut,
    /// A payload entered, moved across or left a target, or was dropped on it.
    Drag {
        phase: crate::DragPhase,
        position: Point,
        data: crate::DragData,
    },
    /// Notify the drag source whether a target accepted the drop.
    DragFinished { accepted: bool },
    /// Host file paths offered when a file drop has no accepting drag handler.
    Files(Vec<std::path::PathBuf>),
    /// The host window gained or lost input focus.
    WindowFocus(bool),
    /// This view gained or lost keyboard focus.
    Focus(bool),
    /// The pointer entered or left this view's hover path.
    Hover(bool),
    /// Invoke the view's primary action, independent of the input device.
    Activate,
    /// An assistive technology requested an action on this view.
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
