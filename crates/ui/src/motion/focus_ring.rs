use crate::ui_prelude::*;

use crate::motion::STEP;
use std::cell::RefCell;

use crate::motion::Instant;

use crate::session::{Focus, WeakFocus};
use fuju::{BoxShadow, Corners};
type Fade = (f32, f32, Instant);

#[derive(Default)]
struct FocusRings(RefCell<Vec<(WeakFocus, Fade)>>);

pub(crate) fn reveal(handle: &Focus, window: &mut Surface, cx: &mut ClientUi) -> f32 {
    let target = if handle.is_focused(window) && window.last_input_was_keyboard() {
        1.
    } else {
        0.
    };
    let now = cx.clock().now();
    let reduce = cx.reduce_motion();
    let rings = cx.default_global::<FocusRings>();
    let mut rings = rings.0.borrow_mut();
    rings.retain(|(weak, _)| weak.upgrade().is_some());
    let index = rings.iter().position(|(weak, _)| handle == weak);
    let value = |(from, to, at): Fade| {
        let span = STEP.mul_f32((to - from).abs().max(0.01));
        let elapsed = now.saturating_duration_since(at);
        if elapsed >= span {
            return to;
        }
        let progress = crate::motion::Curve::STEP
            .progress(STEP.mul_f32(elapsed.as_secs_f32() / span.as_secs_f32()));
        from + (to - from) * progress
    };
    let fade = match index.map(|index| rings[index].1) {
        None if target == 0. => return 0.,
        None => (if reduce { 1. } else { 0. }, 1., now),
        Some(fade) if fade.1 != target => (if reduce { target } else { value(fade) }, target, now),
        Some(fade) => fade,
    };
    let shown = value(fade);
    let kept = (shown != target || target > 0.).then_some(if shown == target {
        (1., 1., now)
    } else {
        fade
    });
    match (index, kept) {
        (Some(index), Some(kept)) => rings[index].1 = kept,
        (Some(index), None) => {
            rings.swap_remove(index);
        }
        (None, Some(kept)) => rings.push((handle.downgrade(), kept)),
        (None, None) => {}
    }
    if shown != target {
        window.request_animation_frame();
    }
    shown
}

pub(crate) fn handle(id: &ViewKey, window: &mut Surface, _: &mut ClientUi) -> Focus {
    let owner = window.projection.as_ref().map(|view| view.owner);
    let previous = window.focused.as_ref().and_then(WeakFocus::upgrade);
    let tag = (owner, window.scoped_key(id.clone()));
    let mut focus = window.remember::<Focus>(super::child_id(id, "focus"));
    if let Some(previous) = previous
        && previous.key().as_ref() == Some(&tag)
    {
        focus = previous;
    }
    focus.with_key(tag).tab_index(0).tab_stop(true)
}

pub(crate) fn focus_reveal(
    id: &ViewKey,
    keyboard: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> (Focus, f32) {
    let handle = handle(id, window, cx);
    let revealed = if keyboard {
        reveal(&handle, window, cx)
    } else {
        crate::motion::step(
            super::child_id(id, "focus-reveal"),
            if handle.is_focused(window) { 1f32 } else { 0. },
            window,
            cx,
        )
    };
    (handle, revealed)
}

pub(crate) struct Ringed {
    child: Block,
    handle: Focus,
    ring: BoxShadow,
    corners: Corners,
}

impl Ringed {
    pub(crate) fn new(child: Block, handle: &Focus, corners: Corners, cx: &ClientUi) -> Self {
        Self {
            child,
            handle: handle.clone(),
            ring: crate::material::focus_ring(cx),
            corners,
        }
    }

    pub(crate) fn opacity(mut self, opacity: f32) -> Self {
        self.ring.color = self.ring.color.opacity(opacity);
        self
    }
}

impl crate::scene::Control for Ringed {
    fn compose(mut self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let amount = reveal(&self.handle, window, cx);
        if amount > 0. {
            self.ring.color = self.ring.color.opacity(amount);
            self.child.skin.props.corners = self.corners;
            self.child.skin.props.shadows.push(self.ring);
        }
        self.child
    }
}
