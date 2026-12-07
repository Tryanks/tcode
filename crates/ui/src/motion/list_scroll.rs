use std::{cell::RefCell, rc::Rc};

#[cfg(not(target_family = "wasm"))]
use std::time::Instant;
#[cfg(target_family = "wasm")]
use web_time::Instant;

use gpui::{App, FollowMode, ListOffset, ListState, Pixels, Window, px};

const GLIDE: std::time::Duration = std::time::Duration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ScrollTarget {
    Row(ListOffset),
    End,
}

const REACH: f32 = 2.;

/// An animated scroll of one list, kept by the list's owner.
///
/// The owner starts it with [`ListScroll::scroll_to`] and moves it with
/// [`ListScroll::step`] each time it renders, before the list lays out.
/// Anything else that moves the list between two steps — the reader's
/// wheel, pan or scrollbar, which gpui-base's bounce and scrollbar apply
/// without the list's scroll handler hearing of it — stops it where it was
/// taken; [`ListScroll::cancel`] stops it too. Reduced motion, or a list not
/// yet laid out, goes to the target at once.
#[derive(Clone, Default)]
pub(crate) struct ListScroll(Rc<RefCell<Option<Run>>>);

#[derive(Clone, Copy)]
struct Run {
    target: ScrollTarget,
    origin: ListOffset,
    at: Instant,
    placed: ListOffset,
}

impl ListScroll {
    pub(crate) fn scroll_to(&self, list: &ListState, target: ScrollTarget, cx: &App) {
        let viewport = list.viewport_bounds().size.height;
        if cx.reduce_motion() || viewport <= px(0.) {
            self.cancel();
            finish(list, target);
            return;
        }
        list.pause_following_tail();
        let here = scrolled(list);
        let to = top_of(list, target);
        let reach = viewport * REACH;
        if (to - here).abs() > reach {
            place(list, if to > here { to - reach } else { to + reach });
        } else {
            place(list, here);
        }
        let origin = list.logical_scroll_top();
        *self.0.borrow_mut() = Some(Run {
            target,
            origin,
            at: cx.background_executor().now(),
            placed: origin,
        });
    }

    pub(crate) fn reveal(&self, list: &ListState, index: usize, cx: &App) {
        let here = list.logical_scroll_top();
        list.scroll_to_reveal_item(index);
        let to = list.logical_scroll_top();
        list.scroll_to(here);
        if to != here {
            self.scroll_to(list, ScrollTarget::Row(to), cx);
        }
    }

    pub(crate) fn step(&self, list: &ListState, window: &mut Window, cx: &App) {
        let Some(run) = *self.0.borrow() else {
            return;
        };
        if list.is_scrollbar_dragging() || list.logical_scroll_top() != run.placed {
            self.cancel();
            return;
        }
        let progress = if cx.reduce_motion() {
            1.
        } else {
            crate::motion::Curve::new(GLIDE).progress(
                cx.background_executor()
                    .now()
                    .saturating_duration_since(run.at),
            )
        };
        if progress >= 1. {
            self.cancel();
            finish(list, run.target);
            return;
        }
        list.scroll_to(run.origin);
        let from = scrolled(list);
        let to = top_of(list, run.target);
        place(list, from + (to - from) * progress);
        if let Some(run) = self.0.borrow_mut().as_mut() {
            run.placed = list.logical_scroll_top();
        }
        window.request_animation_frame();
    }

    pub(crate) fn settle(&self, list: &ListState) {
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

fn scrolled(list: &ListState) -> Pixels {
    (-list.scroll_px_offset_for_scrollbar().y).min(list.max_offset_for_scrollbar().y)
}

fn top_of(list: &ListState, target: ScrollTarget) -> Pixels {
    let end = list.max_offset_for_scrollbar().y;
    match target {
        ScrollTarget::End => end,
        ScrollTarget::Row(offset) => {
            let here = list.logical_scroll_top();
            list.scroll_to(offset);
            let top = scrolled(list);
            list.scroll_to(here);
            top.min(end)
        }
    }
}

fn place(list: &ListState, top: Pixels) {
    list.scroll_to(ListOffset::default());
    list.scroll_by(top.max(px(0.)));
}

fn finish(list: &ListState, target: ScrollTarget) {
    match target {
        ScrollTarget::Row(offset) => list.scroll_to(offset),
        ScrollTarget::End => {
            list.set_follow_mode(FollowMode::Tail);
            list.scroll_to_end();
        }
    }
}
