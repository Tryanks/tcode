use gpui::{
    App, Hsla, IntoElement, ParentElement as _, Pixels, RenderOnce, Styled as _, Window, div,
};
use gpui_base::motion::{Easing, IterationCount, Keyframe, Keyframes, Timing, animate_keyframes};
use std::time::Duration;

#[derive(IntoElement)]
pub struct BreathingDot {
    color: Hsla,
    diameter: Option<Pixels>,
}

impl BreathingDot {
    pub fn new(color: Hsla) -> Self {
        Self {
            color,
            diameter: None,
        }
    }

    pub fn diameter(mut self, diameter: Pixels) -> Self {
        self.diameter = Some(diameter);
        self
    }
}

impl RenderOnce for BreathingDot {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let breath = animate_keyframes(
            "breathing-dot",
            &Keyframes::try_new([
                Keyframe::new(0., 0.),
                Keyframe::new(0.5, 1.).ease(Easing::EaseInOut),
                Keyframe::new(1., 0.).ease(Easing::EaseInOut),
            ])
            .expect("ordered keyframes from rest to rest"),
            Timing::new(Duration::from_millis(1800)).iterations(IterationCount::Infinite),
            window,
            cx,
        )
        .value;
        let (size, rest) = match self.diameter {
            Some(diameter) => (diameter, diameter),
            None => {
                let size = window.text_style().font_size.to_pixels(window.rem_size());
                (size, size * 0.5)
            }
        };
        let dot = rest * (1. - 0.24 * breath);
        div()
            .flex_none()
            .size(size)
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size(dot)
                    .rounded_full()
                    .bg(self.color)
                    .opacity(1. - 0.6 * breath),
            )
    }
}
