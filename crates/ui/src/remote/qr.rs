use crate::ui_prelude::*;
use qrcode::render::svg;

pub(super) fn beside_qr(
    id: impl Into<ElementId>,
    reflow: crate::motion::reflow::Reflow,
    text: impl gpui::IntoElement,
    payload: Option<&str>,
    compact: bool,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Div {
    let id = id.into();
    let payload = payload.filter(|payload| qrcode::QrCode::new(payload.as_bytes()).is_ok());
    let qr = payload.map(|payload| {
        let qr = crate::motion::cross_fade(id, payload.to_owned(), window, cx, |payload, _, cx| {
            qr_element(payload, compact, cx).unwrap_or_else(crate::empty)
        });
        reflow.part("qr", qr)
    });
    let layout = if compact {
        kids!(v_flex().items_center(), reflow.part("text", text), ..qr)
    } else {
        kids!(
            h_flex().items_center(),
            ..qr,
            reflow.part("text", div().flex_1().min_w(px(200.)).child(text))
        )
    };
    let layout = layout.w_full().gap(cx.theme().tokens.spacing.lg);
    div().w_full().child(reflow.render(layout))
}

pub(super) fn qr_element(payload: &str, compact: bool, cx: &App) -> Option<AnyElement> {
    let module: f32 = if compact { 4. } else { 2. };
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
            .p(cx.theme().tokens.spacing.sm)
            .rounded(cx.theme().tokens.radius.sm)
            .bg(gpui::white())
            .border_1()
            .border_color(cx.theme().border)
            .child(graphic)
            .into_any_element(),
    )
}
