use crate::dsl::StyledUiExt as _;
use std::borrow::BorrowMut;

use gpui::{
    AnyElement, App, Axis, Bounds, Div, ElementId, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, Size, Stateful, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_base::motion::{Interpolate, PresenceSample, Transition, TransitionId, transition};

pub(crate) use gpui_base::motion::PresencePhase;
pub(crate) use scene::{Epoch, InScene, Scene};

pub(crate) mod drag_ghost;
pub(crate) mod expand;
pub(crate) mod faded;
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
pub(crate) use image_fade::{image_arrival, image_load};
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

    pub(crate) fn transition(&self) -> Transition {
        Transition::new(self.duration)
    }

    /// How far the curve has come `elapsed` after it started, from 0 to 1,
    /// for motion that keeps its own clock. Gap: gpui-base's `Transition`
    /// keeps its sampling to itself, so this samples its default easing
    /// (`ease_out_cubic`) over the duration with gpui-base's `Timing`.
    pub(crate) fn progress(&self, elapsed: std::time::Duration) -> f32 {
        gpui_base::motion::Timing::new(self.duration)
            .ease(gpui_base::motion::Easing::Custom(std::rc::Rc::new(
                gpui_base::animation::ease_out_cubic,
            )))
            .sample(elapsed)
            .directed_progress
    }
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

pub(crate) const LIFT: Pixels = px(6.);

pub(crate) fn appear(
    id: impl Into<TransitionId>,
    present: bool,
    window: &mut Window,
    cx: &mut App,
) -> PresenceSample {
    let id: ElementId = id.into().into();
    Clock::Element.appear(id, present, &Curve::STEP, window, cx)
}

pub(crate) fn lift(progress: f32) -> Pixels {
    LIFT * (1. - progress.clamp(0., 1.))
}

pub(crate) const KEYSTROKE: std::time::Duration = std::time::Duration::from_millis(120);

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Colour(pub(crate) gpui::Hsla);

impl gpui_base::motion::Interpolate for Colour {
    fn interpolate(&self, target: &Self, progress: f32) -> Self {
        Self(crate::theme::mix(self.0, target.0, progress))
    }
}

fn child_id(id: &ElementId, channel: impl Into<gpui::SharedString>) -> ElementId {
    ElementId::NamedChild(std::sync::Arc::new(id.clone()), channel.into())
}

#[derive(Clone, PartialEq)]
pub(crate) struct Shown<T> {
    id: ElementId,
    pub value: T,
    progress: f32,
    leaving: bool,
    measure: Option<Measure>,
}

pub(crate) type Measure = std::rc::Rc<std::cell::Cell<Option<Size<Pixels>>>>;

pub(crate) fn step<T: Interpolate + PartialEq + 'static>(
    id: impl Into<TransitionId>,
    target: T,
    window: &mut Window,
    cx: &mut App,
) -> T {
    transition(id, target, Transition::new(STEP), window, cx)
}

pub(crate) fn shown<T: Clone + PartialEq + 'static>(
    id: impl Into<ElementId>,
    value: Option<T>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Shown<T>> {
    Clock::Element.shown(id, value, &Curve::STEP, window, cx)
}

pub(crate) fn shown_if(
    id: impl Into<ElementId>,
    present: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<Shown<()>> {
    shown(id, present.then_some(()), window, cx)
}

pub(crate) fn fold_if<E: IntoElement>(
    id: impl Into<ElementId>,
    present: bool,
    window: &mut Window,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> E,
) -> Option<AnyElement> {
    shown_if(id, present, window, cx).map(|s| s.fold(build(window, cx)))
}

pub(crate) fn fold_opt<T: Clone + PartialEq + 'static, E: IntoElement>(
    id: impl Into<ElementId>,
    value: Option<T>,
    window: &mut Window,
    cx: &mut App,
    build: impl FnOnce(&T, &mut Window, &mut App) -> E,
) -> Option<AnyElement> {
    shown(id, value, window, cx).map(|s| {
        let value = s.value.clone();
        s.fold(build(&value, window, cx))
    })
}

pub(crate) fn fade_if<E: IntoElement>(
    id: impl Into<ElementId>,
    present: bool,
    window: &mut Window,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> E,
) -> Option<AnyElement> {
    shown_if(id, present, window, cx).map(|s| s.fade(build(window, cx)))
}

