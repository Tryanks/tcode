use crate::scene::Decorate as _;
use crate::scene::canvas;
use crate::scene::{Control, Skin, fraction};
use crate::sizing::{Sizable, Size};
use crate::ui_prelude::*;
use fuju::{Color, Rect};

use std::time::Duration;

pub struct Progress {
    id: ViewKey,
    style: Skin,
    color: Option<Color>,
    track: Option<Color>,
    value: f32,
    mark: Option<f32>,
    size: Size,
    loading: bool,
}
impl Progress {
    pub fn new(id: impl Into<ViewKey>) -> Self {
        Self {
            id: id.into(),
            style: Skin::default(),
            color: None,
            track: None,
            value: 0.,
            mark: None,
            size: Size::Medium,
            loading: false,
        }
    }
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }
    pub fn color(mut self, color: impl Into<Color>) -> Self {
        self.color = Some(color.into());
        self
    }
    pub fn track(mut self, track: impl Into<Color>) -> Self {
        self.track = Some(track.into());
        self
    }
    pub fn value(mut self, value: f32) -> Self {
        self.value = value.clamp(0., 100.);
        self
    }
    pub fn mark(mut self, mark: Option<f32>) -> Self {
        self.mark = mark.map(|mark| mark.clamp(0., 100.));
        self
    }
}
impl Sizable for Progress {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }
}
crate::impl_styled!(Progress => style);

fn marked_bar(
    shown: f32,
    mark: f32,
    (color, track): (Color, Color),
    line: Color,
) -> impl IntoWidget {
    canvas(move |canvas| {
        let bar: Rect = canvas.size.into();
        let reach = 3.;
        let at = (bar.width * mark / 100.).min(bar.width - reach).max(reach);
        let filled = Rect {
            width: bar.width * shown / 100.,
            ..bar
        };
        for (left, right) in [(0., at - reach), (at + reach, bar.width)] {
            let side = Rect::new(left, 0., (right - left).max(0.), bar.height);
            canvas.with_clip(side, |canvas| {
                for (bounds, color) in [(bar, track), (filled, color)] {
                    canvas.fill(bounds, color, bounds.height.min(bounds.width) / 2.);
                }
            });
        }
        canvas.fill(Rect::new(at - 1., -2., 2., bar.height + 4.), line, 1.);
    })
    .absolute()
    .fill()
}

impl Control for Progress {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let target = self.color.unwrap_or(cx.theme().primary);
        let color = crate::motion::step((self.id.clone(), "color"), target, window, cx);
        let track = crate::motion::step(
            (self.id.clone(), "track"),
            self.track.unwrap_or(target.opacity(0.2)),
            window,
            cx,
        );
        let height = match self.size {
            Size::XSmall => 4.,
            Size::Small => 6.,
            Size::Medium => 8.,
            Size::Large => 10.,
            Size::Size(v) => v,
        };
        let value = self.value;
        let shown = crate::motion::step((self.id.clone(), "value"), value, window, cx);
        let mark = self
            .mark
            .map(|mark| crate::motion::step((self.id.clone(), "mark"), mark, window, cx));
        let mut bar = block().id(self.id).role(fuju::Role::Progress);
        if self.loading {
            bar.accessibility().busy = true;
        } else {
            bar.accessibility().range = Some(fuju::ValueRange {
                min: 0.,
                max: 100.,
                value: f64::from(value),
                step: 1.,
            });
        }
        let bar = bar
            .fill_width()
            .height(height)
            .round(height / 2.)
            .refine_style(&self.style);
        if let Some(mark) = mark {
            return bar.child(marked_bar(
                shown,
                mark,
                (color, track),
                cx.theme().foreground,
            ));
        }
        kids!(
            bar,
            block().absolute().fill().round(height/2.).background(track),
            if self.loading => Widget::cycle(Duration::from_secs(1),0.5,(height,color),|(height,color),delta,_|{
                block().absolute().top(0.).left(fraction(delta*0.7)).width(fraction(0.3)).fill_height().round(height/2.).background(color)
            }),
            if !self.loading => block().absolute().top(0.).left(0.).fill_height().round(height/2.)
                .background(color).width(fraction(shown/100.))
        )
    }
}
