use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, Entity, GlobalElementId,
    ImageSource, InspectorElementId, IntoElement, LayoutId, ObjectFit, Pixels, Size, Style, Styled,
    StyledImage as _, WeakEntity, Window, div, img, px, relative, size,
};

use super::state::MarkdownState;
use crate::motion::GlideState;

const ARRIVE: std::time::Duration = std::time::Duration::from_millis(200);

pub(super) const MAX_HEIGHT: Pixels = px(720.);
const MIN_SIDE: Pixels = px(15.);
const UNPREVIEWED: Size<Pixels> = Size {
    width: px(120.),
    height: px(80.),
};

pub(super) struct FittedImage<E> {
    source: ImageSource,
    image: Option<E>,
    owner: WeakEntity<MarkdownState>,
    path: String,
    revision: usize,
    previous_size: Option<Size<Pixels>>,
    glide: GlideState,
    motion: crate::motion::owned::Owned,
}

pub(super) struct FittedLayout {
    intrinsic: Size<Pixels>,
    arrived: f32,
}

impl<E: IntoElement + Styled + 'static> FittedImage<E> {
    pub(super) fn new(
        source: ImageSource,
        image: E,
        owner: &Entity<MarkdownState>,
        path: String,
        cx: &App,
    ) -> Self {
        let (revision, previous_size) = owner.read(cx).image_layout(&path);
        let glide = owner.read(cx).glide(&path);
        let motion = owner.read(cx).motion();
        Self {
            source,
            image: Some(image),
            owner: owner.downgrade(),
            path,
            revision,
            previous_size,
            glide,
            motion,
        }
    }
}

impl<E: IntoElement + Styled + 'static> Element for FittedImage<E> {
    type RequestLayoutState = FittedLayout;
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let intrinsic = img(self.source.clone())
            .object_fit(ObjectFit::Contain)
            .with_fallback(|| {
                div()
                    .w(UNPREVIEWED.width)
                    .h(UNPREVIEWED.height)
                    .into_any_element()
            })
            .into_any_element()
            .layout_as_root(AvailableSpace::min_size(), window, cx);
        if self.previous_size != Some(intrinsic) {
            let owner = self.owner.clone();
            let path = self.path.clone();
            let revision = self.revision;
            cx.defer(move |cx| {
                let _ = owner.update(cx, |state, cx| {
                    state.image_resized(path, revision, intrinsic, cx)
                });
            });
        }
        let arrived = crate::motion::image_arrival(
            crate::motion::Clock::from(&self.motion),
            format!("markdown-image-{}", self.path),
            &self.source,
            ARRIVE,
            window,
            cx,
        );
        let shows = crate::motion::size_key(intrinsic);
        let glide = self.glide.clone();
        let mut style = Style::default();
        style.max_size.width = relative(1.).into();
        let layout_id = window.request_measured_layout(
            style,
            move |known_dimensions, available_space, _, cx| {
                let available_width = known_dimensions.width.or(match available_space.width {
                    AvailableSpace::Definite(width) => Some(width),
                    AvailableSpace::MinContent | AvailableSpace::MaxContent => None,
                });
                glide.toward(shows, fit(intrinsic, available_width), cx)
            },
        );
        (layout_id, FittedLayout { intrinsic, arrived })
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.glide.painted_at(bounds.size, window);
        let fitted = if self.glide.moving(cx.background_executor().now()) {
            bounds.size
        } else {
            fit(layout.intrinsic, Some(bounds.size.width))
        };
        let mut image = self
            .image
            .take()?
            .w(fitted.width)
            .h(fitted.height)
            .opacity(layout.arrived)
            .into_any_element();
        image.prepaint_as_root(
            bounds.origin,
            size(
                AvailableSpace::Definite(fitted.width),
                AvailableSpace::Definite(fitted.height),
            ),
            window,
            cx,
        );
        Some(image)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        image: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(image) = image {
            image.paint(window, cx);
        }
    }
}

pub(super) fn fit(intrinsic: Size<Pixels>, available_width: Option<Pixels>) -> Size<Pixels> {
    if intrinsic.width <= Pixels::ZERO || intrinsic.height <= Pixels::ZERO {
        return fit(UNPREVIEWED, available_width);
    }
    let ratio = intrinsic.height / intrinsic.width;
    let width = available_width
        .map_or(intrinsic.width, |available| intrinsic.width.min(available))
        .min(MAX_HEIGHT / ratio);
    size(width.max(MIN_SIDE), (width * ratio).max(MIN_SIDE))
}
