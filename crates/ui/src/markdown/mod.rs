mod fitted_image;
mod image_link;
mod inline;
mod inline_flow;
mod link_target;
mod math;
mod math_layout;
mod math_parse;
mod mermaid;
pub(crate) mod nodes;
pub(crate) mod parse;
mod render;
pub(crate) mod selection;
mod state;
mod stream_fade;
mod utils;
mod view;

use gpui::{App, KeyBinding};
use gpui_base::input::SelectAll;

pub use link_target::{
    EditPendingAnnotation, OpenAnnotationAnchor, OpenMachineThreadAnchor, OpenThreadAnchor,
};
pub use selection::{
    AnnotationHighlight, AnnotationMark, SelectionArea, SelectionDocument, SelectionGesture,
};
pub use state::{ImageResolver, MarkdownState};
pub use view::{MarkdownView, MenuExtension};

pub(super) const CONTEXT: &str = "MarkdownView";

pub fn init(cx: &mut App) {
    cx.text_system()
        .add_fonts(vec![std::borrow::Cow::Borrowed(
            latex_rust::STIX_TWO_MATH_OTF,
        )])
        .expect("embedded math font must load");
    cx.bind_keys(vec![
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-a", SelectAll, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-a", SelectAll, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        KeyBinding::new("cmd-a", SelectAll, Some(crate::html::CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-a", SelectAll, Some(crate::html::CONTEXT)),
    ]);
}
