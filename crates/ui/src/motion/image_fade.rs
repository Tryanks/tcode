use crate::ui_prelude::*;
use std::sync::Arc;

use fuju::Size;

#[derive(Clone)]
pub(crate) enum ImageLoad {
    Loading,
    Loaded(Arc<crate::scene::Frames>),
    Failed,
}

impl ImageLoad {
    pub(crate) fn settled(&self) -> bool {
        !matches!(self, Self::Loading)
    }

    pub(crate) fn size(&self) -> Option<Size> {
        match self {
            Self::Loaded(image) => Some(image.size()),
            Self::Loading | Self::Failed => None,
        }
    }
}

pub(crate) fn image_load(
    source: &crate::scene::PictureSource,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> ImageLoad {
    let decoded = source.resolve(window, cx);
    match decoded {
        None => ImageLoad::Loading,
        Some(Ok(image)) => ImageLoad::Loaded(image),
        Some(Err(_)) => ImageLoad::Failed,
    }
}

pub(crate) fn image_arrival(
    clock: super::Clock<'_>,
    id: impl Into<ViewKey>,
    source: &crate::scene::PictureSource,
    curve: impl Into<super::Curve>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> f32 {
    let settled = image_load(source, window, cx).settled();
    clock.transition(
        super::child_id(&id.into(), "image-arrival"),
        if settled { 1f32 } else { 0. },
        &curve.into(),
        window,
        cx,
    )
}
