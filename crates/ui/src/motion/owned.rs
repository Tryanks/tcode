use crate::motion::Instant;
use crate::motion::{Interpolate, PresencePhase, PresenceSample};
use crate::ui_prelude::*;
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use super::{CrossFade, Curve, Shown, child_id};

#[derive(Clone, Copy)]
pub(crate) enum Clock<'a> {
    Element,
    Owned(&'a Owned),
}

impl<'a> From<&'a Owned> for Clock<'a> {
    fn from(owned: &'a Owned) -> Self {
        Self::Owned(owned)
    }
}

impl<'a> From<Option<&'a Owned>> for Clock<'a> {
    fn from(owned: Option<&'a Owned>) -> Self {
        owned.map_or(Self::Element, Self::Owned)
    }
}

impl Clock<'_> {
    pub(crate) fn glide<T>(
        self,
        id: impl Into<ViewKey>,
        target: T,
        curve: &Curve,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> (T, bool)
    where
        T: Interpolate + PartialEq + 'static,
    {
        match self {
            Self::Element => {
                window
                    .remember::<Owned>(id)
                    .glide("value".into(), target, curve, window, cx)
            }
            Self::Owned(owned) => owned.glide(owned.key(id), target, curve, window, cx),
        }
    }

    pub(crate) fn transition<T>(
        self,
        id: impl Into<ViewKey>,
        target: T,
        curve: &Curve,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> T
    where
        T: Interpolate + PartialEq + 'static,
    {
        self.glide(id, target, curve, window, cx).0
    }

    pub(crate) fn appear(
        self,
        id: impl Into<ViewKey>,
        present: bool,
        curve: &Curve,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> PresenceSample {
        match self {
            Self::Element => window
                .remember::<Owned>(id)
                .clock()
                .appear("present", present, curve, window, cx),
            Self::Owned(owned) => {
                let key = owned.key(id);
                owned.seed(key.clone(), 0f32, cx.clock().now());
                let target = if present { 1f32 } else { 0. };
                let (progress, settled) = owned.glide(key, target, curve, window, cx);
                let phase = match (present, settled) {
                    (true, true) => PresencePhase::Present,
                    (true, false) => PresencePhase::Entering,
                    (false, false) => PresencePhase::Exiting,
                    (false, true) => PresencePhase::Absent,
                };
                PresenceSample { phase, progress }
            }
        }
    }

    pub(crate) fn keep<T: Clone + Default + 'static>(
        self,
        id: impl Into<ViewKey>,
        window: &mut Surface,
        _: &mut ClientUi,
    ) -> T {
        match self {
            Self::Element => window.remember(id),
            Self::Owned(owned) => owned.kept(owned.key(id)),
        }
    }

    pub(crate) fn follow(
        self,
        id: impl Into<ViewKey>,
        target: f32,
        response: Duration,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> f32 {
        match self {
            Self::Element => crate::motion::spring(
                id.into(),
                target,
                crate::motion::Spring::new(response).with_epsilon(FOLLOW_EPSILON),
                window,
                cx,
            ),
            Self::Owned(owned) => owned.follow(
                owned.key(id),
                target,
                Spring::new(response).with_epsilon(FOLLOW_EPSILON),
                window,
                cx,
            ),
        }
    }

    pub(crate) fn shown<T: Clone + PartialEq + 'static>(
        self,
        id: impl Into<ViewKey>,
        value: Option<T>,
        curve: &Curve,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Option<Shown<T>> {
        let id = id.into();
        let target = if value.is_some() { 1f32 } else { 0. };
        let progress = self.transition(child_id(&id, "shown"), target, curve, window, cx);
        let kept: Rc<RefCell<Option<T>>> = self.keep(child_id(&id, "shown-value"), window, cx);
        let mut kept = kept.borrow_mut();
        let (value, leaving) = match value {
            Some(value) => {
                if kept.as_ref() != Some(&value) {
                    *kept = Some(value.clone());
                }
                (value, false)
            }
            None if progress > 0. => (kept.clone()?, true),
            None => {
                *kept = None;
                return None;
            }
        };
        Some(Shown {
            id,
            value,
            progress,
            leaving,
        })
    }

    pub(crate) fn entered<T: PartialEq + 'static>(
        self,
        id: impl Into<ViewKey>,
        value: T,
        curve: &Curve,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> f32 {
        let id = id.into();
        let kept: Rc<RefCell<Option<(T, u64)>>> =
            self.keep(child_id(&id, "entered-value"), window, cx);
        let (generation, changed) = {
            let mut kept = kept.borrow_mut();
            match &mut *kept {
                Some((held, generation)) if *held != value => {
                    *held = value;
                    *generation += 1;
                    (*generation, true)
                }
                Some((_, generation)) => (*generation, false),
                None => {
                    *kept = Some((value, 0));
                    (0, false)
                }
            }
        };
        let clock = |generation: u64| child_id(&id, format!("entered-{generation}"));
        if changed {
            if let Self::Owned(owned) = self {
                owned.forget_exact(owned.key(clock(generation - 1)));
            }
            self.transition(clock(generation), 0f32, curve, window, cx);
        }
        self.transition(clock(generation), 1f32, curve, window, cx)
    }

    pub(crate) fn layers(
        self,
        id: impl Into<ViewKey>,
        current: usize,
        count: usize,
        curve: &Curve,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> CrossFade {
        let id = id.into();
        let opacity = (0..count)
            .map(|layer| {
                let target = if layer == current { 1. } else { 0. };
                self.transition(
                    child_id(&id, format!("layer-{layer}")),
                    target,
                    curve,
                    window,
                    cx,
                )
            })
            .collect();
        let at_rest = self.keep(child_id(&id, "at-rest"), window, cx);
        CrossFade::sampled(id, current, opacity).at_rest(at_rest)
    }

    pub(crate) fn cross_fade<
        T: Clone + PartialEq + 'static,
        C: std::borrow::BorrowMut<ClientUi>,
        E: IntoWidget,
    >(
        self,
        id: impl Into<ViewKey>,
        value: T,
        curve: &Curve,
        window: &mut Surface,
        cx: &mut C,
        build: impl FnMut(&T, &mut Surface, &mut C) -> E,
    ) -> Widget {
        self.swap(id.into(), value, true, curve, window, cx, build)
    }

    pub(crate) fn cross_fade_part<
        T: Clone + PartialEq + 'static,
        C: std::borrow::BorrowMut<ClientUi>,
        E: IntoWidget,
    >(
        self,
        id: impl Into<ViewKey>,
        value: T,
        curve: &Curve,
        window: &mut Surface,
        cx: &mut C,
        build: impl FnMut(&T, &mut Surface, &mut C) -> E,
    ) -> Widget {
        self.swap(id.into(), value, false, curve, window, cx, build)
    }

    #[allow(clippy::too_many_arguments)]
    fn swap<T: Clone + PartialEq + 'static, C: std::borrow::BorrowMut<ClientUi>, E: IntoWidget>(
        self,
        id: ViewKey,
        value: T,
        shield: bool,
        curve: &Curve,
        window: &mut Surface,
        cx: &mut C,
        mut build: impl FnMut(&T, &mut Surface, &mut C) -> E,
    ) -> Widget {
        let app: &mut ClientUi = std::borrow::BorrowMut::borrow_mut(cx);
        let state: Rc<RefCell<Option<Change<T>>>> =
            self.keep(child_id(&id, "cross-fade"), window, app);
        let at_rest: super::AtRest = self.keep(child_id(&id, "cross-fade-at-rest"), window, app);
        let generation = {
            let mut state = state.borrow_mut();
            let change = state.get_or_insert_with(|| Change {
                current: value.clone(),
                generation: 0,
                previous: None,
            });
            if change.current != value {
                let current = std::mem::replace(&mut change.current, value);
                change.previous = Some((current, change.generation));
                change.generation += 1;
            }
            change.generation
        };
        let progress = self.entered(
            child_id(&id, "cross-fade-in"),
            generation,
            curve,
            window,
            app,
        );
        let (current, previous) = {
            let mut state = state.borrow_mut();
            let change = state.as_mut().expect("kept above");
            if progress >= 1. {
                change.previous = None;
            }
            (change.current.clone(), change.previous.clone())
        };
        let current = build(&current, window, cx).widget();
        let previous =
            previous.map(|(value, generation)| (build(&value, window, cx).widget(), generation));
        super::draw_change(
            id,
            (current, generation),
            previous,
            progress,
            shield,
            &at_rest,
        )
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SpringState {
    pub position: f32,
    pub velocity: f32,
}

impl SpringState {
    pub(crate) fn advance(self, target: f32, response: Duration, elapsed: f32) -> Self {
        if response.is_zero() {
            return Self {
                position: target,
                velocity: 0.,
            };
        }
        let frequency = std::f32::consts::TAU / response.as_secs_f32();
        let decay = (-elapsed * frequency).exp();
        let displacement = self.position - target;
        let c = self.velocity + frequency * displacement;
        Self {
            position: target + (displacement + c * elapsed) * decay,
            velocity: (self.velocity - frequency * c * elapsed) * decay,
        }
    }
    pub(crate) fn settled(self, target: f32, epsilon: f32) -> bool {
        (self.position - target).abs() <= epsilon && self.velocity.abs() <= epsilon
    }
}

pub(crate) struct Spring {
    response: Duration,
    epsilon: f32,
    travel: bool,
}

impl Spring {
    pub(crate) fn new(response: Duration) -> Self {
        Self {
            response,
            epsilon: 0.001,
            travel: true,
        }
    }
    pub(crate) fn with_epsilon(self, epsilon: f32) -> Self {
        Self { epsilon, ..self }
    }
    pub(crate) fn with_travel(self, travel: bool) -> Self {
        Self { travel, ..self }
    }
}

pub(crate) fn spring(
    id: impl Into<ViewKey>,
    target: f32,
    spring: Spring,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> f32 {
    window
        .remember::<Owned>(id)
        .follow("spring".into(), target, spring, window, cx)
}

const FOLLOW_EPSILON: f32 = 0.25;

struct Change<T> {
    current: T,
    generation: u64,
    previous: Option<(T, u64)>,
}

#[derive(Clone, Default)]
pub(crate) struct Owned {
    values: Rc<RefCell<HashMap<SmolStr, Entry>>>,
    prefix: SmolStr,
    scene: super::InScene,
}

struct Entry {
    value: Box<dyn Any>,
    seen: bool,
}

struct Follow {
    position: f32,
    velocity: f32,
    target: f32,
    updated_at: Instant,
}

struct Glide<T> {
    from: T,
    target: T,
    started_at: Instant,
    duration: Duration,
    share: f32,
}

impl Owned {
    pub(crate) fn in_scene(epoch: &super::Epoch) -> Self {
        Self {
            scene: super::InScene::new(epoch),
            ..Self::default()
        }
    }

    fn values(&self) -> std::cell::RefMut<'_, HashMap<SmolStr, Entry>> {
        let mut values = self.values.borrow_mut();
        if self.scene.entered() {
            values.clear();
        }
        values
    }

    pub(crate) fn clock(&self) -> Clock<'_> {
        Clock::Owned(self)
    }

    pub(crate) fn scope(&self, part: impl AsRef<str>) -> Self {
        Self {
            values: self.values.clone(),
            prefix: format!("{}{}/", self.prefix, part.as_ref()).into(),
            scene: self.scene.clone(),
        }
    }

    pub(crate) fn sweep(&self) {
        self.values().retain(|_, entry| {
            let seen = entry.seen;
            entry.seen = false;
            seen
        });
    }

    pub(crate) fn forget(&self, key: impl Into<SmolStr>) {
        let key = self.key(key.into());
        let channel = format!("{key}-");
        self.values()
            .retain(|held, _| *held != key && !held.starts_with(&channel));
    }

    pub(super) fn forget_exact(&self, key: SmolStr) {
        self.values().remove(&key);
    }

    fn key(&self, id: impl Into<ViewKey>) -> SmolStr {
        let id = id.into();
        if self.prefix.is_empty() {
            id.to_string().into()
        } else {
            format!("{}{id}", self.prefix).into()
        }
    }

    pub(crate) fn transition<T>(
        &self,
        key: impl Into<SmolStr>,
        target: T,
        window: &mut Surface,
        cx: &ClientUi,
    ) -> T
    where
        T: Interpolate + PartialEq + 'static,
    {
        self.transition_with(key, target, Curve::STEP, window, cx)
    }

    pub(crate) fn transition_with<T>(
        &self,
        key: impl Into<SmolStr>,
        target: T,
        curve: impl Into<Curve>,
        window: &mut Surface,
        cx: &ClientUi,
    ) -> T
    where
        T: Interpolate + PartialEq + 'static,
    {
        self.glide(self.key(key.into()), target, &curve.into(), window, cx)
            .0
    }

    pub(crate) fn layers(
        &self,
        key: impl Into<SmolStr>,
        current: usize,
        count: usize,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> CrossFade {
        self.clock()
            .layers(key.into(), current, count, &Curve::STEP, window, cx)
    }

    pub(crate) fn cross_fade<T, C, E>(
        &self,
        key: impl Into<SmolStr>,
        value: T,
        window: &mut Surface,
        cx: &mut C,
        build: impl FnMut(&T, &mut Surface, &mut C) -> E,
    ) -> Widget
    where
        T: Clone + PartialEq + 'static,
        C: std::borrow::BorrowMut<ClientUi>,
        E: IntoWidget,
    {
        self.clock()
            .cross_fade(key.into(), value, &Curve::STEP, window, cx, build)
    }

    pub(crate) fn cross_fade_part<T, C, E>(
        &self,
        key: impl Into<SmolStr>,
        value: T,
        window: &mut Surface,
        cx: &mut C,
        build: impl FnMut(&T, &mut Surface, &mut C) -> E,
    ) -> Widget
    where
        T: Clone + PartialEq + 'static,
        C: std::borrow::BorrowMut<ClientUi>,
        E: IntoWidget,
    {
        self.clock()
            .cross_fade_part(key.into(), value, &Curve::STEP, window, cx, build)
    }

    pub(crate) fn shown<T: Clone + PartialEq + 'static>(
        &self,
        key: impl Into<SmolStr>,
        value: Option<T>,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Option<Shown<T>> {
        self.clock()
            .shown(key.into(), value, &Curve::STEP, window, cx)
    }

    pub(crate) fn shown_if(
        &self,
        key: impl Into<SmolStr>,
        present: bool,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Option<Shown<()>> {
        self.shown(key, present.then_some(()), window, cx)
    }

    pub(crate) fn fold_if<E: IntoWidget>(
        &self,
        key: impl Into<SmolStr>,
        present: bool,
        window: &mut Surface,
        cx: &mut ClientUi,
        build: impl FnOnce(&mut Surface, &mut ClientUi) -> E,
    ) -> Option<Widget> {
        self.shown_if(key, present, window, cx)
            .map(|s| s.fold(build(window, cx)))
    }

    pub(crate) fn appear(
        &self,
        key: impl Into<SmolStr>,
        present: bool,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> f32 {
        self.appear_with(key, present, Curve::STEP, window, cx)
    }

    pub(crate) fn appear_with(
        &self,
        key: impl Into<SmolStr>,
        present: bool,
        curve: impl Into<Curve>,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> f32 {
        self.clock()
            .appear(key.into(), present, &curve.into(), window, cx)
            .progress
    }

    pub(crate) fn entered<T: PartialEq + 'static>(
        &self,
        key: impl Into<SmolStr>,
        value: T,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> f32 {
        self.clock()
            .entered(key.into(), value, &Curve::STEP, window, cx)
    }

    pub(crate) fn keep<T: Clone + Default + 'static>(&self, key: impl Into<SmolStr>) -> T {
        self.kept(self.key(key.into()))
    }

    pub(crate) fn keep_last<T: Clone + 'static>(
        &self,
        key: impl Into<SmolStr>,
        current: Option<T>,
    ) -> Option<T> {
        let slot: Rc<RefCell<Option<T>>> = self.keep(key);
        if let Some(value) = current {
            slot.replace(Some(value));
        }
        slot.borrow().clone()
    }

    fn kept<T: Clone + Default + 'static>(&self, key: SmolStr) -> T {
        let mut values = self.values();
        let entry = Self::entry(&mut values, key, T::default);
        if !entry.is::<T>() {
            *entry = Box::new(T::default());
        }
        entry.downcast_ref::<T>().expect("checked above").clone()
    }

    pub(crate) fn reflow(&self, key: impl Into<SmolStr>, layout: u64) -> super::reflow::Reflow {
        self.keep::<super::reflow::ReflowState>(key).scope(layout)
    }

    pub(crate) fn reflow_in(
        &self,
        key: impl Into<SmolStr>,
        layout: u64,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> super::reflow::Reflow {
        let key = key.into();
        self.keep::<super::reflow::ReflowState>(key.clone())
            .scope_in(self.key(key), layout, window, cx)
    }

    pub(crate) fn glide_state(&self, key: impl Into<SmolStr>) -> super::GlideState {
        self.keep(key)
    }

    pub(crate) fn swap(
        &self,
        key: impl Into<SmolStr>,
        current: usize,
        count: usize,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Swap {
        let key = key.into();
        Swap {
            fade: self.layers(key.clone(), current, count, window, cx).span(),
            height: self.glide_state(key),
            current,
            axes: super::GlideAxes::Height,
        }
    }

    fn follow(
        &self,
        key: SmolStr,
        target: f32,
        spring: Spring,
        window: &mut Surface,
        cx: &ClientUi,
    ) -> f32 {
        let now = cx.clock().now();
        let mut values = self.values();
        let resting = || Follow {
            position: target,
            velocity: 0.,
            target,
            updated_at: now,
        };
        let entry = Self::entry(&mut values, key, resting);
        if !entry.is::<Follow>() {
            *entry = Box::new(resting());
        }
        let state = entry.downcast_mut::<Follow>().expect("spring");
        if !spring.travel
            || cx.reduce_motion()
            || spring.response.is_zero()
            || (state.position == target && state.velocity == 0.)
        {
            *state = resting();
            return target;
        }
        let elapsed = now
            .saturating_duration_since(state.updated_at)
            .as_secs_f32();
        let sample = SpringState {
            position: state.position,
            velocity: state.velocity,
        }
        .advance(state.target, spring.response, elapsed);
        let SpringState { position, velocity } = sample;
        if sample.settled(target, spring.epsilon) {
            *state = resting();
            return target;
        }
        *state = Follow {
            position,
            velocity,
            target,
            updated_at: now,
        };
        window.request_animation_frame();
        position
    }

    fn entry<T: 'static>(
        values: &mut HashMap<SmolStr, Entry>,
        key: SmolStr,
        init: impl FnOnce() -> T,
    ) -> &mut Box<dyn Any> {
        let entry = values.entry(key).or_insert_with(|| Entry {
            value: Box::new(init()),
            seen: true,
        });
        entry.seen = true;
        &mut entry.value
    }

    pub(super) fn seed<T: Interpolate + PartialEq + 'static>(
        &self,
        key: SmolStr,
        from: T,
        now: Instant,
    ) {
        Self::entry(&mut self.values(), key, || Glide {
            from: from.clone(),
            target: from,
            started_at: now,
            duration: Duration::ZERO,
            share: 1.,
        });
    }

    pub(super) fn glide<T>(
        &self,
        key: SmolStr,
        target: T,
        curve: &Curve,
        window: &mut Surface,
        cx: &ClientUi,
    ) -> (T, bool)
    where
        T: Interpolate + PartialEq + 'static,
    {
        let now = cx.clock().now();
        let mut values = self.values();
        let at_rest = |target: &T| Glide {
            from: target.clone(),
            target: target.clone(),
            started_at: now,
            duration: curve.duration(),
            share: 1.,
        };
        let entry = Self::entry(&mut values, key, || at_rest(&target));
        if !entry.is::<Glide<T>>() {
            *entry = Box::new(at_rest(&target));
        }
        let glide = entry.downcast_mut::<Glide<T>>().expect("checked above");
        if cx.reduce_motion() || curve.duration().is_zero() {
            if glide.from != target || glide.target != target {
                *glide = at_rest(&target);
            }
            return (target, true);
        }
        let elapsed = now.saturating_duration_since(glide.started_at);
        let finished = elapsed >= glide.duration;
        let progress = Curve::new(glide.duration).progress(elapsed);
        let value = if finished {
            glide.target.clone()
        } else {
            glide.from.interpolate(glide.target, progress)
        };
        if glide.target != target {
            let share = if target == glide.from {
                (progress * glide.share + (1. - glide.share)).clamp(0., 1.)
            } else {
                1.
            };
            *glide = Glide {
                from: value.clone(),
                target,
                started_at: now,
                duration: curve.duration().mul_f32(share),
                share,
            };
            window.request_animation_frame();
            return (value, false);
        }
        if glide.from != glide.target {
            if finished {
                glide.from = glide.target.clone();
            } else {
                window.request_animation_frame();
                return (value, false);
            }
        }
        (value, true)
    }
}

pub(crate) struct Swap {
    fade: CrossFade,
    height: super::GlideState,
    current: usize,
    axes: super::GlideAxes,
}

impl Swap {
    pub(crate) fn shows(&self, layer: usize) -> bool {
        self.fade.shows(layer)
    }

    pub(crate) fn across(mut self) -> Self {
        self.axes = super::GlideAxes::Width;
        self
    }

    pub(crate) fn render(
        self,
        layers: impl IntoIterator<Item = (usize, crate::scene::Widget)>,
    ) -> crate::scene::Widget {
        use crate::scene::{Decorate as _, IntoWidget as _};
        let region = self.fade.render(layers);
        let region = match self.axes {
            super::GlideAxes::Height => region.fill_width(),
            _ => region.fixed(),
        };
        super::SizeGlide::new(&self.height, region)
            .axes(self.axes)
            .on_change(self.current as u64)
            .widget()
    }
}