pub(crate) fn fade_opt<T: Clone + PartialEq + 'static, E: IntoElement>(
    id: impl Into<ElementId>,
    value: Option<T>,
    window: &mut Window,
    cx: &mut App,
    build: impl FnOnce(&T, &mut Window, &mut App) -> E,
) -> Option<AnyElement> {
    shown(id, value, window, cx).map(|s| {
        let value = s.value.clone();
        s.fade(build(&value, window, cx))
    })
}

pub(crate) fn sampled_fade_if<E: IntoElement>(
    id: impl Into<ElementId>,
    present: bool,
    build: impl FnOnce(&mut Window, &mut App) -> E + 'static,
) -> Sampled {
    let id = id.into();
    Sampled::new(move |window, cx| {
        fade_if(id, present, window, cx, build)
            .unwrap_or_else(|| div().absolute().into_any_element())
    })
}

pub(crate) fn sampled_fold_if<E: IntoElement>(
    id: impl Into<ElementId>,
    present: bool,
    build: impl FnOnce(&mut Window, &mut App) -> E + 'static,
) -> Sampled {
    let id = id.into();
    Sampled::new(move |window, cx| {
        fold_if(id, present, window, cx, build)
            .unwrap_or_else(|| div().absolute().into_any_element())
    })
}

pub(crate) fn sampled_cross_fade<T: Clone + PartialEq + 'static, E: IntoElement>(
    id: impl Into<ElementId>,
    value: T,
    mut build: impl FnMut(&T, &mut Window, &mut App) -> E + 'static,
) -> Sampled {
    let id = id.into();
    Sampled::new(move |window, cx| cross_fade(id, value, window, cx, &mut build))
}

pub(crate) fn cross_fade_text(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    cross_fade(id, text.into(), window, cx, |text, _, _| {
        crate::widgets::fade_text(text.clone()).into_any_element()
    })
}

impl<T> Shown<T> {
    pub(crate) fn progress(&self) -> f32 {
        self.progress
    }

    pub(crate) fn leaving(&self) -> bool {
        self.leaving
    }

    pub(crate) fn fold(&self, content: impl IntoElement) -> AnyElement {
        self.reveal("fold", Axis::Vertical, px(0.), content)
    }

    pub(crate) fn fold_across(&self, content: impl IntoElement) -> AnyElement {
        self.fold_across_gap(px(0.), content)
    }

    pub(crate) fn fold_across_gap(&self, gap: Pixels, content: impl IntoElement) -> AnyElement {
        self.reveal("fold-across", Axis::Horizontal, gap, content)
    }

    fn reveal(
        &self,
        channel: &'static str,
        axis: Axis,
        gap: Pixels,
        content: impl IntoElement,
    ) -> AnyElement {
        Reveal {
            id: child_id(&self.id, channel),
            progress: self.progress,
            leaving: self.leaving,
            measure: self.measure.clone(),
            axis,
            gap,
            content: Some(content.into_any_element()),
            child: None,
        }
        .into_any_element()
    }

    pub(crate) fn fold_share(&self, gap: Pixels, content: impl IntoElement) -> AnyElement {
        let progress = self.progress.clamp(0., 1.);
        self.frame(content)
            .flex()
            .flex_grow(progress)
            .flex_basis(px(0.))
            .flex_shrink_0()
            .when(progress < 1., |frame| {
                frame.clip_min().ml(-gap * (1. - progress))
            })
            .into_any_element()
    }

    pub(crate) fn fade(&self, content: impl IntoElement) -> AnyElement {
        self.frame(content)
            .flex_none()
            .top(lift(self.progress))
            .into_any_element()
    }

    fn frame(&self, content: impl IntoElement) -> Div {
        frame(self.progress, self.leaving, content)
    }
}

fn frame(progress: f32, leaving: bool, content: impl IntoElement) -> Div {
    div()
        .relative()
        .opacity(progress)
        .child(faded::faded(progress, content))
        .when(leaving, |frame| frame.child(div().fill_abs().occlude()))
}

pub(crate) fn fold(
    id: impl Into<ElementId>,
    progress: f32,
    content: impl IntoElement,
) -> AnyElement {
    Shown {
        id: id.into(),
        value: (),
        progress,
        leaving: false,
        measure: None,
    }
    .fold(content)
}

struct Reveal {
    id: ElementId,
    progress: f32,
    leaving: bool,
    measure: Option<Measure>,
    axis: Axis,
    gap: Pixels,
    content: Option<AnyElement>,
    child: Option<AnyElement>,
}

pub(crate) enum RevealLayout {
    Plain,
    Clipped,
}

impl gpui::Element for Reveal {
    crate::element_head!(RevealLayout, (), this => Some(this.id.clone()));

