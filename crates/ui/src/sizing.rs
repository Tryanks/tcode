use serde::{Deserialize, Serialize};

const VIEWPORT_INSET: f32 = 32.;
const VIEWPORT_FLOOR: f32 = 120.;

pub fn fit_viewport(desired: f32, available: f32) -> f32 {
    desired.min((available - VIEWPORT_INSET).max(VIEWPORT_FLOOR))
}

#[derive(Clone, Default, Copy, PartialEq, Debug, Deserialize, Serialize)]
pub enum Size {
    Size(f32),
    XSmall,
    Small,
    #[default]
    Medium,
    Large,
}

impl From<f32> for Size {
    fn from(size: f32) -> Self {
        Self::Size(size)
    }
}

pub trait Sizable: Sized {
    fn with_size(self, size: impl Into<Size>) -> Self;

    #[inline(always)]
    fn xsmall(self) -> Self {
        self.with_size(Size::XSmall)
    }

    #[inline(always)]
    fn small(self) -> Self {
        self.with_size(Size::Small)
    }

    #[inline(always)]
    fn large(self) -> Self {
        self.with_size(Size::Large)
    }
}
