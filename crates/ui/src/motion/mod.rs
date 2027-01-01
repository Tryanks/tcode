use crate::ui_prelude::*;
use std::borrow::BorrowMut;

use crate::scene::{Axis, Block};
pub(crate) use fuju::Interpolate;
use fuju::Size;
pub(crate) use owned::{Spring, spring};
pub(crate) use scene::{Epoch, InScene, Scene};

pub(crate) mod drag_ghost;
pub(crate) mod expand;

pub(crate) mod focus_ring;
mod hover;
mod image_fade;
pub(crate) mod keyed;
mod list_flip;
mod list_hover;
pub(crate) mod list_rows;
mod list_scroll;
mod scene;
pub(crate) mod shared;
mod size_glide;

pub(crate) use hover::{blend, hold_hover_layer, hover_fill, hover_layer, hovered, pointer_hover};
pub(crate) use image_fade::{ImageLoad, image_arrival, image_load};
pub(crate) use keyed::{keyed, keyed_across};
pub(crate) use list_flip::ListFlip;
pub(crate) use list_hover::{HoverHold, ListHover};
pub(crate) use list_scroll::{ListScroll, ScrollTarget};
pub(crate) use size_glide::{GlideAxes, GlideState, SizeGlide, glide_keyed, size_key};
pub(crate) mod bounce;
#[cfg(all(preview_backend, any(target_os = "macos", target_os = "ios")))]
pub(crate) mod native_fade;
pub(crate) mod reflow;
pub(crate) use reflow::reflow;
pub(crate) mod owned;
pub(crate) mod resize_glide;
pub(crate) use owned::Clock;

#[derive(Clone, Copy)]
pub(crate) struct Curve {
    duration: std::time::Duration,
}

impl Curve {
    pub(crate) const STEP: Self = Self { duration: STEP };

    pub(crate) fn new(duration: std::time::Duration) -> Self {
        Self { duration }
    }

    pub(crate) fn duration(&self) -> std::time::Duration {
        self.duration
    }

