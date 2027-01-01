use crate::dsl::{DbgExt as _, StyledUiExt as _};
use crate::material::accessible_clickable;
use crate::scene::{Block, Build as _, Container as _, Decorate, block};
use crate::scene::{Decorate as _, hstack, vstack};
use crate::session::ClientUi;
use crate::theme::ActiveTheme as _;
use crate::typography::TextRole as _;
use fuju::Role;
use smol_str::SmolStr;

const BLEED: f32 = 8.;

fn row_style<E: Decorate>(row: E, compact: bool, cx: &ClientUi) -> E {
    crate::material::flat_row(row, compact, cx).items_center()
}

pub(crate) fn flat_row(compact: bool, cx: &ClientUi) -> Block {
    row_style(hstack(), compact, cx)
}

pub(crate) fn flat_entry(id: SmolStr, label: SmolStr, compact: bool, cx: &ClientUi) -> Block {
    row_style(
        accessible_clickable(hstack(), id.clone(), Role::Button, label, cx),
        compact,
        cx,
    )
    .dbg(id)
}

pub(crate) fn flat_hover(cx: &ClientUi) -> Block {
    block()
        .absolute()
        .top(0.0)
        .bottom(0.0)
        .left(-BLEED)
        .right(-BLEED)
        .child(crate::material::row_hover(
            crate::material::radius_chip(cx),
            cx,
        ))
}

pub(crate) fn flat_caption(label: impl Into<SmolStr>, cx: &ClientUi) -> Block {
    block()
        .min_width(0.0)
        .text_caption(cx)
        .font_normal()
        .child(crate::widgets::fade_text(label.into()))
}

pub(crate) fn flat_heading(cx: &ClientUi) -> Block {
    hstack()
        .fill_width()
        .min_height(24.)
        .pad_bottom(cx.theme().tokens.spacing.xs)
        .gap(6.)
        .items_center()
}

pub(crate) fn flat_body(
    title: impl Into<SmolStr>,
    muted: bool,
    tags: Vec<Block>,
    lines: Vec<crate::scene::Widget>,
    compact: bool,
    cx: &ClientUi,
) -> Block {
    let title = block()
        .min_width(0.0)
        .text_body(compact, cx)
        .font_medium()
        .when(muted, |title| title.ink(cx.theme().muted_foreground))
        .child(crate::widgets::fade_text(title.into()));
    vstack()
        .grow_min()
        .child(
            hstack()
                .min_width(0.0)
                .gap(6.)
                .items_center()
                .child(title)
                .children(tags),
        )
        .children(lines)
}

pub(crate) fn square_size(compact: bool) -> f32 {
    if compact { 28. } else { 24. }
}
