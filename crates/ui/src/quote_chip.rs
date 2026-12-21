use crate::ui_prelude::*;
use gpui::{Div, Stateful};

use crate::icon::{Icon, IconName};
use crate::widgets::tooltip::Tooltip;

const TOOLTIP_WIDTH: f32 = 360.;
const TOOLTIP_LINES: usize = 10;

pub(crate) fn chip(
    id: impl Into<ElementId>,
    text: &str,
    selected: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let accent = theme.accent;
    let label = tcode_core::quote::excerpt(text);
    let quoted = SharedString::from(text.trim().to_owned());
    frame(cx)
        .id(id.into())
        .max_w(px(crate::mention_chip::MAX_WIDTH))
        .cursor_pointer()
        .when(selected, |chip| chip.bg(theme.primary.opacity(0.2)))
        .when(!selected, |chip| chip.hover(move |chip| chip.bg(accent)))
        .child(fade_text(label.clone()))
        .when(label != quoted.as_ref(), move |chip| {
            chip.with_tooltip(move |_, _| passage(quoted.clone()))
        })
}

pub(crate) fn offered(text: Option<&str>, cx: &App) -> Div {
    frame(cx).children(text.map(|text| fade_text(tcode_core::quote::excerpt(text))))
}

fn frame(cx: &App) -> Div {
    let theme = cx.theme();
    h_flex()
        .flex_none()
        .items_center()
        .gap_1()
        .px_1()
        .overflow_hidden()
        .rounded(crate::material::radius_chip(cx))
        .text_color(theme.link)
        .child(
            Icon::new(IconName::TextQuote)
                .text_color(theme.muted_foreground)
                .small(),
        )
}

pub(crate) fn passage(quoted: SharedString) -> Tooltip {
    Tooltip::element(move |_, _| {
        div()
            .max_w(px(TOOLTIP_WIDTH))
            .whitespace_normal()
            .line_clamp(TOOLTIP_LINES)
            .child(quoted.clone())
    })
}
