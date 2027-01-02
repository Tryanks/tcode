use crate::ui_prelude::*;
use std::{cell::RefCell, rc::Rc};

use crate::motion::Instant;

use crate::scene::{ListPosition, RowList};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ScrollTarget {
    Row(ListPosition),
    End,
}

const REACH: f32 = 2.;

#[derive(Clone, Default)]
pub(crate) struct ListScroll(Rc<RefCell<Option<Run>>>);

#[derive(Clone, Copy)]
struct Run {
    target: ScrollTarget,
    origin: ListPosition,
    at: Instant,
    placed: ListPosition,
}

impl ListScroll {
    pub(crate) fn scroll_to(&self, list: &RowList, target: ScrollTarget, cx: &ClientUi) {
        let viewport = list.viewport().height;
        if cx.reduce_motion() || viewport <= 0. {
            self.cancel();
            finish(list, target);
            return;
        }
        list.pause();
        let here = scrolled(list);
        let to = top_of(list, target);
        let reach = viewport * REACH;
        if (to - here).abs() > reach {
            place(list, if to > here { to - reach } else { to + reach });
        } else {
            place(list, here);
        }
        let origin = list.top();
        *self.0.borrow_mut() = Some(Run {
            target,
            origin,
            at: cx.clock().now(),
            placed: origin,
        });
    }

    pub(crate) fn reveal(&self, list: &RowList, index: usize, cx: &ClientUi) {
        if let Some(y) = list.reveal_offset(index) {
            if y != list.offset()
                && let Some(to) = list.position(y)
            {
                self.scroll_to(list, ScrollTarget::Row(to), cx);
            }
        } else {
            list.reveal(index);
        }
    }

    pub(crate) fn step(&self, list: &RowList, window: &mut Surface, cx: &ClientUi) {
        let Some(run) = *self.0.borrow() else {
            return;
        };
        if list.dragging() || list.top() != run.placed {
            self.cancel();
            return;
        }
        let progress = if cx.reduce_motion() {
            1.
        } else {
            crate::motion::Curve::STEP.progress(cx.clock().now().saturating_duration_since(run.at))
        };
        if progress >= 1. {
            self.cancel();
            finish(list, run.target);
            return;
        }
        let from = list.offset_of(run.origin);
        let to = top_of(list, run.target);
        place(list, from + (to - from) * progress);
        if let Some(run) = self.0.borrow_mut().as_mut() {
            run.placed = list.top();
        }
        window.request_animation_frame();
    }

    pub(crate) fn settle(&self, list: &RowList) {
        if let Some(run) = self.0.borrow_mut().take() {
            finish(list, run.target);
        }
    }

    pub(crate) fn cancel(&self) {
        self.0.borrow_mut().take();
    }

    pub(crate) fn running(&self) -> bool {
        self.0.borrow().is_some()
    }
}

fn scrolled(list: &RowList) -> f32 {
    (list.offset()).min(list.limit())
}

fn top_of(list: &RowList, target: ScrollTarget) -> f32 {
    let end = list.limit();
    match target {
        ScrollTarget::End => end,
        ScrollTarget::Row(position) => list.offset_of(position).clamp(0., end),
    }
}

fn place(list: &RowList, top: f32) {
    list.set_offset(top);
}

fn finish(list: &RowList, target: ScrollTarget) {
    match target {
        ScrollTarget::Row(offset) => list.restore(offset),
        ScrollTarget::End => {
            list.follow(true);
        }
    }
}
