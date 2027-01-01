use crate::scene::Control;
use crate::ui_prelude::*;
use fuju::Color;

use std::time::Duration;

pub struct BreathingDot {
    color: Color,
    diameter: Option<f32>,
}

impl BreathingDot {
    pub fn new(color: Color) -> Self {
        Self {
            color,
            diameter: None,
        }
    }

    pub fn diameter(mut self, diameter: f32) -> Self {
        self.diameter = Some(diameter);
        self
    }
}

impl Control for BreathingDot {
    fn compose(self, _: &mut Surface, _: &mut ClientUi) -> impl IntoWidget {
        Widget::cycle(
            Duration::from_millis(1800),
            0.,
            (self.diameter, self.color),
            |(diameter, color), phase, text| {
                let breath = fuju::Easing::EaseInOut.sample(1. - (2. * phase - 1.).abs());
                let size = diameter.unwrap_or(text.font.size);
                let dot = diameter.unwrap_or(size * 0.5) * (1. - 0.24 * breath);
                block().fixed().size(size).center().child(
                    block()
                        .size(dot)
                        .pill()
                        .background(color)
                        .opacity(1. - 0.6 * breath),
                )
            },
        )
    }
}
