//! An element whose layout size glides to its content's new size.
//!
//! gpui-base's `MotionReveal` scales one measurement by a progress and its
//! `transition` animates values; neither moves an element's layout from one
//! size to its content's new one, and GPUI has no layout (FLIP) transition.
//! So what is beside or below content that changes size at rest — a body
//! whose output arrived, a picture that decoded, a chip that widened — moves
//! as a consequence of [`SizeGlide`]'s layout, frame by frame, with no
//! bookkeeping of its own.

use std::{cell::RefCell, rc::Rc};

#[cfg(not(target_family = "wasm"))]
use std::time::Instant;
#[cfg(target_family = "wasm")]
use web_time::Instant;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, Size, Style, Window, relative, size,
};

const GLIDE: std::time::Duration = std::time::Duration::from_millis(200);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum GlideAxes {
    #[default]
    Height,
    Width,
    Both,
}

#[derive(Clone, Default)]
pub(crate) struct GlideState(Rc<RefCell<Glide>>);

#[derive(Default)]
struct Glide {
    painted: Option<Size<Pixels>>,
    content: Option<Size<Pixels>>,
    key: Option<u64>,
    run: Option<(Size<Pixels>, Instant)>,
}

impl GlideState {
    pub(crate) fn keyed(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> Self {
        window
            .use_keyed_state(id.into(), cx, |_, _| GlideState::default())
            .read(cx)
            .clone()
    }

    /// Where an owner-clocked glide that starts now starts: the size last
    /// painted, or `None` before the content was painted, when there is
    /// nothing to glide from.
    pub(crate) fn begin(&self) -> Option<Size<Pixels>> {
        let mut glide = self.0.borrow_mut();
        glide.content = None;
        glide.painted
    }

    pub(crate) fn painted(&self) -> bool {
        self.0.borrow().painted.is_some()
    }

    pub(crate) fn moving(&self, now: Instant) -> bool {
        self.0
            .borrow()
            .run
            .is_some_and(|(_, at)| now.saturating_duration_since(at) <= GLIDE * 2)
    }

    pub(crate) fn toward(&self, key: u64, target: Size<Pixels>, cx: &App) -> Size<Pixels> {
        let now = cx.background_executor().now();
        let mut glide = self.0.borrow_mut();
        glide.retarget(key, now, cx);
        match glide.run {
            Some((from, at)) => {
                let progress =
                    crate::motion::Curve::new(GLIDE).progress(now.saturating_duration_since(at));
                if progress >= 1. {
                    glide.run = None;
                }
                lerp(from, target, progress, GlideAxes::Both)
            }
            None => target,
        }
    }

    pub(crate) fn painted_at(&self, painted: Size<Pixels>, window: &mut Window) {
        let mut glide = self.0.borrow_mut();
        glide.painted = Some(painted);
        if glide.run.is_some() {
            window.request_animation_frame();
        }
    }
}

impl Glide {
    fn retarget(&mut self, key: u64, now: Instant, cx: &App) {
        if self.key.is_some_and(|seen| seen != key)
            && let Some(painted) = self.painted
            && !cx.reduce_motion()
        {
            self.run = Some((painted, now));
            self.content = None;
        }
        self.key = Some(key);
        if cx.reduce_motion() {
            self.run = None;
        }
    }
}

pub(crate) fn size_key(size: Size<Pixels>) -> u64 {
    (u64::from(f32::from(size.width).to_bits()) << 32) | u64::from(f32::from(size.height).to_bits())
}

fn lerp(from: Size<Pixels>, to: Size<Pixels>, progress: f32, axes: GlideAxes) -> Size<Pixels> {
    let progress = progress.clamp(0., 1.);
    let glide = |from: Pixels, to: Pixels| from + (to - from) * progress;
    size(
        if axes == GlideAxes::Height {
            to.width
        } else {
            glide(from.width, to.width)
        },
        if axes == GlideAxes::Width {
            to.height
        } else {
            glide(from.height, to.height)
        },
    )
}

/// Content whose layout size glides from the size it was painted at to its
/// own new size, clipped to the glided size on the way.
///
/// Two clocks drive it. With [`SizeGlide::on_change`] it keeps its own: a
/// new content key starts a glide over [`GLIDE`], and the site says nothing
/// more. With [`SizeGlide::gliding`] its owner keeps one, for a glide that
/// must stay in step with other motion (a cross-fade): the owner starts it
/// with [`GlideState::begin`] and samples the progress each frame. Either
/// way, at rest or before the content was ever painted the element is the
/// content's own layout, a glide that starts during another starts where
/// that one had got to, and reduced motion takes the new size at once.
///
/// The content's new size is measured while it is painted, a frame behind,
/// so the frame its key changes shows the size it had.
pub(crate) struct SizeGlide {
    state: GlideState,
    axes: GlideAxes,
    key: Option<u64>,
    owner: Option<(Option<Size<Pixels>>, f32)>,
    child: AnyElement,
}

impl SizeGlide {
    pub(crate) fn new(state: &GlideState, child: impl IntoElement) -> Self {
        Self {
            state: state.clone(),
            axes: GlideAxes::Height,
            key: None,
            owner: None,
            child: child.into_any_element(),
        }
    }