    fn request_layout(
        &mut self,
        global_id: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, RevealLayout) {
        let global_id = global_id.expect("Reveal has an id");
        let measured = window.with_element_state(global_id, |size: Option<Size<Pixels>>, _| {
            (size, size.unwrap_or_default())
        });
        let measured = self
            .measure
            .as_ref()
            .and_then(|measure| measure.get())
            .or(measured);
        let folded = |size: Size<Pixels>, progress: f32| {
            let mut style = gpui::Style::default();
            match self.axis {
                Axis::Vertical => {
                    style.size.width = gpui::relative(1.).into();
                    style.size.height = (size.height * progress.clamp(0., 1.)).into();
                    style.flex_shrink = 0.;
                }
                Axis::Horizontal => {
                    let progress = progress.clamp(0., 1.);
                    style.min_size.width = px(0.).into();
                    let width = size.width * progress;
                    let pull = self.gap * (1. - progress);
                    let lead = if pull > px(0.) {
                        (px(1.) - width).max(px(0.))
                    } else {
                        px(0.)
                    };
                    style.size.width = (width + lead).into();
                    style.size.height = size.height.into();
                    style.margin.left = (-(pull + lead)).into();
                }
            }
            style
        };
        let content = self.content.take().expect("a Reveal is laid out once");
        let child = self.child.insert(match self.axis {
            Axis::Horizontal if self.progress >= 1. && !self.leaving => content,
            Axis::Horizontal => frame(self.progress, self.leaving, content)
                .min_w_0()
                .into_any_element(),
            Axis::Vertical => frame(self.progress, self.leaving, content)
                .w_full()
                .into_any_element(),
        });
        match measured {
            Some(size) if self.progress < 1. => (
                window.request_layout(folded(size, self.progress), None, cx),
                RevealLayout::Clipped,
            ),
            None if self.progress <= 0. => (
                window.request_layout(folded(Size::default(), 0.), None, cx),
                RevealLayout::Clipped,
            ),
            _ => (child.request_layout(window, cx), RevealLayout::Plain),
        }
    }

    fn prepaint(
        &mut self,
        global_id: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<Pixels>,
        layout: &mut RevealLayout,
        window: &mut Window,
        cx: &mut App,
    ) {
        let global_id = global_id.expect("Reveal has an id");
        let child = self.child.as_mut().expect("laid out");
        let size = match layout {
            RevealLayout::Plain => {
                child.prepaint(window, cx);
                bounds.size
            }
            RevealLayout::Clipped => {
                let space = match self.axis {
                    Axis::Vertical => gpui::size(
                        gpui::AvailableSpace::Definite(bounds.size.width),
                        gpui::AvailableSpace::MinContent,
                    ),
                    Axis::Horizontal => gpui::size(
                        gpui::AvailableSpace::MaxContent,
                        gpui::AvailableSpace::MinContent,
                    ),
                };
                let size = child.layout_as_root(space, window, cx);
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    child.prepaint_at(bounds.origin, window, cx);
                });
                size
            }
        };
        let changed = window.with_element_state(global_id, |measured: Option<Size<Pixels>>, _| {
            (measured != Some(size), size)
        });
        let changed = match &self.measure {
            Some(measure) => measure.replace(Some(size)) != Some(size),
            None => changed,
        };
        if changed && matches!(layout, RevealLayout::Clipped) {
            window.request_animation_frame();
        }
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<Pixels>,
        layout: &mut RevealLayout,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let child = self.child.as_mut().expect("laid out");
        match layout {
            RevealLayout::Plain => child.paint(window, cx),
            RevealLayout::Clipped => {
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    child.paint(window, cx);
                });
            }
        }
    }
}

pub(crate) fn cross_fade<T: Clone + PartialEq + 'static, C: BorrowMut<App>, E: IntoElement>(
    id: impl Into<ElementId>,
    value: T,
    window: &mut Window,
    cx: &mut C,
    build: impl FnMut(&T, &mut Window, &mut C) -> E,
) -> AnyElement {
    Clock::Element.cross_fade(id, value, &Curve::STEP, window, cx, build)
}

pub(crate) fn cross_fade_part<T: Clone + PartialEq + 'static, C: BorrowMut<App>, E: IntoElement>(
    id: impl Into<ElementId>,
    value: T,
    window: &mut Window,
    cx: &mut C,
    build: impl FnMut(&T, &mut Window, &mut C) -> E,
) -> AnyElement {
    Clock::Element.cross_fade_part(id, value, &Curve::STEP, window, cx, build)
}

