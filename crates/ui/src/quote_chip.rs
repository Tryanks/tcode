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
    h_flex()
        .id(id.into())
        .flex_none()
        .items_center()
        .gap_1()
        .px_1()
        .max_w(px(crate::mention_chip::MAX_WIDTH))
        .overflow_hidden()
        .rounded(crate::material::radius_chip(cx))
        .cursor_pointer()
        .text_color(theme.link)
        .when(selected, |chip| chip.bg(theme.primary.opacity(0.2)))
        .when(!selected, |chip| chip.hover(move |chip| chip.bg(accent)))
        .child(
            Icon::new(IconName::TextQuote)
                .text_color(theme.muted_foreground)
                .small(),
        )
        .child(fade_text(label.clone()))
        .when(label != quoted.as_ref(), move |chip| {
            chip.with_tooltip(move |_, _| passage(quoted.clone()))
        })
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
