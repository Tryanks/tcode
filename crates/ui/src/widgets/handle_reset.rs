use crate::dsl::StyledUiExt as _;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Axis, ClickEvent, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, Window, div, px,
};
use gpui_base::{
    HandleEdge, InteractiveElementExt as _, ResizeHandleContext, ResizeHandleRenderer,
};

pub(crate) type Reset = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub(crate) fn appearance(
    on_reset: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> ResizeHandleRenderer {
    let on_reset: Reset = Rc::new(on_reset);
    Rc::new(move |handle, _, cx| Some(line(handle, on_reset.clone(), cx)))
}

pub(crate) fn line(handle: &ResizeHandleContext, on_reset: Reset, cx: &App) -> AnyElement {
    let theme = cx.global::<gpui_base::Theme>();
    let colour = if handle.is_active() {
        theme
            .resizable
            .active_handle
            .unwrap_or(theme.tokens.colors.ring)
    } else {
        theme.resizable.handle.unwrap_or(theme.tokens.colors.border)
    };
    let line = match handle.axis() {
        Axis::Horizontal => div().h_full().w(px(1.)),
        Axis::Vertical => div().w_full().h(px(1.)),
    };
    let band = match handle.axis() {
        Axis::Horizontal => div().flex(),
        Axis::Vertical => div().flex().flex_col(),
    };
    match handle.edge() {
        None => band.justify_center(),
        Some(HandleEdge::Leading) => band.justify_start(),
        Some(HandleEdge::Trailing) => band.justify_end(),
    }
    .id("handle-reset")
    .fill_abs()
    .on_double_click(move |event, window, cx| on_reset(event, window, cx))
    .child(line.flex_none().bg(colour))
    .into_any_element()
}
