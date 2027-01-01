//! Build a retained user interface with Rust functions.
//!
//! A builder receives a mutable [Ui] and runs once per mount. Add a container
//! with [Ui::row] or [Ui::column] and modify its [View] as you go. Application
//! components use the same builders. Use [Element] for custom drawing or layout.
//!
//! - **Values.** Allocate local [State] and share a [Read] with descendants.
//!   Read through [Rx] inside [bind] to subscribe a property to several values.
//!   Event handlers write through [Cx]. Use [Ui::memo] to share a derived value.
//! - **Structure.** Use [Ui::show] for a conditional subtree, [Ui::each] for
//!   keyed children and [Ui::list] for a virtual viewport. [Keyed] stores ordered
//!   data with separate subscriptions to individual entries.
//! - **Events.** Dispatch [Event] through the tree. Send deferred operations
//!   to a [Target] or [WindowHandle]. Worker threads can post to a local
//!   [Ui::inbox] through its [Addr].
//! - **Hosts.** Use [App] directly in tests and custom hosts. The `native`
//!   feature adds platform windows. The `remote-web` feature serves the same
//!   view through a browser session.
//!
//! The [repository guides](https://github.com/Tryanks/Fuju.rs#build-on-the-core)
//! include runnable examples and platform setup.
#![deny(unsafe_op_in_unsafe_fn)]
#[cfg(all(
    any(feature = "native", feature = "remote-web"),
    any(target_os = "linux", target_os = "android")
))]
extern crate fuju_portable_text as cosmic_text;

pub mod reactive;
pub use reactive::*;
mod animation;
pub use animation::*;
mod paint;
pub use paint::*;
mod event;
pub use event::*;
mod keyboard;
pub use keyboard::*;
mod text;
pub use text::*;
mod ui;
pub use ui::*;
mod app;
pub use app::*;
mod edit;
pub use edit::{
    EditBuffer, EditingConvention, Editor, FieldOptions, InputPurpose, Movement, ReturnKey,
    TextBoundaries, TextCommand, TextEdit, TextInputState, TextSelection, byte_to_utf16,
    utf16_to_byte,
};
pub use taffy;
#[cfg(all(feature = "native", target_vendor = "apple"))]
pub mod apple;
#[cfg(all(feature = "native", any(target_os = "linux", target_os = "android")))]
pub mod gpu;
#[cfg(feature = "native")]
mod instances;
#[cfg(feature = "native")]
pub mod native;
#[cfg(feature = "remote-web")]
pub mod remote;
#[cfg(feature = "webview")]
pub mod webview;
#[cfg(all(feature = "native", target_os = "windows"))]
pub mod win;
pub mod prelude {
    #[cfg(any(feature = "native", feature = "remote-web"))]
    pub use crate::Typeface;
    pub use crate::{
        AccessAction, Accessibility, ActionBinding, Affine, Affinity, App, Arrangement, BoxShadow,
        Branch, Brush, Button, Canvas, ChildGeometry, ClipShape, ClipboardFormat, Clock,
        CloseDecision, Color, ColorScheme, Corners, Cursor, Cx, Dependency, DragData, DragPhase,
        Easing, Edges, EditBuffer, EditingConvention, Editor, Element, Event, FieldOptions,
        FillRule, Font, FontFeature, Geometry, GradientStop, Image, ImageFit, ImageOptions,
        InlineAlign, InlineObject, Input, InputDevice, InputPurpose, InputStatus, Interaction,
        Interpolate, Invalidate, KeyInput, KeyMatch, Keyed, LayoutChildren, LayoutRef, Limits,
        LineCap, LineJoin, LinearGradient, ListAlign, ListInfo, ListMetrics, ListPosition,
        LiveRegion, Modifiers, Movement, NodeId, Orientation, Paint, PaintTarget, PanOrigin,
        Parent, Path, Placement, Point, PointerEvents, PointerKind, PopupAlign, PopupMode,
        PopupOptions, Preferences, Presentation, Read, Rect, Reply, ReturnKey, Role, Rx,
        ScrollSource, SemanticNode, Shortcut, Shortcuts, Side, Size, State, Stroke, Target,
        TextAlign, TextBoundaries, TextCommand, TextDirection, TextEdit, TextGeometry, TextHit,
        TextInput, TextInputState, TextLayout, TextOptions, TextSelection, TextSpan, TextStyle,
        TextSystem, Timer, Toggle, Touch, Ui, ValueRange, Vector, Verb, View, WindowHandle,
        WindowInfo, WindowRequest, bind,
    };
}