    pub(crate) fn axes(mut self, axes: GlideAxes) -> Self {
        self.axes = axes;
        self
    }

    pub(crate) fn on_change(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }

    pub(crate) fn gliding(mut self, from: Option<Size<Pixels>>, progress: f32) -> Self {
        self.owner = Some((from, progress));
        self
    }

    fn glided(&self, cx: &App) -> Option<Size<Pixels>> {
        let now = cx.background_executor().now();
        let mut glide = self.state.0.borrow_mut();
        if let Some(key) = self.key {
            glide.retarget(key, now, cx);
        }
        let (from, progress) = match self.owner {
            Some((from, progress)) => (from?, progress),
            None => {
                let (from, at) = glide.run?;
                let progress =
                    crate::motion::Curve::new(GLIDE).progress(now.saturating_duration_since(at));
                if progress >= 1. && glide.content.is_some() {
                    glide.run = None;
                    return None;
                }
                (from, progress)
            }
        };
        if progress >= 1. {
            return None;
        }
        Some(lerp(
            from,
            glide.content.unwrap_or(from),
            progress,
            self.axes,
        ))
    }
}

pub(crate) enum GlideLayout {
    Plain,
    Clipped,
}

impl Element for SizeGlide {
    type RequestLayoutState = GlideLayout;
    type PrepaintState = ();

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
    ) -> (LayoutId, GlideLayout) {
        match self.glided(cx) {
            Some(glided) => {
                let mut style = Style::default();
                style.size.width = match self.axes {
                    GlideAxes::Height => relative(1.).into(),
                    GlideAxes::Width | GlideAxes::Both => glided.width.into(),
                };
                style.size.height = glided.height.into();
                style.flex_shrink = 0.;
                (window.request_layout(style, None, cx), GlideLayout::Clipped)
            }
            None => (self.child.request_layout(window, cx), GlideLayout::Plain),
        }
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut GlideLayout,
        window: &mut Window,
        cx: &mut App,
    ) {
        match layout {
            GlideLayout::Plain => {
                self.child.prepaint(window, cx);
            }
            GlideLayout::Clipped => {
                let width = match self.axes {
                    GlideAxes::Height => AvailableSpace::Definite(bounds.size.width),
                    GlideAxes::Width | GlideAxes::Both => AvailableSpace::MaxContent,
                };
                let content =
                    self.child
                        .layout_as_root(size(width, AvailableSpace::MinContent), window, cx);
                self.state.0.borrow_mut().content = Some(content);
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    self.child.prepaint_at(bounds.origin, window, cx);
                });
            }
        }
        self.state.painted_at(bounds.size, window);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut GlideLayout,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        match layout {
            GlideLayout::Plain => self.child.paint(window, cx),
            GlideLayout::Clipped => {
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    self.child.paint(window, cx);
                });
            }
        }
    }
}