#[derive(Clone, Default)]
struct AtRest(std::rc::Rc<std::cell::RefCell<Vec<(u64, Pixels)>>>);

impl AtRest {
    fn noting(&self, region: Div, current: u64, index: usize, drawn: Vec<u64>) -> Div {
        let widths = self.0.clone();
        region.on_children_prepainted(move |bounds, _, _| {
            let mut widths = std::cell::RefCell::borrow_mut(&widths);
            widths.retain(|(key, _)| *key != current && drawn.contains(key));
            if let Some(bounds) = bounds.get(index) {
                widths.push((current, bounds.size.width));
            }
        })
    }

    fn leaving(&self, key: u64, layer: Stateful<Div>) -> Stateful<Div> {
        let width = self
            .0
            .borrow()
            .iter()
            .find_map(|(kept, width)| (*kept == key).then_some(*width));
        layer
            .absolute()
            .top_0()
            .left_0()
            .when_some(width, |layer, width| layer.w(width))
            .min_w_full()
    }
}

fn draw_change(
    id: ElementId,
    (current, generation): (AnyElement, u64),
    previous: Option<(AnyElement, u64)>,
    progress: f32,
    shield: bool,
    at_rest: &AtRest,
) -> AnyElement {
    let slot = |generation: u64| {
        ElementId::NamedChild(
            std::sync::Arc::new(id.clone()),
            generation.to_string().into(),
        )
    };
    let drawn = std::iter::once(generation)
        .chain(previous.as_ref().map(|(_, generation)| *generation))
        .collect();
    at_rest
        .noting(div(), generation, 0, drawn)
        .relative()
        .child(
            div()
                .id(slot(generation))
                .opacity(progress)
                .child(faded::faded(progress, current)),
        )
        .when_some(previous, |frame, (previous, generation)| {
            frame.child(
                at_rest
                    .leaving(generation, div().id(slot(generation)))
                    .opacity(1. - progress)
                    .child(faded::faded(1. - progress, previous))
                    .when(shield, |previous| {
                        previous.child(div().fill_abs().occlude())
                    }),
            )
        })
        .into_any_element()
}

pub(crate) struct CrossFade {
    id: ElementId,
    current: usize,
    opacity: Vec<f32>,
    fill: bool,
    span: bool,
    column: bool,
    staged: Option<usize>,
    keyboard: Option<gpui::FocusHandle>,
    at_rest: AtRest,
}

impl CrossFade {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        current: usize,
        count: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Clock::Element.layers(id, current, count, &Curve::STEP, window, cx)
    }

    pub(crate) fn binary(
        id: impl Into<ElementId>,
        second: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self::new(id, usize::from(second), 2, window, cx)
    }

    pub(crate) fn sampled(id: impl Into<ElementId>, current: usize, opacity: Vec<f32>) -> Self {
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
    crate::builders!(some => pub(crate) keyboard(gpui::FocusHandle));

    pub(crate) fn stage(mut self, layer: usize) -> Self {
        self.staged = Some(layer);
        self
    }

    pub(crate) fn shows(&self, layer: usize) -> bool {
        layer == self.current
            || self.staged == Some(layer)
            || self.opacity.get(layer).is_some_and(|opacity| *opacity > 0.)
    }

    pub(crate) fn render_pair<C: BorrowMut<App>>(
        self,
        window: &mut Window,
        cx: &mut C,
        first: impl FnOnce(&mut Window, &mut C) -> AnyElement,
        second: impl FnOnce(&mut Window, &mut C) -> AnyElement,
    ) -> Stateful<Div> {
        let mut layers = Vec::with_capacity(2);
        if self.shows(0) {
            layers.push((0, first(window, cx)));
        }
        if self.shows(1) {
            layers.push((1, second(window, cx)));
        }
        self.render(layers)
    }

    pub(crate) fn render(
        self,
        layers: impl IntoIterator<Item = (usize, AnyElement)>,
    ) -> Stateful<Div> {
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
                .noting(div(), self.current as u64, index, drawn),
            None => div(),
        };
        region
            .id(self.id.clone())
            .relative()
            .when(column, |region| region.flex().flex_col().min_h_0())
            .children(layers.into_iter().map(|(layer, content)| {
                let leaving = layer != self.current;
                div()
                    .id((self.id.clone(), format!("layer-{layer}")))
                    .opacity(self.opacity[layer])
                    .map(|el| {
                        if fill {
                            el.fill_abs()
                        } else if leaving && span {
                            el.absolute().top_0().left_0().right_0()
                        } else if leaving {
                            at_rest.leaving(layer as u64, el)
                        } else if column {
                            el.flex().flex_col().grow_min_h()
                        } else {
                            el
                        }
                    })
                    .child(faded::faded(self.opacity[layer], content))
                    .when(leaving, |el| {
                        el.child(shield().when_some(keyboard.clone(), |shield, focus| {
                            shield.on_any_mouse_down(move |_, window, cx| {
                                if !window.default_prevented() {
                                    window.focus(&focus, cx);
                                    window.prevent_default();
                                }
                            })
                        }))
                    })
            }))
    }
}

