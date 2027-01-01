use crate::ui_prelude::*;
use std::{
    borrow::BorrowMut,
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use super::{Clock, Curve, Shown};
use fuju::{Point, Rect};

#[derive(Clone, Default)]
pub(crate) struct FlipBounds(Rc<RefCell<HashMap<SmolStr, Rect>>>);

impl FlipBounds {
    pub(crate) fn measure(&self, key: &SmolStr, origin: Point, bounds: Rect) -> Point {
        let now = Rect::at(bounds.origin() - origin, bounds.size());
        RefCell::borrow_mut(&self.0)
            .insert(key.clone(), now)
            .map_or_else(Point::default, |last| last.origin() - now.origin())
    }

    pub(crate) fn get(&self, key: &SmolStr) -> Option<Rect> {
        self.0.borrow().get(key).copied()
    }

    pub(crate) fn retain(&self, keep: impl Fn(&SmolStr) -> bool) {
        RefCell::borrow_mut(&self.0).retain(|key, _| keep(key));
    }
}

pub(crate) fn flip_offset(
    clock: Clock<'_>,
    id: impl Into<ViewKey>,
    jump: Point,
    response: std::time::Duration,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Point {
    let id = id.into();
    let jumps: Rc<Cell<Point>> = clock.keep(super::child_id(&id, "flip-jumps"), window, cx);
    if jump != Point::default() {
        jumps.set(jumps.get() + jump);
    }
    let jumps = jumps.get();
    let mut follow = |axis: &'static str, jump: f32| {
        let id = super::child_id(&id, axis);
        (clock.follow(id, f32::from(-jump), response, window, cx)) + jump
    };
    Point::new(follow("flip-x", jumps.x), follow("flip-y", jumps.y))
}

struct ListPosition<T> {
    drawn: Vec<SmolStr>,
    values: HashMap<SmolStr, T>,
    bounds: FlipBounds,
    started: bool,
}

struct Kept<T>(Rc<RefCell<ListPosition<T>>>);

impl<T> Clone for Kept<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(ListPosition {
            drawn: Vec::new(),
            values: HashMap::new(),
            bounds: FlipBounds::default(),
            started: false,
        })))
    }
}

pub(crate) fn keyed<T: Clone + 'static, C: BorrowMut<ClientUi>, E: IntoWidget>(
    id: impl Into<ViewKey>,
    items: impl IntoIterator<Item = (SmolStr, T)>,
    window: &mut Surface,
    cx: &mut C,
    build: impl FnMut(&SmolStr, &T, &mut Surface, &mut C) -> E,
) -> Keyed {
    keyed_along(
        id.into(),
        Clock::Element,
        Fold::Down,
        items,
        Curve::STEP,
        window,
        cx,
        build,
    )
}

pub(crate) fn keyed_across<T: Clone + 'static, C: BorrowMut<ClientUi>, E: IntoWidget>(
    id: impl Into<ViewKey>,
    items: impl IntoIterator<Item = (SmolStr, T)>,
    window: &mut Surface,
    cx: &mut C,
    build: impl FnMut(&SmolStr, &T, &mut Surface, &mut C) -> E,
) -> Keyed {
    keyed_along(
        id.into(),
        Clock::Element,
        Fold::Across(0.),
        items,
        Curve::STEP,
        window,
        cx,
        build,
    )
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Fold {
    Down,
    Across(f32),
    Share(f32),
}

pub(crate) fn keyed_in<T: Clone + 'static, C: BorrowMut<ClientUi>, E: IntoWidget>(
    id: impl Into<ViewKey>,
    fold: Fold,
    items: impl IntoIterator<Item = (SmolStr, T)>,
    window: &mut Surface,
    cx: &mut C,
    build: impl FnMut(&SmolStr, &T, &mut Surface, &mut C) -> E,
) -> Keyed {
    keyed_along(
        id.into(),
        Clock::Element,
        fold,
        items,
        Curve::STEP,
        window,
        cx,
        build,
    )
}

pub(crate) fn keyed_owned<T: Clone + 'static, C: BorrowMut<ClientUi>, E: IntoWidget>(
    motion: &super::owned::Owned,
    key: impl Into<SmolStr>,
    fold: Fold,
    items: impl IntoIterator<Item = (SmolStr, T)>,
    window: &mut Surface,
    cx: &mut C,
    build: impl FnMut(&SmolStr, &T, &mut Surface, &mut C) -> E,
) -> Keyed {
    let key: SmolStr = key.into();
    let id = ViewKey::from(key.clone());
    keyed_along(
        id,
        Clock::Owned(&motion.scope(&key)),
        fold,
        items,
        Curve::STEP,
        window,
        cx,
        build,
    )
}

