use crate::dsl::{DbgExt as _, StyledUiExt as _};
use crate::material::{Clickable, accessible_clickable};
use crate::theme::ActiveTheme as _;
use crate::typography::TextRole as _;
use gpui::{
    App, Div, ParentElement as _, Pixels, Role, SharedString, Styled, div,
    prelude::FluentBuilder as _, px,
};
use gpui_base::{StyledExt as _, h_flex, v_flex};

const BLEED: f32 = 8.;

fn row<E: Styled>(row: E, compact: bool, cx: &App) -> E {
    crate::material::flat_row(row, compact, cx).items_center()
}

pub(crate) fn flat_row(compact: bool, cx: &App) -> Div {
    row(h_flex(), compact, cx)
}

pub(crate) fn flat_entry(
    id: SharedString,
    label: SharedString,
    compact: bool,
    cx: &App,
) -> Clickable<Div> {
    row(
        accessible_clickable(h_flex(), id.clone(), Role::Button, label, cx),
        compact,
        cx,
    )
    .dbg(id)
    .relative()
}

pub(crate) fn flat_hover(cx: &App) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(px(-BLEED))
        .right(px(-BLEED))
        .child(crate::material::row_hover(
            crate::material::radius_chip(cx),
            cx,
        ))
}

pub(crate) fn flat_caption(label: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .min_w_0()
        .text_caption(cx)
        .font_normal()
        .child(crate::widgets::fade_text(label.into()))
}

pub(crate) fn flat_heading(cx: &App) -> Div {
    h_flex()
        .w_full()
        .min_h(px(24.))
        .pb(cx.theme().tokens.spacing.xs)
        .gap(px(6.))
        .items_center()
}

pub(crate) fn flat_body(
    title: impl Into<SharedString>,
    muted: bool,
    tags: Vec<Div>,
    lines: Vec<gpui::AnyElement>,
    compact: bool,
    cx: &App,
) -> Div {
    let title = div()
        .min_w_0()
        .text_body(compact, cx)
        .font_medium()
        .when(muted, |title| title.text_color(cx.theme().muted_foreground))
        .child(crate::widgets::fade_text(title.into()));
    v_flex()
        .grow_min()
        .child(
            h_flex()
                .min_w_0()
                .gap(px(6.))
                .items_center()
                .child(title)
                .children(tags),
        )
        .children(lines)
}

pub(crate) fn square_size(compact: bool) -> Pixels {
    px(if compact { 28. } else { 24. })
}
