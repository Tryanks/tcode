use crate::dsl::StyledUiExt as _;
use gpui::{
    App, ElementId, Entity, Hsla, InteractiveElement as _, IntoElement as _, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div,
};
use gpui_base::motion::Interpolate as _;

use super::{Clock, Colour, Curve, Sampled, child_id, owned::Owned};

const LAYER: &str = "hover-layer";

pub(crate) fn blend(rest: Hsla, hover: Hsla, reveal: f32) -> Hsla {
    Colour(rest).interpolate(&Colour(hover), reveal).0
}

pub(crate) fn pointer_hover(
    listener: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    move |entered, window, cx| {
        if !(*entered && window.last_input_was_touch()) {
            listener(entered, window, cx);
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Hover {
    pointer: bool,
    held: bool,
}

fn hover_state(id: &ElementId, window: &mut Window, cx: &mut App) -> Entity<Hover> {
    window.use_keyed_state(child_id(id, "hovered"), cx, |_, _| Hover::default())
}

fn tracked_hover(
    id: &ElementId,
    window: &mut Window,
    cx: &mut App,
) -> (
    Hover,
    impl Fn(&bool, &mut Window, &mut App) + 'static + use<>,
) {
    let state = hover_state(id, window, cx);
    let now = *state.read(cx);
    let on_hover = pointer_hover(move |is_hovered: &bool, _: &mut Window, cx: &mut App| {
        state.update(cx, |hover, cx| {
            if hover.pointer != *is_hovered {
                hover.pointer = *is_hovered;
                cx.notify();
            }
        });
    });
    (now, on_hover)
}

pub(crate) fn hovered<I: Into<ElementId>>(
    id: I,
    window: &mut Window,
    cx: &mut App,
) -> (
    bool,
    impl Fn(&bool, &mut Window, &mut App) + 'static + use<I>,
) {
    let (hover, on_hover) = tracked_hover(&id.into(), window, cx);
    (hover.pointer, on_hover)
}

pub(crate) fn hold_hover_layer(owner: ElementId, held: bool, window: &mut Window, cx: &mut App) {
    let layer = ElementId::Name(std::any::type_name::<Sampled>().into());
    let state = window.with_id(owner, |window| {
        window.with_id(layer, |window| hover_state(&LAYER.into(), window, cx))
    });
    state.update(cx, |hover, _| hover.held = held);
}

pub(crate) fn hover_fill<I: Into<ElementId>>(
    clock: Clock<'_>,
    id: I,
    rest: Hsla,
    hover: Hsla,
    curve: &Curve,
    window: &mut Window,
    cx: &mut App,
) -> (
    Hsla,
    impl Fn(&bool, &mut Window, &mut App) + 'static + use<I>,
) {
    let id = id.into();
    let (hovered, on_hover) = hovered(id.clone(), window, cx);
    let target = Colour(if hovered { hover } else { rest });
    let fill = clock.transition(child_id(&id, "hover-fill"), target, curve, window, cx);
    (fill.0, on_hover)
}

pub(crate) fn hover_layer(
    owner: Option<(&Owned, SharedString)>,
    rest: Hsla,
    hover: Hsla,
    radius: Pixels,
    curve: Curve,
) -> Sampled {
    let owner = owner.map(|(motion, key)| (motion.clone(), key));
    Sampled::new(move |window, cx| {
        let (state, on_hover) = tracked_hover(&LAYER.into(), window, cx);
        let (clock, id) = match &owner {
            Some((motion, key)) => (Clock::Owned(motion), ElementId::from(key.clone())),
            None => (Clock::Element, ElementId::from(LAYER)),
        };
        let target = Colour(if state.pointer || state.held {
            hover
        } else {
            rest
        });
        let fill = clock.transition(child_id(&id, "hover-fill"), target, &curve, window, cx);
        div()
            .id(LAYER)
            .fill_abs()
            .rounded(radius)
            .bg(fill.0)
            .on_hover(on_hover)
            .into_any_element()
    })
}