#[allow(clippy::too_many_arguments)]
fn keyed_along<T: Clone + 'static, C: BorrowMut<ClientUi>, E: IntoWidget>(
    id: ViewKey,
    clock: Clock<'_>,
    fold: Fold,
    items: impl IntoIterator<Item = (SmolStr, T)>,
    curve: Curve,
    window: &mut Surface,
    cx: &mut C,
    mut build: impl FnMut(&SmolStr, &T, &mut Surface, &mut C) -> E,
) -> Keyed {
    let items: Vec<(SmolStr, T)> = items.into_iter().collect();
    let app: &mut ClientUi = cx.borrow_mut();
    let state = clock
        .keep::<Kept<T>>(super::child_id(&id, "keyed"), window, app)
        .0;
    let (drawn, started, bounds) = {
        let state = state.borrow();
        (state.drawn.clone(), state.started, state.bounds.clone())
    };
    let present: HashSet<&SmolStr> = items.iter().map(|(key, _)| key).collect();

    let mut order: Vec<SmolStr> = items.iter().map(|(key, _)| key.clone()).collect();
    for (index, key) in drawn.iter().enumerate() {
        if present.contains(key) {
            continue;
        }
        let at = drawn[..index]
            .iter()
            .rev()
            .find_map(|before| order.iter().position(|key| key == before))
            .map_or(0, |at| at + 1);
        order.insert(at, key.clone());
    }

    let row_id = |key: &SmolStr| ViewKey::Child(Arc::new(id.clone()), key.clone());
    let mut rows = Vec::with_capacity(order.len());
    for key in order {
        let here = present.contains(&key);
        let arrives = here && started && !drawn.contains(&key);
        let target = if here { 1f32 } else { 0. };
        let presence = super::child_id(&row_id(&key), "presence");
        if arrives {
            clock.transition(presence.clone(), 0f32, &curve, window, app);
        }
        let (progress, settled) = clock.glide(presence, target, &curve, window, app);
        let gone = !here && progress <= 0. && settled;
        if !gone {
            rows.push((key, here, progress));
        }
    }

    let now: Vec<SmolStr> = rows.iter().map(|(key, ..)| key.clone()).collect();
    let jumped = now != drawn;
    let leaving: Vec<(SmolStr, T)> = {
        let mut state = RefCell::borrow_mut(&state);
        for (key, value) in &items {
            state.values.insert(key.clone(), value.clone());
        }
        state.values.retain(|key, _| now.contains(key));
        state.drawn = now.clone();
        state.started = true;
        rows.iter()
            .filter(|(_, here, _)| !here)
            .filter_map(|(key, ..)| Some((key.clone(), state.values.get(key)?.clone())))
            .collect()
    };
    bounds.retain(|key| now.contains(key));

    let origin = Rc::new(Cell::new(Point::default()));
    let mut values: HashMap<SmolStr, T> = items.into_iter().chain(leaving).collect();
    let rows = rows
        .into_iter()
        .filter_map(|(key, here, progress)| {
            let value = values.remove(&key)?;
            let id = row_id(&key);
            let content = build(&key, &value, window, cx).widget();
            let shown = Shown {
                id: id.clone(),
                value: (),
                progress,
                leaving: !here,
            };
            let key = key.clone();
            let wraps = matches!(fold, Fold::Across(_));
            let response = curve.duration();
            let motion = match clock {
                Clock::Element => {
                    window.remember::<super::owned::Owned>(super::child_id(&id, "travel"))
                }
                Clock::Owned(motion) => motion.scope(&key),
            };
            let bounds = bounds.clone();
            let origin = origin.clone();
            let child = match fold {
                Fold::Down => shown.fold(content),
                Fold::Across(gap) => shown.fold_across_gap(gap, content),
                Fold::Share(gap) => shown.fold_share(gap, content),
            };
            Some(child.positioned(move |at, w, cx| {
                let moved = bounds.measure(&key, origin.get(), at.bounds());
                let jump = if jumped || wraps && moved.y != 0. {
                    moved
                } else {
                    Point::ZERO
                };
                at.translate(flip_offset(
                    motion.clock(),
                    id.clone(),
                    jump,
                    response,
                    w,
                    cx,
                ));
            }))
        })
        .collect();
    Keyed { origin, rows }
}

pub(crate) struct Keyed {
    origin: Rc<Cell<Point>>,
    rows: Vec<Widget>,
}

impl Keyed {
    pub(crate) fn followed_by(mut self, elements: impl IntoIterator<Item = Widget>) -> Self {
        self.rows.extend(elements);
        self
    }

    pub(crate) fn render(self, container: impl Container + IntoWidget) -> Widget {
        let origin = self.origin;
        container
            .children(self.rows)
            .widget()
            .positioned(move |at, _, _| origin.set(at.bounds().origin()))
    }
}
