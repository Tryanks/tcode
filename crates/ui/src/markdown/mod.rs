mod directive;
mod directive_view;
mod fitted_image;
mod image_link;
mod inline;
mod inline_flow;
mod link_target;
mod math;
mod math_layout;
mod math_parse;
mod menu_target;
mod mermaid;
pub(crate) mod nodes;
pub(crate) mod parse;
mod render;
pub(crate) mod selection;
mod state;
mod stream_fade;
mod utils;
mod view;

use crate::scene::Shortcut;
use crate::session::ClientUi;
use crate::widgets::input::SelectAll;

pub use link_target::{OpenMachineThreadAnchor, OpenThreadAnchor};
pub use selection::{SelectionArea, SelectionChanged, SelectionDocument, SelectionGesture};
pub use state::{ImageResolver, MarkdownState, QuoteOpened};
pub use view::{MarkdownView, MenuExtension};

pub(super) const CONTEXT: &str = "MarkdownView";

pub fn init(cx: &mut ClientUi) {
    cx.bind_keys(vec![
        #[cfg(target_os = "macos")]
        Shortcut::new("cmd-a", SelectAll, Some(CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        Shortcut::new("ctrl-a", SelectAll, Some(CONTEXT)),
        #[cfg(target_os = "macos")]
        Shortcut::new("cmd-a", SelectAll, Some(crate::html::CONTEXT)),
        #[cfg(not(target_os = "macos"))]
        Shortcut::new("ctrl-a", SelectAll, Some(crate::html::CONTEXT)),
    ]);
}
