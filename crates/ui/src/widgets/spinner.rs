use crate::ui_prelude::*;
use std::time::Duration;

use crate::sizing::{Sizable, Size};

use crate::scene::Control;
use fuju::Color;
pub struct Spinner {
    size: Option<Size>,
    color: Option<Color>,
}

impl Spinner {
    pub fn new() -> Self {
        Self {
            size: None,
            color: None,
        }
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }
}

impl Default for Spinner {
    fn default() -> Self {
        Self::new()
    }
}

impl Sizable for Spinner {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.size = Some(size.into());
        self
    }
}

impl Control for Spinner {
    fn compose(self, _: &mut Surface, _: &mut ClientUi) -> impl IntoWidget {
        Widget::cycle(
            Duration::from_millis(800),
            0.,
            (self.size, self.color),
            |(size, color), turn, _| {
                Icon::new(IconName::Loader)
                    .when_some(size, |icon, size| icon.with_size(size))
                    .when_some(color, |icon, color| icon.ink(color))
                    .rotate(std::f32::consts::TAU * fuju::Easing::EaseInOut.sample(turn))
                    .into_block()
            },
        )
    }
}