    pub(crate) fn progress(&self, elapsed: std::time::Duration) -> f32 {
        if elapsed >= self.duration {
            return 1.;
        }
        fuju::Easing::EaseOut.sample(elapsed.as_secs_f32() / self.duration.as_secs_f32())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PresencePhase {
    Entering,
    Present,
    Exiting,
    Absent,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PresenceSample {
    pub phase: PresencePhase,
    pub progress: f32,
}

impl PresenceSample {
    pub(crate) fn should_render(&self) -> bool {
        self.phase != PresencePhase::Absent
    }
}

pub(crate) struct Presence {
    id: ViewKey,
    present: bool,
    curve: Curve,
}

impl Presence {
    pub(crate) fn new(id: impl Into<ViewKey>, present: bool) -> Self {
        Self {
            id: id.into(),
            present,
            curve: Curve::STEP,
        }
    }
    pub(crate) fn transition(self, curve: Curve) -> Self {
        Self { curve, ..self }
    }
    pub(crate) fn sample(self, w: &mut Surface, cx: &mut ClientUi) -> PresenceSample {
        Clock::Element.appear(self.id, self.present, &self.curve, w, cx)
    }
}

pub(crate) fn transition<T: Interpolate>(
    id: impl Into<ViewKey>,
    target: T,
    curve: Curve,
    w: &mut Surface,
    cx: &mut ClientUi,
) -> T {
    Clock::Element.transition(id, target, &curve, w, cx)
}

impl From<std::time::Duration> for Curve {
    fn from(duration: std::time::Duration) -> Self {
        Self::new(duration)
    }
}

impl From<&Curve> for Curve {
    fn from(curve: &Curve) -> Self {
        *curve
    }
}

pub(crate) const STEP: std::time::Duration = std::time::Duration::from_millis(200);

#[cfg(not(target_family = "wasm"))]
pub(crate) use std::time::Instant;

#[cfg(target_family = "wasm")]
pub(crate) use web_time::Instant;

pub(crate) const LIFT: f32 = 6.;

pub(crate) fn appear(
    id: impl Into<ViewKey>,
    present: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> PresenceSample {
    let id: ViewKey = id.into();
    Clock::Element.appear(id, present, &Curve::STEP, window, cx)
}

pub(crate) fn lift(progress: f32) -> f32 {
    LIFT * (1. - progress.clamp(0., 1.))
}

pub(crate) const KEYSTROKE: std::time::Duration = std::time::Duration::from_millis(120);

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Colour(pub(crate) fuju::Color);

impl crate::motion::Interpolate for Colour {
    fn interpolate(self, target: Self, progress: f32) -> Self {
        Self(crate::theme::mix(self.0, target.0, progress))
    }
}

fn child_id(id: &ViewKey, channel: impl Into<smol_str::SmolStr>) -> ViewKey {
    ViewKey::Child(std::sync::Arc::new(id.clone()), channel.into())
}

#[derive(Clone, PartialEq)]
pub(crate) struct Shown<T> {
    id: ViewKey,
    pub value: T,
    progress: f32,
    leaving: bool,
}

pub(crate) fn step<T: Interpolate + PartialEq + 'static>(
    id: impl Into<ViewKey>,
    target: T,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> T {
    transition(id, target, Curve::new(STEP), window, cx)
}

pub(crate) fn shown<T: Clone + PartialEq + 'static>(
    id: impl Into<ViewKey>,
    value: Option<T>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Option<Shown<T>> {
    Clock::Element.shown(id, value, &Curve::STEP, window, cx)
}

pub(crate) fn shown_if(
    id: impl Into<ViewKey>,
    present: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Option<Shown<()>> {
    shown(id, present.then_some(()), window, cx)
}

pub(crate) fn fold_if<E: IntoWidget>(
    id: impl Into<ViewKey>,
    present: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
    build: impl FnOnce(&mut Surface, &mut ClientUi) -> E,
) -> Option<Widget> {
    shown_if(id, present, window, cx).map(|s| s.fold(build(window, cx)))
}

pub(crate) fn fold_opt<T: Clone + PartialEq + 'static, E: IntoWidget>(
    id: impl Into<ViewKey>,
    value: Option<T>,
    window: &mut Surface,
    cx: &mut ClientUi,
    build: impl FnOnce(&T, &mut Surface, &mut ClientUi) -> E,
) -> Option<Widget> {
    shown(id, value, window, cx).map(|s| {
        let value = s.value.clone();
        s.fold(build(&value, window, cx))
    })
}

pub(crate) fn fade_if<E: IntoWidget>(
    id: impl Into<ViewKey>,
    present: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
    build: impl FnOnce(&mut Surface, &mut ClientUi) -> E,
) -> Option<Widget> {
    shown_if(id, present, window, cx).map(|s| s.fade(build(window, cx)))
}

pub(crate) fn fade_opt<T: Clone + PartialEq + 'static, E: IntoWidget>(
    id: impl Into<ViewKey>,
    value: Option<T>,
    window: &mut Surface,
    cx: &mut ClientUi,
    build: impl FnOnce(&T, &mut Surface, &mut ClientUi) -> E,
) -> Option<Widget> {
    shown(id, value, window, cx).map(|s| {
        let value = s.value.clone();
        s.fade(build(&value, window, cx))
    })
}

pub(crate) fn sampled_fade_if<E: IntoWidget>(
    id: impl Into<ViewKey>,
    present: bool,
    build: impl FnOnce(&mut Surface, &mut ClientUi) -> E + 'static,
) -> Sampled {
    let id = id.into();
    Sampled::new(move |window, cx| {
        fade_if(id, present, window, cx, build).unwrap_or_else(|| block().absolute().widget())
    })
}

pub(crate) fn sampled_fold_if<E: IntoWidget>(
    id: impl Into<ViewKey>,
    present: bool,
    build: impl FnOnce(&mut Surface, &mut ClientUi) -> E + 'static,
) -> Sampled {
    let id = id.into();
    Sampled::new(move |window, cx| {
        fold_if(id, present, window, cx, build).unwrap_or_else(|| block().absolute().widget())
    })
}

pub(crate) fn sampled_cross_fade<T: Clone + PartialEq + 'static, E: IntoWidget>(
    id: impl Into<ViewKey>,
    value: T,
    mut build: impl FnMut(&T, &mut Surface, &mut ClientUi) -> E + 'static,
) -> Sampled {
    let id = id.into();
    Sampled::new(move |window, cx| cross_fade(id, value, window, cx, &mut build))
}

pub(crate) fn cross_fade_text(
    id: impl Into<ViewKey>,
    text: impl Into<SmolStr>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    cross_fade(id, text.into(), window, cx, |text, _, _| {
        fade_text(text.clone()).widget()
    })
}

impl<T> Shown<T> {
    pub(crate) fn progress(&self) -> f32 {
        self.progress
    }

    pub(crate) fn leaving(&self) -> bool {
        self.leaving
    }

    pub(crate) fn fold(&self, content: impl IntoWidget) -> Widget {
        self.fold_part("fold", content)
    }

    pub(crate) fn fold_part(&self, key: &'static str, content: impl IntoWidget) -> Widget {
        self.reveal(key, Axis::Vertical, 0., content)
    }

    pub(crate) fn fold_across(&self, content: impl IntoWidget) -> Widget {
        self.fold_across_gap(0., content)
    }

    pub(crate) fn fold_across_gap(&self, gap: f32, content: impl IntoWidget) -> Widget {
        self.reveal("fold-across", Axis::Horizontal, gap, content)
    }

    fn reveal(
        &self,
        channel: &'static str,
        axis: Axis,
        gap: f32,
        content: impl IntoWidget,
    ) -> Widget {
        let progress = self.progress.clamp(0., 1.);
        block()
            .id(child_id(&self.id, channel))
            .when(axis == Axis::Vertical, |this| this.fill_width().fixed())
            .when(axis == Axis::Horizontal, |this| {
                this.min_width(0.).margin_left(-gap * (1. - progress))
            })
            .when(progress < 1., |this| this.clip())
            .opacity(progress)
            .when(self.leaving, |this| {
                this.pointer_events(fuju::PointerEvents::None)
            })
            .layout_children(Reveal { progress, axis })
            .child(content)
            .widget()
    }

    pub(crate) fn fold_share(&self, gap: f32, content: impl IntoWidget) -> Widget {
        let progress = self.progress.clamp(0., 1.);
        self.frame(content)
            .horizontal()
            .flex_grow(progress)
            .basis(0.)
            .flex_shrink(0.)
            .when(progress < 1., |frame| {
                frame.clip_min().margin_left(-gap * (1. - progress))
            })
            .widget()
    }

    pub(crate) fn fade(&self, content: impl IntoWidget) -> Widget {
        self.frame(content)
            .fixed()
            .top(lift(self.progress))
            .widget()
    }

    fn frame(&self, content: impl IntoWidget) -> Block {
        frame(self.progress, self.leaving, content)
    }
}

fn frame(progress: f32, leaving: bool, content: impl IntoWidget) -> Block {
    kids!(block()

        .opacity(progress), content, if leaving => block().fill_abs().intercept_pointer())
}

pub(crate) fn fold(id: impl Into<ViewKey>, progress: f32, content: impl IntoWidget) -> Widget {
    Shown {
        id: id.into(),
        value: (),
        progress,
        leaving: false,
    }
    .fold(content)
}

struct Reveal {
    progress: f32,
    axis: Axis,
}

impl fuju::Element for Reveal {
    fn layout(&mut self, limits: fuju::Limits, children: &mut fuju::LayoutChildren) -> Size {
        let vertical = self.axis == Axis::Vertical;
        let mut child_limits = fuju::Limits::loose(limits.max);
        if vertical {
            child_limits.min.width = limits.min.width;
            child_limits.max.height = f32::INFINITY;
        } else {
            child_limits.max.width = f32::INFINITY;
        }
        let mut size = Size::default();
        for i in 0..children.len() {
            let measured = children.measure(i, child_limits);
            children.place(i, measured.into());
            size.width = size.width.max(measured.width);
            size.height = size.height.max(measured.height);
        }
        if vertical {
            size.height *= self.progress;
        } else {
            size.width *= self.progress;
        }
        limits.constrain(size)
    }
}

pub(crate) fn cross_fade<T: Clone + PartialEq + 'static, C: BorrowMut<ClientUi>, E: IntoWidget>(
    id: impl Into<ViewKey>,
    value: T,
    window: &mut Surface,
    cx: &mut C,
    build: impl FnMut(&T, &mut Surface, &mut C) -> E,
) -> Widget {
    Clock::Element.cross_fade(id, value, &Curve::STEP, window, cx, build)
}

pub(crate) fn cross_fade_part<
    T: Clone + PartialEq + 'static,
    C: BorrowMut<ClientUi>,
    E: IntoWidget,
>(
    id: impl Into<ViewKey>,
    value: T,
    window: &mut Surface,
    cx: &mut C,
    build: impl FnMut(&T, &mut Surface, &mut C) -> E,
) -> Widget {
    Clock::Element.cross_fade_part(id, value, &Curve::STEP, window, cx, build)
}

#[derive(Clone, Default)]
struct AtRest(std::rc::Rc<std::cell::RefCell<Vec<(u64, f32)>>>);

impl AtRest {
    fn noting(&self, region: Block, current: u64, index: usize, drawn: Vec<u64>) -> Block {
        let widths = self.0.clone();
        region.on_children_layout(move |bounds, _, _| {
            let mut widths = std::cell::RefCell::borrow_mut(&widths);
            widths.retain(|(key, _)| *key != current && drawn.contains(key));
            if let Some(bounds) = bounds.get(index) {
                widths.push((current, bounds.width));
            }
        })
    }

