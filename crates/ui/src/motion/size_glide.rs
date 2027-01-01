use crate::motion::STEP;
use crate::ui_prelude::*;
use std::{cell::RefCell, rc::Rc};

use crate::motion::Instant;

use fuju::{Element, LayoutChildren, Limits, Size};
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
    painted: Option<Size>,

    key: Option<u64>,
    run: Option<(Size, Instant)>,
}

impl GlideState {
    pub(crate) fn keyed(id: impl Into<ViewKey>, window: &mut Surface, cx: &mut ClientUi) -> Self {
        window
            .local(id.into(), cx, |_, _| GlideState::default())
            .read(cx)
            .clone()
    }

    pub(crate) fn begin(&self) -> Option<Size> {
        let glide = self.0.borrow_mut();

        glide.painted
    }

    pub(crate) fn painted(&self) -> bool {
        self.0.borrow().painted.is_some()
    }

    pub(crate) fn moving(&self, now: Instant) -> bool {
        self.0
            .borrow()
            .run
            .is_some_and(|(_, at)| now.saturating_duration_since(at) <= STEP * 2)
    }

    pub(crate) fn start(&self, key: u64, cx: &ClientUi) -> Option<(Size, f32)> {
        let now = cx.clock().now();
        let mut glide = self.0.borrow_mut();
        glide.retarget(key, now, cx);
        let (from, at) = glide.run?;
        let progress = crate::motion::Curve::STEP.progress(now.saturating_duration_since(at));
        if progress >= 1. {
            glide.run = None;
            return None;
        }
        Some((from, progress))
    }

    pub(crate) fn toward(&self, key: u64, target: Size, cx: &ClientUi) -> Size {
        self.start(key, cx)
            .map_or(target, |(from, p)| lerp(from, target, p, GlideAxes::Both))
    }

    pub(crate) fn painted_at(&self, painted: Size, window: &mut Surface) {
        let mut glide = self.0.borrow_mut();
        glide.painted = Some(painted);
        if glide.run.is_some() {
            window.request_animation_frame();
        }
    }
}

impl Glide {
    fn retarget(&mut self, key: u64, now: Instant, cx: &ClientUi) {
        if self.key.is_some_and(|seen| seen != key)
            && let Some(painted) = self.painted
            && !cx.reduce_motion()
        {
            self.run = Some((painted, now));
        }
        self.key = Some(key);
        if cx.reduce_motion() {
            self.run = None;
        }
    }
}

pub(crate) fn size_key(size: Size) -> u64 {
    (u64::from(f32::from(size.width).to_bits()) << 32) | u64::from(f32::from(size.height).to_bits())
}

fn lerp(from: Size, to: Size, progress: f32, axes: GlideAxes) -> Size {
    let progress = progress.clamp(0., 1.);
    let glide = |from: f32, to: f32| from + (to - from) * progress;
    fuju::Size::new(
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

pub(crate) fn glide_keyed(
    id: impl Into<ViewKey>,
    change: u64,
    child: impl IntoWidget,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> SizeGlide {
    SizeGlide::new(&GlideState::keyed(id, window, cx), child).on_change(change)
}

pub(crate) struct SizeGlide {
    state: GlideState,
    axes: GlideAxes,
    key: Option<u64>,
    owner: Option<(Option<Size>, f32)>,
    child: Widget,
}

impl SizeGlide {
    pub(crate) fn new(state: &GlideState, child: impl IntoWidget) -> Self {
        Self {
            state: state.clone(),
            axes: GlideAxes::Height,
            key: None,
            owner: None,
            child: child.widget(),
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

    pub(crate) fn gliding(mut self, from: Option<Size>, progress: f32) -> Self {
        self.owner = Some((from, progress));
        self
    }

    fn run(&self, cx: &ClientUi) -> Option<(Size, f32)> {
        let now = cx.clock().now();
        let mut glide = self.state.0.borrow_mut();
        if let Some(key) = self.key {
            glide.retarget(key, now, cx);
        }
        if let Some((from, progress)) = self.owner {
            return (progress < 1.).then_some((from?, progress));
        }
        let (from, at) = glide.run?;
        let progress = crate::motion::Curve::STEP.progress(now.saturating_duration_since(at));
        if progress >= 1. {
            glide.run = None;
            return None;
        }
        Some((from, progress))
    }
}

impl crate::scene::Control for SizeGlide {
    fn compose(self, _: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let run = self.run(cx);
        let axes = self.axes;
        let state = self.state;
        block()
            .when(axes == GlideAxes::Height, |this| this.fill_width().fixed())
            .when(run.is_some(), |this| this.clip())
            .layout_children(Resize { run, axes })
            .child(self.child)
            .widget()
            .positioned(move |at, window, _| state.painted_at(at.bounds().size(), window))
    }
}

struct Resize {
    run: Option<(Size, f32)>,
    axes: GlideAxes,
}

impl Element for Resize {
    fn layout(&mut self, limits: Limits, children: &mut LayoutChildren) -> Size {
        let mut content = Size::default();
        let mut child_limits = Limits::loose(Size::new(f32::INFINITY, f32::INFINITY));
        if self.axes == GlideAxes::Height {
            child_limits.min.width = limits.min.width;
            child_limits.max.width = limits.max.width;
        } else if self.axes == GlideAxes::Width {
            child_limits.min.height = limits.min.height;
            child_limits.max.height = limits.max.height;
        }
        for i in 0..children.len() {
            let size = children.measure(i, child_limits);
            children.place(i, size.into());
            content.width = content.width.max(size.width);
            content.height = content.height.max(size.height);
        }
        limits.constrain(
            self.run
                .map_or(content, |(from, p)| lerp(from, content, p, self.axes)),
        )
    }
}
