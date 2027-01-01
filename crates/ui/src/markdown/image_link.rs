use crate::ui_prelude::*;
use std::path::Path;

use crate::scene::Block;

use crate::material::{Bar, bar_height};

use super::{
    MarkdownState,
    nodes::{InlineNode, LinkMark},
};

pub(super) fn for_node(node: &InlineNode) -> Option<&LinkMark> {
    node.marks.iter().find_map(|(range, mark)| {
        let link = mark.link.as_ref()?;
        if *range != (0..node.text.len()) {
            return None;
        }
        let parsed = url::Url::parse(&link.url).ok();
        let path = match &parsed {
            Some(url) if matches!(url.scheme(), "http" | "https" | "file") => url.path(),
            Some(_) => return None,
            None => link.url.as_ref(),
        };
        let extension = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
        matches!(
            extension.as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff"
        )
        .then_some(link)
    })
}

pub(super) fn badge(
    ix: usize,
    view: Model<MarkdownState>,
    url: SmolStr,
    label: SmolStr,
    window: &Surface,
    cx: &ClientUi,
) -> Block {
    let compact = crate::window_seam::window_is_compact(window, cx);
    let badge = Button::new(("markdown-image-link", ix))
        .small()
        .touch(compact)
        .max_width(crate::scene::fraction(1.))
        .text_body(false, cx)
        .icon(Icon::default().path("icons/image.svg").ink(cx.theme().link))
        .aria_label(label.clone())
        .tooltip(url.clone())
        .child(fade_box(label.clone()))
        .on_activate(move |_, window, cx| {
            cx.stop_propagation();
            let source = view.read(cx).opened_image_source(&url.to_string().into());
            crate::image_viewer::open(source, label.to_string(), window, cx);
        });
    block()
        .horizontal()
        .items_center()
        .min_height(bar_height(Bar::Section, compact))
        .max_width(360.)
        .child(badge)
}
