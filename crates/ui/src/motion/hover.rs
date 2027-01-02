use crate::motion::Interpolate as _;
use crate::ui_prelude::*;
use fuju::Color;

use super::{Clock, Colour, Curve, Sampled, child_id, owned::Owned};

const LAYER: &str = "hover-layer";

pub(crate) fn blend(rest: Color, hover: Color, reveal: f32) -> Color {
    Colour(rest).interpolate(Colour(hover), reveal).0
}

pub(crate) fn pointer_hover(
    listener: impl Fn(&bool, &mut Surface, &mut ClientUi) + 'static,
) -> impl Fn(&bool, &mut Surface, &mut ClientUi) + 'static {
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

fn hover_state(id: &ViewKey, window: &mut Surface, cx: &mut ClientUi) -> Model<Hover> {
    window.local(child_id(id, "hovered"), cx, |_, _| Hover::default())
}

fn tracked_hover(
    id: &ViewKey,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> (
    Hover,
    impl Fn(&bool, &mut Surface, &mut ClientUi) + 'static + use<>,
) {
    let state = hover_state(id, window, cx);
    let now = *state.read(cx);
    let on_hover = pointer_hover(
        move |is_hovered: &bool, _: &mut Surface, cx: &mut ClientUi| {
            state.update(cx, |hover, cx| {
                if hover.pointer != *is_hovered {
                    hover.pointer = *is_hovered;
                    cx.changed();
                }
            });
        },
    );
    (now, on_hover)
}

pub(crate) fn hovered<I: Into<ViewKey>>(
    id: I,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> (
    bool,
    impl Fn(&bool, &mut Surface, &mut ClientUi) + 'static + use<I>,
) {
    let (hover, on_hover) = tracked_hover(&id.into(), window, cx);
    (hover.pointer, on_hover)
}

pub(crate) fn hold_hover_layer(
    owner: ViewKey,
    held: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let layer = ViewKey::Name(std::any::type_name::<Sampled>().into());
    let state = window.with_id(owner, |window| {
        window.with_id(layer, |window| hover_state(&LAYER.into(), window, cx))
    });
    state.update(cx, |hover, _| hover.held = held);
}

pub(crate) fn hover_fill<I: Into<ViewKey>>(
    clock: Clock<'_>,
    id: I,
    rest: Color,
    hover: Color,
    curve: &Curve,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> (
    Color,
    impl Fn(&bool, &mut Surface, &mut ClientUi) + 'static + use<I>,
) {
    let id = id.into();
    let (hovered, on_hover) = hovered(id.clone(), window, cx);
    let target = Colour(if hovered { hover } else { rest });
    let fill = clock.transition(child_id(&id, "hover-fill"), target, curve, window, cx);
    (fill.0, on_hover)
}

pub(crate) fn hover_layer(
    owner: Option<(&Owned, SmolStr)>,
    rest: Color,
    hover: Color,
    radius: f32,
    curve: Curve,
) -> Sampled {
    let owner = owner.map(|(motion, key)| (motion.clone(), key));
    Sampled::new(move |window, cx| {
        let (state, on_hover) = tracked_hover(&LAYER.into(), window, cx);
        let (clock, id) = match &owner {
            Some((motion, key)) => (Clock::Owned(motion), ViewKey::from(key.clone())),
            None => (Clock::Element, ViewKey::from(LAYER)),
        };
        let target = Colour(if state.pointer || state.held {
            hover
        } else {
            rest
        });
        let fill = clock.transition(child_id(&id, "hover-fill"), target, &curve, window, cx);
        block()
            .id(LAYER)
            .fill_abs()
            .round(radius)
            .background(fill.0)
            .on_hover(on_hover)
            .widget()
    })
}