pub(crate) fn shield() -> Div {
    div()
        .fill_abs()
        .occlude()
        .on_scroll(|_, _, cx| cx.stop_propagation())
}

pub(crate) fn status_icon(
    id: impl Into<ElementId>,
    icon: crate::icon::IconName,
    color: gpui::Hsla,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    status_icon_sized(id, icon, color, None, window, cx)
}

pub(crate) fn status_icon_sized(
    id: impl Into<ElementId>,
    icon: crate::icon::IconName,
    color: gpui::Hsla,
    size: impl Into<Option<crate::sizing::Size>>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    use crate::icon::IconNamed as _;
    use crate::sizing::Sizable as _;
    let id = id.into();
    let size = size.into();
    let color = transition(
        child_id(&id, "color"),
        color,
        Curve::STEP.transition(),
        window,
        cx,
    );
    cross_fade_part(
        child_id(&id, "glyph"),
        icon.path(),
        window,
        cx,
        move |path, _, _| {
            crate::icon::Icon::empty()
                .path(path.clone())
                .text_color(color)
                .when_some(size, |icon, size| icon.with_size(size))
                .into_any_element()
        },
    )
}

#[derive(IntoElement)]
pub(crate) struct Sampled(Build);

type Build = Box<dyn FnOnce(&mut Window, &mut App) -> AnyElement>;

impl Sampled {
    pub(crate) fn new<E: IntoElement + 'static>(
        build: impl FnOnce(&mut Window, &mut App) -> E + 'static,
    ) -> Self {
        Self(Box::new(move |window, cx| {
            build(window, cx).into_any_element()
        }))
    }
}

impl gpui::RenderOnce for Sampled {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        (self.0)(window, cx)
    }
}

type WrapPrepaint = Box<
    dyn FnMut(
        Option<&gpui::GlobalElementId>,
        Bounds<Pixels>,
        &mut Option<AnyElement>,
        &mut Window,
        &mut App,
    ),
>;

pub(crate) fn wrap_prepaint(
    id: Option<ElementId>,
    child: AnyElement,
    on_prepaint: impl FnMut(
        Option<&gpui::GlobalElementId>,
        Bounds<Pixels>,
        &mut Option<AnyElement>,
        &mut Window,
        &mut App,
    ) + 'static,
) -> AnyElement {
    WrapElement {
        id,
        child: Some(child),
        on_prepaint: Box::new(on_prepaint),
        on_paint: None,
    }
    .into_any_element()
}

pub(crate) fn wrap_prepaint_paint(
    id: Option<ElementId>,
    child: AnyElement,
    on_prepaint: impl FnMut(
        Option<&gpui::GlobalElementId>,
        Bounds<Pixels>,
        &mut Option<AnyElement>,
        &mut Window,
        &mut App,
    ) + 'static,
    on_paint: impl FnMut(&mut AnyElement, &mut Window, &mut App) + 'static,
) -> AnyElement {
    WrapElement {
        id,
        child: Some(child),
        on_prepaint: Box::new(on_prepaint),
        on_paint: Some(Box::new(on_paint)),
    }
    .into_any_element()
}

type WrapPaint = Box<dyn FnMut(&mut AnyElement, &mut Window, &mut App)>;

struct WrapElement {
    id: Option<ElementId>,
    child: Option<AnyElement>,
    on_prepaint: WrapPrepaint,
    on_paint: Option<WrapPaint>,
}

impl gpui::Element for WrapElement {
    crate::element_head!((), (), this => this.id.clone());

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ()) {
        (
            self.child
                .as_mut()
                .expect("child present")
                .request_layout(window, cx),
            (),
        )
    }

    fn prepaint(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        (self.on_prepaint)(id, bounds, &mut self.child, window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(child) = &mut self.child else {
            return;
        };
        if let Some(paint) = &mut self.on_paint {
            paint(child, window, cx);
        } else {
            child.paint(window, cx);
        }
    }
}