    fn leaving(&self, key: u64, layer: Block) -> Block {
        let width = self
            .0
            .borrow()
            .iter()
            .find_map(|(kept, width)| (*kept == key).then_some(*width));
        layer
            .absolute()
            .top(0.0)
            .left(0.0)
            .when_some(width, |layer, width| layer.width(width))
            .min_width(crate::scene::fraction(1.))
    }
}

fn draw_change(
    id: ViewKey,
    (current, generation): (Widget, u64),
    previous: Option<(Widget, u64)>,
    progress: f32,
    shield: bool,
    at_rest: &AtRest,
) -> Widget {
    let slot = |generation: u64| {
        ViewKey::Child(
            std::sync::Arc::new(id.clone()),
            generation.to_string().into(),
        )
    };
    let drawn = std::iter::once(generation)
        .chain(previous.as_ref().map(|(_, generation)| *generation))
        .collect();
    at_rest
        .noting(block(), generation, 0, drawn)
        .child(
            block()
                .id(slot(generation))
                .opacity(progress)
                .child(current),
        )
        .when_some(previous, |frame, (previous, generation)| {
            frame.child(kids!(at_rest
                    .leaving(generation, block().id(slot(generation)))
                    .opacity(1. - progress), previous, if shield => block().fill_abs().intercept_pointer()))
        })
        .widget()
}

pub(crate) struct CrossFade {
    id: ViewKey,
    current: usize,
    opacity: Vec<f32>,
    fill: bool,
    span: bool,
    column: bool,
    staged: Option<usize>,
    keyboard: Option<crate::session::Focus>,
    at_rest: AtRest,
}

impl CrossFade {
    pub(crate) fn new(
        id: impl Into<ViewKey>,
        current: usize,
        count: usize,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Self {
        Clock::Element.layers(id, current, count, &Curve::STEP, window, cx)
    }

    pub(crate) fn binary(
        id: impl Into<ViewKey>,
        second: bool,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Self {
        Self::new(id, usize::from(second), 2, window, cx)
    }

    pub(crate) fn sampled(id: impl Into<ViewKey>, current: usize, opacity: Vec<f32>) -> Self {
        Self {
            id: id.into(),
            current,
            opacity,
            fill: false,
            span: false,
            column: false,
            staged: None,
            keyboard: None,
            at_rest: AtRest::default(),
        }
    }

    fn at_rest(mut self, at_rest: AtRest) -> Self {
        self.at_rest = at_rest;
        self
    }

    crate::builders!(flag => pub(crate) fill, pub(crate) span, pub(crate) column);
    crate::builders!(some => pub(crate) keyboard(crate::session::Focus));

    pub(crate) fn stage(mut self, layer: usize) -> Self {
        self.staged = Some(layer);
        self
    }

    pub(crate) fn shows(&self, layer: usize) -> bool {
        layer == self.current
            || self.staged == Some(layer)
            || self.opacity.get(layer).is_some_and(|opacity| *opacity > 0.)
    }

    pub(crate) fn render_pair<C: BorrowMut<ClientUi>>(
        self,
        window: &mut Surface,
        cx: &mut C,
        first: impl FnOnce(&mut Surface, &mut C) -> Widget,
        second: impl FnOnce(&mut Surface, &mut C) -> Widget,
    ) -> Block {
        let mut layers = Vec::with_capacity(2);
        if self.shows(0) {
            layers.push((0, first(window, cx)));
        }
        if self.shows(1) {
            layers.push((1, second(window, cx)));
        }
        self.render(layers)
    }

    pub(crate) fn render(self, layers: impl IntoIterator<Item = (usize, Widget)>) -> Block {
        let mut layers: Vec<_> = layers
            .into_iter()
            .filter(|(layer, _)| self.shows(*layer))
            .collect();
        layers.sort_by_key(|(layer, _)| *layer == self.current);
        let (fill, span, column) = (self.fill, self.span, self.column);
        let keyboard = self.keyboard.clone();
        let at_rest = self.at_rest.clone();
        let current = layers.iter().position(|(layer, _)| *layer == self.current);
        let drawn = layers.iter().map(|(layer, _)| *layer as u64).collect();
        let region = match current {
            Some(index) => self
                .at_rest
                .noting(block(), self.current as u64, index, drawn),
            None => block(),
        };
        region
            .id(self.id.clone())
            .when(column, |region| region.vertical().min_height(0.0))
            .children(layers.into_iter().map(|(layer, content)| {
                let leaving = layer != self.current;
                kids!(block()
                .id((self.id.clone(), format!("layer-{layer}")))
                .opacity(self.opacity[layer])
                .map_view(|el| {
                    if fill {
                        el.fill_abs()
                    } else if leaving && span {
                        el.absolute().top(0.0).left(0.0).right(0.0)
                    } else if leaving {
                        at_rest.leaving(layer as u64, el)
                    } else if column {
                        el.vertical().grow_min_h()
                    } else {
                        el
                    }
                }), content, if leaving => shield().when_some(keyboard.clone(), |shield, focus| {
                        shield.on_any_press(move |_, window, cx| {
                            if !window.prevent {
                                window.focus(&focus, cx);
                                window.prevent_default();
                            }
                        })
                    }))
            }))
    }
}

pub(crate) fn shield() -> Block {
    block()
        .fill_abs()
        .on_wheel(|_, _, cx| cx.stop_propagation())
}

pub(crate) fn status_icon(
    id: impl Into<ViewKey>,
    icon: crate::icon::IconName,
    color: fuju::Color,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    status_icon_sized(id, icon, color, None, window, cx)
}

pub(crate) fn status_icon_sized(
    id: impl Into<ViewKey>,
    icon: crate::icon::IconName,
    color: fuju::Color,
    size: impl Into<Option<crate::sizing::Size>>,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    use crate::icon::IconNamed as _;
    use crate::sizing::Sizable as _;
    let id = id.into();
    let size = size.into();
    let color = transition(child_id(&id, "color"), color, Curve::STEP, window, cx);
    cross_fade_part(
        child_id(&id, "glyph"),
        icon.path(),
        window,
        cx,
        move |path, _, _| {
            crate::icon::Icon::empty()
                .path(path.clone())
                .ink(color)
                .when_some(size, |icon, size| icon.with_size(size))
                .widget()
        },
    )
}

pub(crate) struct Sampled(Build);

type Build = Box<dyn FnOnce(&mut Surface, &mut ClientUi) -> Widget>;

impl Sampled {
    pub(crate) fn new<E: IntoWidget + 'static>(
        build: impl FnOnce(&mut Surface, &mut ClientUi) -> E + 'static,
    ) -> Self {
        Self(Box::new(move |window, cx| build(window, cx).widget()))
    }
}

impl crate::scene::Control for Sampled {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        (self.0)(window, cx)
    }
}
