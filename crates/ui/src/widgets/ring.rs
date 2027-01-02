use crate::scene::canvas;
use crate::ui_prelude::*;
use fuju::{Color, Path, Point};

pub(crate) fn ring_canvas(pct: f32, fg: Color, track: Color) -> impl IntoWidget {
    canvas(move |canvas| {
        let center = Point::new(canvas.size.width / 2., canvas.size.height / 2.);
        let radius = 6.5;
        let width = 2.5;
        canvas.path(stroked_arc(center, radius, 0., 360.), track, width);
        let amount = pct.clamp(0., 100.);
        if amount > 0. {
            canvas.path(
                stroked_arc(center, radius, -90., -90. + amount * 3.6),
                fg,
                width,
            );
        }
    })
    .size(16.)
}

fn stroked_arc(center: fuju::Point, radius: f32, start_deg: f32, end_deg: f32) -> Path {
    let mut builder = Path::new();
    let steps = 48;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let angle = (start_deg + (end_deg - start_deg) * t).to_radians();
        let p = fuju::Point::new(
            center.x + radius * angle.cos(),
            center.y + radius * angle.sin(),
        );
        if i == 0 {
            builder.move_to(p);
        } else {
            builder.line_to(p);
        }
    }
    builder
}
