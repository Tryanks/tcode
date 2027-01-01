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

pub(crate) fn content_insets_gliding(
    id: &'static str,
    owner: Option<&crate::motion::owned::Owned>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Edges {
    let target = content_insets(window);
    glide_insets(id, owner, target, window, cx)
}

pub(crate) fn insets_along(
    id: &'static str,
    sides: Sides,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Edges {
    let seam = content_insets(window);
    let along = |runs: bool, inset: f32| if runs { inset } else { 0.0 };
    let target = Edges {
        top: along(sides.top, seam.top),
        right: along(sides.right, seam.right),
        bottom: along(sides.bottom, seam.bottom),
        left: along(sides.left, seam.left),
    };
    glide_insets(id, None, target, window, cx)
}

pub(crate) fn inset_from_seam<E: crate::scene::Decorate>(
    surface: E,
    id: &'static str,
    sides: Sides,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> E {
    let inset = insets_along(id, sides, window, cx);
    surface
        .pad_top(inset.top)
        .pad_bottom(inset.bottom)
        .pad_left(inset.left)
        .pad_right(inset.right)
}

fn glide_insets(
    id: &'static str,
    owner: Option<&crate::motion::owned::Owned>,
    target: Edges,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Edges {
    let clock = crate::motion::Clock::from(owner);
    let mut edge = |name: &'static str, value: f32| {
        clock.transition(
            crate::scene::ViewKey::Child(std::sync::Arc::new(id.into()), name.into()),
            value,
            &crate::motion::Curve::STEP,
            window,
            cx,
        )
    };
    Edges {
        top: edge("top", target.top),
        right: edge("right", target.right),
        bottom: edge("bottom", target.bottom),
        left: edge("left", target.left),
    }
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
