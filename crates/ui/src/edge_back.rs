use crate::ui_prelude::*;
use std::time::Duration;

use crate::motion::{Spring, spring};

#[derive(Default)]
pub(crate) struct BackProgress {
    pub travel: f32,
    pub velocity: f32,
    pub width: f32,
}

impl BackProgress {
    pub fn progress(&self) -> f32 {
        (f32::from(self.travel) / f32::from(self.width).max(1.)).clamp(0., 1.)
    }

    pub fn past_threshold(&self) -> bool {
        self.travel >= self.width / 3.
    }

    pub fn commits(&self) -> bool {
        self.past_threshold() || (self.travel >= 32. && self.velocity >= 600.)
    }

    pub fn offset(progress: f32, extent: f32) -> f32 {
        extent * progress.clamp(0., 1.)
    }
}

pub(crate) const SETTLE: Duration = Duration::from_millis(200);
pub(crate) const EDGE_WIDTH: f32 = 20.;

pub(crate) fn settle(
    id: impl Into<crate::scene::ViewKey>,
    progress: f32,
    dragging: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> f32 {
    spring(
        id,
        progress,
        Spring::new(SETTLE).with_travel(!dragging),
        window,
        cx,
    )
}
