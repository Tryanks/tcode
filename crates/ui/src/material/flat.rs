use crate::dsl::{DbgExt as _, StyledUiExt as _};
use crate::icon::{Icon, IconName};
use crate::material::{Clickable, accessible_clickable};
use crate::sizing::Sizable as _;
use crate::theme::ActiveTheme as _;
use crate::typography::TextRole as _;
use crate::widgets::button::{Button, ButtonVariants as _};
use gpui::{
    App, Div, ParentElement as _, Role, SharedString, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_base::{StyledExt as _, h_flex, v_flex};
use unicode_segmentation::UnicodeSegmentation as _;

const BLEED: f32 = 8.;

fn row<E: Styled>(row: E, compact: bool, cx: &App) -> E {
    let spacing = &cx.theme().tokens.spacing;
    row.w_full()
        .min_h(px(if compact {
            crate::material::TOUCH_TARGET
        } else {
            40.
        }))
        .py(spacing.sm)
        .gap(px(10.))
        .items_center()
        .border_t_1()
        .border_color(cx.theme().border)
}

/// One row of a flat section: drawn on the surface under a hairline.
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

/// The caption line above a flat section's rows.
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

pub(crate) fn state_tag(label: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex_none()
        .px(px(4.))
        .border_box(px(4.), cx.theme().border)
        .text_caption(cx)
        .font_normal()
        .text_size(px(11.))
        .line_height(px(15.))
        .child(label.into())
}

pub(crate) enum SquareFace<'a> {
    ThisMachine,
    Icon(&'a str),
    Named(&'a str),
}

pub(crate) fn machine_square(face: SquareFace, muted: bool, compact: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let square = div()
        .flex_none()
        .size(px(if compact { 28. } else { 24. }))
        .center()
        .rounded(crate::material::radius_chip(cx))
        .bg(theme.muted)
        .text_caption(cx)
        .font_semibold()
        .text_color(if muted {
            theme.muted_foreground
        } else {
            theme.foreground
        });
    match face {
        SquareFace::ThisMachine => square.child(Icon::new(IconName::Laptop).size(px(14.))),
        SquareFace::Icon(icon) => square.child(icon.to_owned()),
        SquareFace::Named(name) => square.child(
            name.trim()
                .graphemes(true)
                .next()
                .unwrap_or_default()
                .to_uppercase(),
        ),
    }
}

/// A flat row's bordered action.
pub(crate) fn row_action(button: Button, compact: bool, cx: &App) -> Button {
    button
        .ghost_outline_compact()
        .when(!compact, |button| button.small())
        .text_body(compact, cx)
}

pub(crate) fn quiet_action(button: Button, compact: bool, cx: &App) -> Button {
    button
        .ghost()
        .compact()
        .when(!compact, |button| button.small())
        .text_body(compact, cx)
        .text_color(cx.theme().muted_foreground)
}
