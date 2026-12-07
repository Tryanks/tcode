use gpui::{
    AnyElement, App, ElementId, IntoElement as _, ParentElement as _, Styled as _, Window, div, px,
};
use gpui_base::{h_flex, v_flex};
use qrcode::render::svg;

use crate::theme::ActiveTheme as _;

const CHANGE: std::time::Duration = std::time::Duration::from_millis(200);

pub(super) fn beside_qr(
    id: impl Into<ElementId>,
    reflow: crate::motion::reflow::Reflow,
    text: impl gpui::IntoElement,
    payload: &str,
    compact: bool,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Div {
    let id = id.into();
    let qr = qrcode::QrCode::new(payload.as_bytes()).is_ok().then(|| {
        let qr = crate::motion::cross_fade(
            id,
            payload.to_owned(),
            CHANGE,
            window,
            cx,
            |payload, _, cx| {
                qr_element(payload, compact, cx).unwrap_or_else(|| div().into_any_element())
            },
        );
        reflow.part("qr", qr)
    });
    let layout = if compact {
        v_flex()
            .items_center()
            .children(qr)
            .child(reflow.part("text", text))
    } else {
        h_flex()
            .flex_wrap()
            .items_start()
            .child(reflow.part("text", div().flex_1().min_w(px(200.)).child(text)))
            .children(qr)
    };
    let layout = layout.w_full().gap(crate::material::section_gap(cx));
    div().w_full().child(reflow.render(layout))
}

pub(super) fn qr_element(payload: &str, compact: bool, cx: &App) -> Option<AnyElement> {
    let module: f32 = if compact { 4. } else { 3. };
    let code = qrcode::QrCode::new(payload.as_bytes()).ok()?;
    let width = code.width() as f32;
    let svg_text = code
        .render::<svg::Color>()
        .quiet_zone(false)
        .module_dimensions(1, 1)
        .dark_color(svg::Color("#000"))
        .light_color(svg::Color("none"))
        .build();
    let graphic = gpui::svg()
        .data(svg_text.as_bytes())
        .size(px(width * module))
        .text_color(gpui::black());
    Some(
        div()
            .flex_none()
            .p(px(crate::material::CARD_INSET))
            .rounded(crate::material::radius_card(cx))
            .bg(gpui::white())
            .border_1()
            .border_color(cx.theme().border)
            .child(graphic)
            .into_any_element(),
    )
}
