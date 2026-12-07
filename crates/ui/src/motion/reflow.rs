use crate::motion::STEP;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use gpui::{AnyElement, App, Bounds, ElementId, IntoElement, Pixels, Point, SharedString, Window};

use super::Instant;
use super::keyed::FlipBounds;

#[derive(Clone, Copy)]
struct Glide {
    from: Point<Pixels>,
    started_at: Instant,
}

#[derive(Default)]
struct State {
    bounds: FlipBounds,
    width: Option<Pixels>,
    layout: Option<u64>,
    glides: HashMap<SharedString, Glide>,
}

#[derive(Clone, Default)]
pub(crate) struct ReflowState(Rc<RefCell<State>>);

impl ReflowState {
    pub(crate) fn scope(&self, layout: u64) -> Reflow {
        let frame = Frame::default();
        frame.layout.set(Some(layout));
        Reflow {
            state: self.0.clone(),
            frame: Rc::new(frame),
        }
    }

    pub(crate) fn scope_in(
        &self,
        id: impl Into<ElementId>,
        layout: u64,
        window: &mut Window,
        cx: &mut App,
    ) -> Reflow {
        let fresh = Cell::new(false);
        window.use_keyed_state(super::child_id(&id.into(), "reflow-drawn"), cx, |_, _| {
            fresh.set(true)
        });
        let reflow = self.scope(layout);
        reflow.frame.follows_width.set(!fresh.get());
        reflow
    }
}

#[derive(Clone)]
pub(crate) struct Reflow {
    state: Rc<RefCell<State>>,
    frame: Rc<Frame>,
}

#[derive(Default)]
struct Frame {
    origin: Cell<Point<Pixels>>,
    resized: Cell<Option<Pixels>>,
    reflowed: Cell<bool>,
    layout: Cell<Option<u64>>,
    follows_width: Cell<bool>,
    in_window: Cell<bool>,
    at_end: Cell<bool>,
}

pub(crate) fn reflow(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> Reflow {
    let id = id.into();
    let state = window.use_keyed_state(super::child_id(&id, "reflow"), cx, |_, _| {
        Rc::new(RefCell::new(State::default()))
    });
    let frame = Frame::default();
    frame.follows_width.set(true);
    Reflow {
        state: state.read(cx).clone(),
        frame: Rc::new(frame),
    }
}

impl Reflow {
    pub(crate) fn reflowed(self, reflowed: bool) -> Self {
        self.frame.reflowed.set(reflowed);
        self
    }

    pub(crate) fn in_window(self) -> Self {
        self.frame.in_window.set(true);
        self
    }

    pub(crate) fn at_end(self) -> Self {
        self.frame.at_end.set(true);
        self
    }

    pub(crate) fn part(&self, key: impl Into<SharedString>, child: impl IntoElement) -> AnyElement {
        let key = key.into();
        let reflow = self.clone();
        super::wrap_prepaint(
            None,
            child.into_any_element(),
            move |_, bounds, child, window, cx| {
                let offset = part_offset(&reflow, &key, bounds, window, cx);
                super::keyed::prepaint_gliding(offset, window, |window| {
                    child.as_mut().expect("child").prepaint(window, cx)
                });
            },
        )
    }

    pub(crate) fn render(self, layout: impl IntoElement) -> AnyElement {
        let reflow = self;
        super::wrap_prepaint(
            None,
            layout.into_any_element(),
            move |_, bounds, child, window, cx| {
                let frame = &reflow.frame;
                frame.origin.set(if frame.in_window.get() {
                    Point::default()
                } else if frame.at_end.get() {
                    bounds.top_right()
                } else {
                    bounds.origin
                });
                let mut state = reflow.state.borrow_mut();
                let last = state.width.replace(bounds.size.width);
                if let Some(layout) = frame.layout.get() {
                    let changed = state
                        .layout
                        .replace(layout)
                        .is_some_and(|last| last != layout);
                    frame.reflowed.set(frame.reflowed.get() || changed);
                }
                if frame.follows_width.get() {
                    frame.resized.set(
                        last.map(|last| bounds.size.width - last)
                            .filter(|change| *change != Pixels::ZERO),
                    );
                }
                drop(state);
                child.as_mut().expect("child").prepaint(window, cx);
            },
        )
    }
}

fn part_offset(
    reflow: &Reflow,
    key: &SharedString,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &App,
) -> Point<Pixels> {
    let frame = &reflow.frame;
    let mut state = reflow.state.borrow_mut();
    let corner = if frame.at_end.get() {
        Bounds::new(bounds.top_right(), bounds.size)
    } else {
        bounds
    };
    let moved = state.bounds.measure(key, frame.origin.get(), corner);
    let now = cx.background_executor().now();
    let still = |glide: &Glide| {
        let elapsed = now.saturating_duration_since(glide.started_at);
        (elapsed < STEP).then(|| glide.from * (1. - super::Curve::new(STEP).progress(elapsed)))
    };
    if cx.reduce_motion() {
        state.glides.remove(key);
        return Point::default();
    }
    let carried = state.glides.get(key).and_then(still).unwrap_or_default();
    let reflowed = frame.resized.get().is_some_and(|change| {
        moved.x.abs() > change.abs() + gpui::px(0.5) || moved.y.abs() > gpui::px(0.5)
    }) || (frame.reflowed.get()
        && (moved.x.abs() > gpui::px(0.5) || moved.y.abs() > gpui::px(0.5)));
    if reflowed {
        let from = carried + moved;
        state.glides.insert(
            key.clone(),
            Glide {
                from,
                started_at: now,
            },
        );
        window.request_animation_frame();
        return from;
    }
    if carried == Point::default() {
        state.glides.remove(key);
    } else {
        window.request_animation_frame();
    }
    carried
}
