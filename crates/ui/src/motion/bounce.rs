use crate::ui_prelude::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use super::Instant;

#[derive(Clone, Default)]
pub(crate) struct BounceState(Rc<RefCell<State>>);

#[derive(Default)]
struct State {
    parent: Option<usize>,
    seen: [Option<(f32, Instant)>; 2],
    carried: Option<Carried>,
}

#[derive(Clone, Copy)]
struct Carried {
    position: f32,
    velocity: f32,
    at: Instant,
}

fn omega() -> Option<f32> {
    let seconds = super::STEP.as_secs_f32();
    (seconds > 0.).then_some(std::f32::consts::TAU / seconds)
}

impl Carried {
    fn from(last: (f32, Instant), before: Option<(f32, Instant)>, omega: f32) -> Self {
        let (position, at) = last;
        let released = -omega * position;
        let velocity = before
            .filter(|(earlier, _)| *earlier != 0. && earlier.signum() == position.signum())
            .and_then(|(earlier, then)| {
                let span = at.saturating_duration_since(then).as_secs_f32();
                (span > 0.).then(|| {
                    let decay = (-omega * span).exp();
                    let c = (position / decay - earlier) / span;
                    (c - omega * earlier - omega * c * span) * decay
                })
            })
            .unwrap_or(released);
        Self {
            position,
            velocity,
            at,
        }
    }

    fn step(self, now: Instant, omega: f32) -> Option<Self> {
        let seconds = now.saturating_duration_since(self.at).as_secs_f32();
        let decay = (-omega * seconds).exp();
        let c = self.velocity + omega * self.position;
        let position = (self.position + c * seconds) * decay;
        let velocity = (self.velocity - omega * c * seconds) * decay;
        (position.abs() >= 0.1 || velocity.abs() >= 1.).then_some(Self {
            position,
            velocity,
            at: now,
        })
    }
}

impl BounceState {
    pub(crate) fn render<E: IntoWidget>(
        &self,
        id: impl Into<ViewKey>,
        child: impl IntoWidget,
        bounce: impl FnOnce(Widget) -> E,
    ) -> Widget {
        let id = id.into();
        let probe = Rc::new(Cell::new(0.));
        let top = probe.clone();
        let inner = self.clone();
        let probed = child.widget().positioned(move |at, _, cx| {
            let drawn = at.bounds().y - top.get();
            let drawn = if drawn.abs() < 0.1 { 0. } else { drawn };
            let mut state = inner.0.borrow_mut();
            let now = cx.clock().now();
            if state.seen[0].is_none_or(|(_, at)| at != now) {
                state.seen[1] = state.seen[0];
            }
            state.seen[0] = Some((drawn, now));
        });
        let state = self.clone();
        let content = bounce(probed).widget();
        Widget::build(move |window, _| {
            let token = window.remember::<Rc<()>>(id);
            content.positioned(move |at, window, cx| {
                let id = Rc::as_ptr(&token) as usize;
                let now = cx.clock().now();
                let carry = {
                    let mut state = state.0.borrow_mut();
                    let moved = state.parent.is_some_and(|last| last != id);
                    state.parent = Some(id);
                    match omega().filter(|_| !cx.reduce_motion()) {
                        None => {
                            *state = State {
                                parent: state.parent.take(),
                                ..State::default()
                            };
                        }
                        Some(omega) => {
                            if moved
                                && let [Some(last), before] = state.seen
                                && last.0 != 0.
                            {
                                let carried = state
                                    .carried
                                    .and_then(|carried| carried.step(last.1, omega))
                                    .map_or(0., |carried| carried.position);
                                let mut from = Carried::from(last, before, omega);
                                from.position += carried;
                                state.carried = Some(from);
                                state.seen = [None, None];
                            }
                            state.carried =
                                state.carried.and_then(|carried| carried.step(now, omega));
                        }
                    }
                    state.carried.map_or(0., |carried| carried.position)
                };
                if carry != 0. {
                    window.request_animation_frame();
                }
                at.clip = at.bounds();
                at.translate(fuju::Point::new(0., carry));
                probe.set(at.bounds().y);
            })
        })
    }
}
