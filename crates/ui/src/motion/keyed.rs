use std::{
    borrow::BorrowMut,
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use super::{Clock, Curve, Shown, wrap_prepaint};
use gpui::{
    AnyElement, App, Bounds, ElementId, IntoElement, ParentElement, Pixels, Point, SharedString,
    Window, px,
};

#[derive(Clone, Default)]
pub(crate) struct FlipBounds(Rc<RefCell<HashMap<SharedString, Bounds<Pixels>>>>);

impl FlipBounds {
    pub(crate) fn measure(
        &self,
        key: &SharedString,
        origin: Point<Pixels>,
        bounds: Bounds<Pixels>,
    ) -> Point<Pixels> {
        let now = Bounds::new(bounds.origin - origin, bounds.size);
        RefCell::borrow_mut(&self.0)
            .insert(key.clone(), now)
            .map_or_else(Point::default, |last| last.origin - now.origin)
    }

    pub(crate) fn get(&self, key: &SharedString) -> Option<Bounds<Pixels>> {
        self.0.borrow().get(key).copied()
    }

    pub(crate) fn retain(&self, keep: impl Fn(&SharedString) -> bool) {
        RefCell::borrow_mut(&self.0).retain(|key, _| keep(key));
    }
}

pub(crate) fn flip_offset(
    clock: Clock<'_>,
    id: impl Into<ElementId>,
    jump: Point<Pixels>,
    response: std::time::Duration,
    window: &mut Window,
    cx: &mut App,
) -> Point<Pixels> {
    let id = id.into();
    let jumps: Rc<Cell<Point<Pixels>>> = clock.keep(super::child_id(&id, "flip-jumps"), window, cx);
    if jump != Point::default() {
        jumps.set(jumps.get() + jump);
    }
    let jumps = jumps.get();
    let mut follow = |axis: &'static str, jump: Pixels| {
        let id = super::child_id(&id, axis);
        px(clock.follow(id, f32::from(-jump), response, window, cx)) + jump
    };
    Point::new(follow("flip-x", jumps.x), follow("flip-y", jumps.y))
}

thread_local! {
    static GLIDING: Cell<Point<Pixels>> = Cell::default();
}

pub(crate) fn prepaint_gliding<R>(
    offset: Point<Pixels>,
    window: &mut Window,
    prepaint: impl FnOnce(&mut Window) -> R,
) -> R {
    let around = GLIDING.get();
    GLIDING.set(around + offset);
    let prepainted = window.with_element_offset(offset, prepaint);
    GLIDING.set(around);
    prepainted
}

pub(crate) fn gliding() -> Point<Pixels> {
    GLIDING.get()
}

struct ListState<T> {
    drawn: Vec<SharedString>,
    values: HashMap<SharedString, T>,
    bounds: FlipBounds,
    started: bool,
}

struct Kept<T>(Rc<RefCell<ListState<T>>>);

impl<T> Clone for Kept<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(ListState {
            drawn: Vec::new(),
            values: HashMap::new(),
            bounds: FlipBounds::default(),
            started: false,
        })))
    }
}

pub(crate) fn keyed<T: Clone + 'static, C: BorrowMut<App>, E: IntoElement>(
    id: impl Into<ElementId>,
    items: impl IntoIterator<Item = (SharedString, T)>,
    curve: impl Into<Curve>,
    window: &mut Window,
    cx: &mut C,
    build: impl FnMut(&SharedString, &T, &mut Window, &mut C) -> E,
) -> Keyed {
    keyed_along(
        id.into(),
        Clock::Element,
        Fold::Down,
        items,
        curve.into(),
        window,
        cx,
        build,
    )
}

