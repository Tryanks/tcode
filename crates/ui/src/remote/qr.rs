use crate::ui_prelude::*;

pub(super) fn beside_qr(
    id: impl Into<ViewKey>,
    reflow: crate::motion::reflow::Reflow,
    text: impl crate::scene::IntoWidget,
    payload: Option<&str>,
    compact: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> crate::scene::Block {
    let id = id.into();
    let payload = payload.filter(|payload| qrcode::QrCode::new(payload.as_bytes()).is_ok());
    let qr = payload.map(|payload| {
        let qr = crate::motion::cross_fade(id, payload.to_owned(), window, cx, |payload, _, cx| {
            qr_element(payload, compact, cx).unwrap_or_else(crate::empty)
        });
        reflow.part("qr", qr)
    });
    let layout = if compact {
        kids!(vstack().items_center(), reflow.part("text", text), ..qr)
    } else {
        kids!(
            hstack().items_center(),
            ..qr,
            reflow.part("text", block().grow().min_width(200.).child(text))
        )
    };
    let layout = layout.fill_width().gap(cx.theme().tokens.spacing.lg);
    block().fill_width().child(reflow.render(layout))
}

pub(super) fn qr_element(payload: &str, compact: bool, cx: &ClientUi) -> Option<Widget> {
    let module: f32 = if compact { 4. } else { 2. };
    let code = qrcode::QrCode::new(payload.as_bytes()).ok()?;
    let width = code.width() as f32;
    let graphic = crate::scene::canvas(move |canvas| {
        for y in 0..code.width() {
            let mut x = 0;
            while x < code.width() {
                if code[(x, y)] == qrcode::Color::Light {
                    x += 1;
                    continue;
                }
                let first = x;
                while x < code.width() && code[(x, y)] == qrcode::Color::Dark {
                    x += 1;
                }
                canvas.fill(
                    fuju::Rect::new(
                        first as f32 * module,
                        y as f32 * module,
                        (x - first) as f32 * module,
                        module,
                    ),
                    fuju::Color::BLACK,
                    0.,
                );
            }
        }
    })
    .size(width * module);
    Some(
        block()
            .fixed()
            .pad(cx.theme().tokens.spacing.sm)
            .round(cx.theme().tokens.radius.sm)
            .background(fuju::Color::WHITE)
            .border(1.)
            .border_color(cx.theme().border)
            .child(graphic)
            .widget(),
    )
}
