//! How faint what is painted now is drawn, as far as Tcode's own fades go.
//!
//! Gap: GPUI multiplies the opacity of every element an element is painted
//! under into what it paints, and keeps that opacity to itself
//! (`Window::element_opacity` is crate-private). A part that must paint
//! differently while it is faint, a raised surface's shadow
//! ([`crate::material::Raised`]), reads it here instead, from each fade that
//! declares its content faint through [`faded`] (a raised surface declares
//! its own opacity for what it holds).

use std::cell::Cell;

use gpui::{AnyElement, IntoElement};

thread_local! {
    static OPACITY: Cell<f32> = const { Cell::new(1.) };
}

pub(crate) fn opacity() -> f32 {
    OPACITY.with(Cell::get)
}

pub(crate) fn within<R>(opacity: f32, paint: impl FnOnce() -> R) -> R {
    let outer = self::opacity();
    OPACITY.with(|cell| cell.set(outer * opacity.clamp(0., 1.)));
    let painted = paint();
    OPACITY.with(|cell| cell.set(outer));
    painted
}

pub(crate) fn faded(opacity: f32, content: impl IntoElement) -> AnyElement {
    let opacity = opacity.clamp(0., 1.);
    super::wrap_prepaint_paint(
        None,
        content.into_any_element(),
        |_, _, child, window, cx| {
            child.as_mut().expect("child").prepaint(window, cx);
        },
        move |child, window, cx| within(opacity, || child.paint(window, cx)),
    )
}