pub(crate) fn keyed_across<T: Clone + 'static, C: BorrowMut<App>, E: IntoElement>(
    id: impl Into<ElementId>,
    items: impl IntoIterator<Item = (SharedString, T)>,
    curve: impl Into<Curve>,
    window: &mut Window,
    cx: &mut C,
    build: impl FnMut(&SharedString, &T, &mut Window, &mut C) -> E,
) -> Keyed {
    keyed_along(
        id.into(),
        Clock::Element,
        Fold::Across(px(0.)),
        items,
        curve.into(),
        window,
        cx,
        build,
    )
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Fold {
    Down,
    Across(Pixels),
    Share(Pixels),
}

pub(crate) fn keyed_in<T: Clone + 'static, C: BorrowMut<App>, E: IntoElement>(
    id: impl Into<ElementId>,
    fold: Fold,
    items: impl IntoIterator<Item = (SharedString, T)>,
    curve: impl Into<Curve>,
    window: &mut Window,
    cx: &mut C,
    build: impl FnMut(&SharedString, &T, &mut Window, &mut C) -> E,
) -> Keyed {
    keyed_along(
        id.into(),
        Clock::Element,
        fold,
        items,
        curve.into(),
        window,
        cx,
        build,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn keyed_owned<T: Clone + 'static, C: BorrowMut<App>, E: IntoElement>(
    motion: &super::owned::Owned,
    key: impl Into<SharedString>,
    fold: Fold,
    items: impl IntoIterator<Item = (SharedString, T)>,
    curve: impl Into<Curve>,
    window: &mut Window,
    cx: &mut C,
    build: impl FnMut(&SharedString, &T, &mut Window, &mut C) -> E,
) -> Keyed {
    let key: SharedString = key.into();
    let id = ElementId::from(key.clone());
    keyed_along(
        id,
        Clock::Owned(&motion.scope(&key)),
        fold,
        items,
        curve.into(),
        window,
        cx,
        build,
    )
}

#[allow(clippy::too_many_arguments)]
fn keyed_along<T: Clone + 'static, C: BorrowMut<App>, E: IntoElement>(
    id: ElementId,
    clock: Clock<'_>,
    fold: Fold,
    items: impl IntoIterator<Item = (SharedString, T)>,
    curve: Curve,
    window: &mut Window,
    cx: &mut C,
    mut build: impl FnMut(&SharedString, &T, &mut Window, &mut C) -> E,
) -> Keyed {
    let items: Vec<(SharedString, T)> = items.into_iter().collect();
    let app: &mut App = cx.borrow_mut();
    let state = clock
        .keep::<Kept<T>>(super::child_id(&id, "keyed"), window, app)
        .0;
    let (drawn, started, bounds) = {
        let state = state.borrow();
        (state.drawn.clone(), state.started, state.bounds.clone())
    };
    let present: HashSet<&SharedString> = items.iter().map(|(key, _)| key).collect();

    let mut order: Vec<SharedString> = items.iter().map(|(key, _)| key.clone()).collect();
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

    let row_id = |key: &SharedString| ElementId::NamedChild(Arc::new(id.clone()), key.clone());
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

    let now: Vec<SharedString> = rows.iter().map(|(key, ..)| key.clone()).collect();
    let jumped = now != drawn;
    let leaving: Vec<(SharedString, T)> = {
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
    let mut values: HashMap<SharedString, T> = items.into_iter().chain(leaving).collect();
    let rows = rows
        .into_iter()
        .filter_map(|(key, here, progress)| {
            let value = values.remove(&key)?;
            let id = row_id(&key);
            let content = build(&key, &value, window, cx).into_any_element();
            let measure = match clock {
                Clock::Element => None,
                Clock::Owned(_) => {
                    Some(clock.keep(super::child_id(&id, "measure"), window, cx.borrow_mut()))
                }
            };
            let shown = Shown {
                id: id.clone(),
                value: (),
                progress,
                leaving: !here,
                measure,
            };
            let key = key.clone();
            let wraps = matches!(fold, Fold::Across(_));
            let response = curve.duration();
            let motion = match clock {
                Clock::Element => None,
                Clock::Owned(motion) => Some(motion.scope(&key)),
            };
            let bounds = bounds.clone();
            let origin = origin.clone();
            let child = match fold {
                Fold::Down => shown.fold(content),
                Fold::Across(gap) => shown.fold_across_gap(gap, content),
                Fold::Share(gap) => shown.fold_share(gap, content),
            };
            Some(wrap_prepaint(
                Some(id.clone()),
                child,
                move |_, rect, child, window, cx| {
                    let moved = bounds.measure(&key, origin.get(), rect);
                    let jump = if jumped || (wraps && moved.y != Pixels::ZERO) {
                        moved
                    } else {
                        Point::default()
                    };
                    let offset = flip_offset(
                        Clock::from(motion.as_ref()),
                        id.clone(),
                        jump,
                        response,
                        window,
                        cx,
                    );
                    prepaint_gliding(offset, window, |window| {
                        child.as_mut().expect("child").prepaint(window, cx)
                    });
                },
            ))
        })
        .collect();
    Keyed { origin, rows }
}

pub(crate) struct Keyed {
    origin: Rc<Cell<Point<Pixels>>>,
    rows: Vec<AnyElement>,
}

impl Keyed {
    pub(crate) fn followed_by(mut self, elements: impl IntoIterator<Item = AnyElement>) -> Self {
        self.rows.extend(elements);
        self
    }

    pub(crate) fn render(self, container: impl ParentElement + IntoElement) -> AnyElement {
        let origin = self.origin;
        wrap_prepaint(
            None,
            container.children(self.rows).into_any_element(),
            move |_, bounds, child, window, cx| {
                origin.set(bounds.origin);
                child.as_mut().expect("child").prepaint(window, cx);
            },
        )
    }
}
