use crate::motion::STEP;
use crate::scene::{Control, fraction};
use crate::session::WeakModel;
use crate::ui_prelude::*;
use fuju::{Interpolate, Size};

use super::state::MarkdownState;
use crate::motion::GlideState;

pub(super) const MAX_HEIGHT: f32 = 720.;
const MIN_SIDE: f32 = 15.;
const UNPREVIEWED: Size = Size {
    width: 120.,
    height: 80.,
};

pub(super) struct FittedImage<E> {
    source: crate::scene::PictureSource,
    image: E,
    owner: WeakModel<MarkdownState>,
    path: String,
    revision: usize,
    previous_size: Option<Size>,
    glide: GlideState,
    motion: crate::motion::owned::Owned,
}

impl<E: IntoWidget + Decorate + 'static> FittedImage<E> {
    pub(super) fn new(
        source: crate::scene::PictureSource,
        image: E,
        owner: &Model<MarkdownState>,
        path: String,
        cx: &ClientUi,
    ) -> Self {
        let (revision, previous_size) = owner.read(cx).image_layout(&path);
        let glide = owner.read(cx).glide(&path);
        let motion = owner.read(cx).motion();
        Self {
            source,
            image,
            owner: owner.downgrade(),
            path,
            revision,
            previous_size,
            glide,
            motion,
        }
    }
}

impl<E: IntoWidget + Decorate + 'static> Control for FittedImage<E> {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let intrinsic = crate::motion::image_load(&self.source, window, cx)
            .size()
            .unwrap_or(UNPREVIEWED);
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
            STEP,
            window,
            cx,
        );
        let run = self.glide.start(crate::motion::size_key(intrinsic), cx);
        block()
            .max_width(fraction(1.))
            .layout_children(Fit { intrinsic, run })
            .child(self.image.opacity(arrived))
            .widget()
            .positioned(move |at, window, _| self.glide.painted_at(at.bounds().size(), window))
    }
}

struct Fit {
    intrinsic: Size,
    run: Option<(Size, f32)>,
}
impl fuju::Element for Fit {
    fn layout(&mut self, limits: fuju::Limits, children: &mut fuju::LayoutChildren) -> Size {
        let natural = fit(self.intrinsic, Some(limits.max.width));
        let shown = limits.constrain(
            self.run
                .map_or(natural, |(from, p)| from.interpolate(natural, p)),
        );
        let fitted = if self.run.is_some() {
            shown
        } else {
            fit(self.intrinsic, Some(shown.width))
        };
        if !children.is_empty() {
            children.measure(0, fuju::Limits::tight(fitted));
            children.place(0, fitted.into());
        }
        shown
    }
}

pub(super) fn fit(intrinsic: Size, available_width: Option<f32>) -> Size {
    if intrinsic.width <= 0.0 || intrinsic.height <= 0.0 {
        return fit(UNPREVIEWED, available_width);
    }
    let ratio = intrinsic.height / intrinsic.width;
    let width = available_width
        .map_or(intrinsic.width, |available| intrinsic.width.min(available))
        .min(MAX_HEIGHT / ratio);
    fuju::Size::new(width.max(MIN_SIDE), (width * ratio).max(MIN_SIDE))
}
