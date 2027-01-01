use crate::scene::Block;
use crate::ui_prelude::*;

use crate::icon::{Icon, IconName};
use crate::widgets::tooltip::Tooltip;

const TOOLTIP_WIDTH: f32 = 360.;
const TOOLTIP_LINES: usize = 10;

pub(crate) fn chip(id: impl Into<ViewKey>, text: &str, selected: bool, cx: &ClientUi) -> Block {
    let theme = cx.theme();
    let accent = theme.accent;
    let label = tcode_core::quote::excerpt(text);
    let quoted = SmolStr::from(text.trim().to_owned());
    frame(cx)
        .id(id.into())
        .max_width(crate::mention_chip::MAX_WIDTH)
        .pointer()
        .when(selected, |chip| chip.background(theme.primary.opacity(0.2)))
        .when(!selected, |chip| {
            chip.hover(move |chip| chip.background(accent))
        })
        .child(fade_text(label.clone()))
        .when(label != quoted.as_ref(), move |chip| {
            chip.with_tooltip(move |_, _| passage(quoted.clone()))
        })
}

pub(crate) fn offered(text: Option<&str>, cx: &ClientUi) -> Block {
    frame(cx).children(text.map(|text| fade_text(tcode_core::quote::excerpt(text))))
}

fn frame(cx: &ClientUi) -> Block {
    let theme = cx.theme();
    hstack()
        .fixed()
        .items_center()
        .gap(4.0)
        .pad_x(4.0)
        .clip()
        .round(crate::material::radius_chip(cx))
        .ink(theme.link)
        .child(
            Icon::new(IconName::TextQuote)
                .ink(theme.muted_foreground)
                .small(),
        )
}

pub(crate) fn passage(quoted: SmolStr) -> Tooltip {
    Tooltip::element(move |_, _| {
        block()
            .max_width(TOOLTIP_WIDTH)
            .whitespace_normal()
            .line_clamp(TOOLTIP_LINES)
            .child(quoted.clone())
    })
}
