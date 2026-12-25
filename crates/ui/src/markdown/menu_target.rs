use crate::ui_prelude::*;
use gpui::{
    Bounds, Element, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, LayoutId,
    LongPressEvent, MouseButton, MouseDownEvent, TouchPhase,
};

use super::state::{MarkdownState, PendingContextTarget};

pub(super) struct MenuTarget {
    child: AnyElement,
    view: Entity<MarkdownState>,
    target: PendingContextTarget,
    long_press: bool,
}

impl MenuTarget {
    pub(super) fn new(
        child: impl IntoElement,
        view: Entity<MarkdownState>,
        target: PendingContextTarget,
    ) -> Self {
        Self {
            child: child.into_any_element(),
            view,
            target,
            long_press: true,
        }
    }

    pub(super) fn long_press(mut self, long_press: bool) -> Self {
        self.long_press = long_press;
        self
    }
}

impl Element for MenuTarget {
    crate::element_head!((), Hitbox);

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.child.prepaint(window, cx);
        hitbox
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.on_mouse_event(clone_move!(hitbox, view = self.view, target = self.target => move |event: &MouseDownEvent, phase, window, cx| {
            if phase.capture() && event.button == MouseButton::Right && hitbox.is_hovered(window) {
                view.update(cx, |state, cx| state.set_pending_context(Some(target.clone()), cx));
            }
        }));
        if self.long_press {
            window.on_mouse_event(clone_move!(hitbox, view = self.view, target = self.target => move |event: &LongPressEvent, phase, window, cx| {
            if phase.capture() && event.phase == TouchPhase::Started && hitbox.is_hovered(window) {
                view.update(cx, |state, cx| state.set_pending_context(Some(target.clone()), cx));
            }
        }));
        }
        self.child.paint(window, cx);
    }
}
