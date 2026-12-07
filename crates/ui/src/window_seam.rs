use gpui::{App, Edges, Global, Pixels, Window, px};

const INSETS: std::time::Duration = std::time::Duration::from_millis(200);

pub(crate) const COMPACT_BREAKPOINT: f32 = 900.;

pub(crate) fn content_insets(window: &Window) -> Edges<Pixels> {
    let viewport = window.viewport_size();
    let visible = window.fully_visible_bounds();
    Edges {
        top: visible.origin.y,
        right: viewport.width - visible.right(),
        bottom: viewport.height - visible.bottom(),
        left: visible.origin.x,
    }
}

/// [`content_insets`] as the surface `id` lays its content out against them:
/// each edge glides to a new value (a software keyboard sliding up or down,
/// a rotation) over [`INSETS`], and lands at once with motion reduced.
/// The glide is kept by `owner` for a surface drawn under a new parent as
/// the window turns compact or wide, in element state otherwise.
///
/// Gap: the platform moves its keyboard on its own curve and duration, but
/// GPUI's `WindowInsets` carries only where the keyboard ends up — the iOS
/// host reads just the end frame of `keyboardWillChangeFrame`, and Android's
/// insets listener reports end states — so the content cannot ride the
/// keyboard's own curve and takes gpui-base's default ease out instead. Once
/// GPUI hands over the keyboard's animation, the insets follow it here.
pub(crate) fn content_insets_gliding(
    id: &'static str,
    owner: Option<&crate::motion::owned::Owned>,
    window: &mut Window,
    cx: &mut App,
) -> Edges<Pixels> {
    let target = content_insets(window);
    glide_insets(id, owner, target, window, cx)
}

pub(crate) fn insets_along(
    id: &'static str,
    sides: Edges<bool>,
    window: &mut Window,
    cx: &mut App,
) -> Edges<Pixels> {
    let seam = content_insets(window);
    let along = |runs: bool, inset: Pixels| if runs { inset } else { Pixels::ZERO };
    let target = Edges {
        top: along(sides.top, seam.top),
        right: along(sides.right, seam.right),
        bottom: along(sides.bottom, seam.bottom),
        left: along(sides.left, seam.left),
    };
    glide_insets(id, None, target, window, cx)
}

pub(crate) fn inset_from_seam<E: gpui::Styled>(
    surface: E,
    id: &'static str,
    sides: Edges<bool>,
    window: &mut Window,
    cx: &mut App,
) -> E {
    let inset = insets_along(id, sides, window, cx);
    surface
        .pt(inset.top)
        .pb(inset.bottom)
        .pl(inset.left)
        .pr(inset.right)
}

fn glide_insets(
    id: &'static str,
    owner: Option<&crate::motion::owned::Owned>,
    target: Edges<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Edges<Pixels> {
    let clock = crate::motion::Clock::from(owner);
    let mut edge = |name: &'static str, value: Pixels| {
        clock.transition(
            gpui::ElementId::NamedChild(std::sync::Arc::new(id.into()), name.into()),
            value,
            &crate::motion::Curve::new(INSETS),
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

pub(crate) fn compact_for(content_width: Pixels) -> bool {
    content_width < px(COMPACT_BREAKPOINT)
}

pub(crate) fn window_is_compact(window: &Window, cx: &App) -> bool {
    is_mobile(cx) && compact_for(window.fully_visible_bounds().size.width)
}

pub(crate) fn keyboard_covers_window(window: &Window) -> bool {
    window.visual_viewport_bounds().bottom() < window.viewport_size().height
}

pub(crate) fn is_mobile(cx: &App) -> bool {
    cx.has_global::<MobileOverride>() || gpui_base::is_mobile()
}

struct MobileOverride;

impl Global for MobileOverride {}

pub fn force_mobile_layout(cx: &mut App) {
    cx.set_global(MobileOverride);
}
