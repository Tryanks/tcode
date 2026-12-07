use std::sync::Arc;

use gpui::{App, ElementId, ImageCacheError, ImageSource, Pixels, RenderImage, Size, Window, px};

#[derive(Clone)]
pub(crate) enum ImageLoad {
    Loading,
    Loaded(Arc<RenderImage>),
    Failed,
}

impl ImageLoad {
    pub(crate) fn settled(&self) -> bool {
        !matches!(self, Self::Loading)
    }

    pub(crate) fn size(&self) -> Option<Size<Pixels>> {
        match self {
            Self::Loaded(image) => {
                let size = image.size(0);
                (size.width.0 > 0 && size.height.0 > 0)
                    .then(|| gpui::size(px(size.width.0 as f32), px(size.height.0 as f32)))
            }
            Self::Loading | Self::Failed => None,
        }
    }
}

pub(crate) fn image_load(source: &ImageSource, window: &mut Window, cx: &mut App) -> ImageLoad {
    let decoded: Option<Result<Arc<RenderImage>, ImageCacheError>> = match source {
        ImageSource::Custom(load) => load(window, cx),
        ImageSource::Render(image) => Some(Ok(image.clone())),
        ImageSource::Resource(_) | ImageSource::Image(_) => {
            if cfg!(debug_assertions) {
                panic!("draw pictures through `store::images`, which holds them within a budget");
            }
            Some(Err(ImageCacheError::Asset(
                "not read by store::images".into(),
            )))
        }
    };
    match decoded {
        None => ImageLoad::Loading,
        Some(Ok(image)) => ImageLoad::Loaded(image),
        Some(Err(_)) => ImageLoad::Failed,
    }
}

pub(crate) fn image_arrival(
    clock: super::Clock<'_>,
    id: impl Into<ElementId>,
    source: &ImageSource,
    curve: impl Into<super::Curve>,
    window: &mut Window,
    cx: &mut App,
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
