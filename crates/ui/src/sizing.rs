use gpui::{Pixels, px};
use serde::{Deserialize, Serialize};

const VIEWPORT_INSET: f32 = 32.;
const VIEWPORT_FLOOR: f32 = 120.;

pub fn fit_viewport(desired: f32, available: Pixels) -> Pixels {
    px(desired.min((f32::from(available) - VIEWPORT_INSET).max(VIEWPORT_FLOOR)))
}

#[derive(Clone, Default, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
pub enum Size {
    Size(Pixels),
    XSmall,
    Small,
    #[default]
    Medium,
    Large,
}

impl From<Pixels> for Size {
    fn from(size: Pixels) -> Self {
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
