use crate::sizing::{Sizable, Size};
use crate::ui_prelude::*;
use gpui::{
    Animation, AnimationExt as _, Bounds, ContentMask, Hsla, RenderOnce, StyleRefinement, canvas,
    fill, point, relative, size,
};
use gpui_base::StyledExt as _;
use gpui_base::{ProgressIndicator, ProgressTrack};
use std::time::Duration;

#[derive(IntoElement)]
pub struct Progress {
    id: ElementId,
    style: StyleRefinement,
    color: Option<Hsla>,
    track: Option<Hsla>,
    value: f32,
    mark: Option<f32>,
    size: Size,
    loading: bool,
}
impl Progress {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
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
    pub fn color(mut self, color: impl Into<Hsla>) -> Self {
        self.color = Some(color.into());
        self
    }
    pub fn track(mut self, track: impl Into<Hsla>) -> Self {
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

fn marked_bar(shown: f32, mark: f32, (color, track): (Hsla, Hsla), line: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bar, _, window, _| {
            let reach = px(3.);
            let overhang = px(2.);
            let at = bar.left()
                + (bar.size.width * (mark / 100.))
                    .min(bar.size.width - reach)
                    .max(reach);
            let filled = Bounds::new(
                bar.origin,
                size(bar.size.width * (shown / 100.), bar.size.height),
            );
            for (left, right) in [(bar.left(), at - reach), (at + reach, bar.right())] {
                let side = Bounds::from_corners(
                    point(left, bar.top()),
                    point(right.max(left), bar.bottom()),
                );
                window.with_content_mask(Some(ContentMask { bounds: side }), |window| {
                    for (bounds, color) in [(bar, track), (filled, color)] {
                        let radius = bounds.size.height.min(bounds.size.width) / 2.;
                        window.paint_quad(fill(bounds, color).corner_radii(radius));
                    }
                });
            }
            window.paint_quad(
                fill(
                    Bounds::from_corners(
                        point(at - px(1.), bar.top() - overhang),
                        point(at + px(1.), bar.bottom() + overhang),
                    ),
                    line,
                )
                .corner_radii(px(1.)),
            );
        },
    )
    .absolute()
    .size_full()
}

impl RenderOnce for Progress {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = self.color.unwrap_or(cx.theme().primary);
        let color = crate::motion::step((self.id.clone(), "color"), target, window, cx);
        let track = crate::motion::step(
            (self.id.clone(), "track"),
            self.track.unwrap_or(target.opacity(0.2)),
            window,
            cx,
        );
        let height = match self.size {
            Size::XSmall => px(4.),
            Size::Small => px(6.),
            Size::Medium => px(8.),
            Size::Large => px(10.),
            Size::Size(v) => v,
        };
        let value = self.value;
        let shown = crate::motion::step((self.id.clone(), "value"), value, window, cx);
        let mark = self
            .mark
            .map(|mark| crate::motion::step((self.id.clone(), "mark"), mark, window, cx));
        let reduce_motion = cx.reduce_motion();
        let bar = gpui_base::Progress::new(self.id)
            .value(value)
            .indeterminate(self.loading)
            .w_full()
            .relative()
            .h(height)
            .rounded(height / 2.)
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
            ProgressTrack::new()
                .absolute()
                .size_full()
                .rounded(height / 2.)
                .bg(track),
            ProgressIndicator::new()
                .absolute()
                .top_0()
                .left_0()
                .h_full()
                .rounded(height / 2.)
                .bg(color)
                .map(|this| {
                    if self.loading && reduce_motion {
                        this.left(relative(0.35))
                            .w(relative(0.3))
                            .into_any_element()
                    } else if self.loading {
                        this.with_animation(
                            "progress-loading",
                            Animation::new(Duration::from_secs(1)).repeat(),
                            |this, delta| this.left(relative(delta * 0.7)).w(relative(0.3)),
                        )
                        .into_any_element()
                    } else {
                        this.w(relative(shown / 100.)).into_any_element()
                    }
                })
        )
    }
}
