use crate::ui_prelude::*;
use fuju::Edges;

pub(crate) struct Sides {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}
impl Sides {
    pub const ALL: Self = Self {
        left: true,
        right: true,
        top: true,
        bottom: true,
    };
}

pub(crate) const COMPACT_BREAKPOINT: f32 = 900.;

pub(crate) fn content_insets(window: &Surface) -> Edges {
    let viewport = window.viewport_size();
    let visible = window.visual_viewport();
    Edges {
        top: visible.y,
        right: viewport.width - visible.right(),
        bottom: viewport.height - visible.bottom(),
        left: visible.x,
    }
}

pub(crate) fn inset_from_seam<E: crate::scene::Decorate>(
    surface: E,
    sides: Sides,
    window: &Surface,
) -> E {
    let inset = content_insets(window);
    surface
        .pad_top(if sides.top { inset.top } else { 0. })
        .pad_bottom(if sides.bottom { inset.bottom } else { 0. })
        .pad_left(if sides.left { inset.left } else { 0. })
        .pad_right(if sides.right { inset.right } else { 0. })
}

pub(crate) fn compact_for(content_width: f32) -> bool {
    content_width < COMPACT_BREAKPOINT
}

pub(crate) fn window_is_compact(window: &Surface, cx: &ClientUi) -> bool {
    let width = window.visual_viewport().width;
    if is_mobile(cx) {
        compact_for(width)
    } else {
        cx.is_browser()
            && width < crate::shell::SIDEBAR_MIN_WIDTH + crate::chat::HEADER_COMPACT_MIN_WIDTH
    }
}

pub(crate) fn keyboard_covers_window(window: &Surface) -> bool {
    window.info.keyboard.bottom > window.info.safe_area.bottom
}

pub(crate) fn is_mobile(cx: &ClientUi) -> bool {
    cx.has_global::<MobileOverride>() || cfg!(any(target_os = "android", target_os = "ios"))
}

struct MobileOverride;

pub fn force_mobile_layout(cx: &mut ClientUi) {
    cx.set_global(MobileOverride);
}
