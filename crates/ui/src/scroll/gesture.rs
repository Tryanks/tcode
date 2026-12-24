//! Which scroll area a scroll gesture belongs to.
//!
//! Gap: gpui-fast delivers a touch pan and the momentum after it, and macOS
//! a trackpad gesture and its momentum, at one point of the window while the
//! content scrolls under it, and hit-tests every packet; gpui-base's
//! `ScrollableMask` and `ScrollBounce` decide packet by packet which area
//! scrolls. A nested area that scrolls under that point takes the rest of a
//! page's gesture, an area at its end hands the rest of its own to the page,
//! and a page whose stretched edge loses the gesture's release to a nested
//! area holds the stretch until something else reaches it. Here a gesture
//! belongs to the first area that moves for it, or to the page when no nested
//! area does, until its last momentum packet. Remove it once gpui-base keeps
//! a gesture with one area.
//!
//! A mouse wheel's notches are not a gesture: each goes to the area under
//! the pointer, as before.
use crate::ui_prelude::*;

use crate::motion::Instant;

use std::{rc::Rc, time::Duration};

use gpui::{
    DispatchPhase, GlobalElementId, HitboxBehavior, HitboxId, IsZero as _, Point, ScrollDelta,
    ScrollEvent, ScrollSource, TouchPhase, WindowId, canvas, point,
};
use gpui_base::ScrollbarHandle;

const GESTURE_GAP: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct AreaKey(u64);

impl AreaKey {
    pub(crate) fn of_element(id: &GlobalElementId) -> Self {
        Self(crate::hash_key(id))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Turn {
    Open,
    Mine,
    Theirs,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Owner {
    #[default]
    Open,
    Area(AreaKey),
    Page,
}

type Scrolled = Rc<dyn Fn(&App) -> Point<Pixels>>;

#[derive(Default)]
struct Gesture {
    window: Option<WindowId>,
    last_at: Option<Instant>,
    owner: Owner,
    passed: bool,
    lifted: bool,
    under: Vec<(Scrolled, Point<Pixels>)>,
}

impl gpui::Global for Gesture {}

fn is_wheel(event: &ScrollEvent) -> bool {
    matches!(event.delta, ScrollDelta::Lines(_))
}

pub(crate) fn recorder() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, _, window, _| {
            window.on_mouse_event(|event: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    record(event, window, cx);
                }
            });
        },
    )
    .absolute()
    .size(px(0.))
}

fn record(event: &ScrollEvent, window: &Window, cx: &mut App) {
    if is_wheel(event) {
        return;
    }
    let now = cx.background_executor().now();
    let window_id = window.window_handle().window_id();
    let gesture = cx.default_global::<Gesture>();
    let begins = gesture.window != Some(window_id)
        || event.touch_phase == TouchPhase::Started
        || gesture
            .last_at
            .is_none_or(|at| now.saturating_duration_since(at) >= GESTURE_GAP);
    gesture.window = Some(window_id);
    gesture.last_at = Some(now);
    if begins {
        gesture.owner = Owner::Open;
        gesture.lifted = false;
    } else if gesture.owner == Owner::Open && gesture.passed {
        gesture.owner = Owner::Page;
    }
    gesture.under.clear();
    gesture.passed = event.delta.pixel_delta(window.line_height()) != Default::default();
    gesture.lifted |= matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled);
}

pub(crate) fn turn(key: AreaKey, event: &ScrollEvent, window: &Window, cx: &App) -> Turn {
    if is_wheel(event) {
        return Turn::Open;
    }
    let Some(gesture) = cx.try_global::<Gesture>() else {
        return Turn::Open;
    };
    if gesture.window != Some(window.window_handle().window_id()) {
        return Turn::Open;
    }
    match gesture.owner {
        Owner::Open => Turn::Open,
        Owner::Area(owner) if owner == key => Turn::Mine,
        Owner::Area(_) | Owner::Page => Turn::Theirs,
    }
}

pub(crate) fn take(key: AreaKey, event: &ScrollEvent, window: &Window, cx: &mut App) {
    if is_wheel(event) {
        return;
    }
    let window_id = window.window_handle().window_id();
    if let Some(gesture) = cx.try_global::<Gesture>()
        && gesture.window == Some(window_id)
        && gesture.owner == Owner::Open
    {
        cx.global_mut::<Gesture>().owner = Owner::Area(key);
    }
}

// upstream: #1291
pub(crate) fn run_out(
    area: Option<AreaKey>,
    event: &ScrollEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let owner = area.map_or(Owner::Page, Owner::Area);
    if cx
        .try_global::<Gesture>()
        .is_some_and(|gesture| gesture.owner == owner)
    {
        end_fling(event, window, cx);
    }
}

fn end_fling(event: &ScrollEvent, window: &mut Window, cx: &mut App) {
    if event.source != ScrollSource::Touch || event.touch_phase != TouchPhase::Moved {
        return;
    }
    let window_id = window.window_handle().window_id();
    if !cx
        .try_global::<Gesture>()
        .is_some_and(|gesture| gesture.window == Some(window_id) && gesture.lifted)
    {
        return;
    }
    cx.global_mut::<Gesture>().lifted = false;
    crate::edge_back::catch_fling(point(px(-1.), px(-1.)), window, cx);
}

pub(super) fn end_flings_at_page_end<H: ScrollbarHandle + 'static>(
    hitbox: HitboxId,
    handle: H,
    window: &mut Window,
) {
    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
        if !(phase.capture() && hitbox.should_handle_scroll(window)) {
            return;
        }
        let delta = event.delta.pixel_delta(window.line_height()).y;
        if delta.is_zero() {
            return;
        }
        let max = (handle.content_size().height - handle.viewport_bounds().size.height).max(px(0.));
        let offset = handle.offset().y.clamp(-max, px(0.));
        if !super::autoscroll::room(&handle).vertical
            || (offset + delta).clamp(-max, px(0.)) == offset
        {
            let event = event.clone();
            window.defer(cx, move |window, cx| {
                if all_still(cx) {
                    run_out(None, &event, window, cx);
                }
            });
        }
    });
}

fn all_still(cx: &App) -> bool {
    cx.try_global::<Gesture>().is_none_or(|gesture| {
        gesture
            .under
            .iter()
            .all(|(scrolled, before)| scrolled(cx) == *before)
    })
}

pub(crate) fn watch(
    hitbox: HitboxId,
    scrolled: impl Fn(&App) -> Point<Pixels> + 'static,
    window: &mut Window,
) {
    let scrolled: Scrolled = Rc::new(scrolled);
    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
        if phase.capture()
            && event.source == ScrollSource::Touch
            && hitbox.should_handle_scroll(window)
        {
            let before = scrolled(cx);
            cx.default_global::<Gesture>()
                .under
                .push((scrolled.clone(), before));
        }
    });
}

pub(super) fn watch_scroller<H: ScrollbarHandle + 'static>(
    hitbox: HitboxId,
    handle: H,
    window: &mut Window,
) {
    watch(
        hitbox,
        move |_| {
            let (content, viewport) = (handle.content_size(), handle.viewport_bounds().size);
            let within = |offset: Pixels, extent: Pixels| offset.clamp(-extent.max(px(0.)), px(0.));
            let offset = handle.offset();
            point(
                within(offset.x, content.width - viewport.width),
                within(offset.y, content.height - viewport.height),
            )
        },
        window,
    );
}

// upstream: #1291
pub(crate) fn still_surface() -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal).id,
        |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if !(phase.capture() && hitbox.should_handle_scroll(window))
                    || event.source != ScrollSource::Touch
                    || event.delta.pixel_delta(window.line_height()).is_zero()
                {
                    return;
                }
                let event = event.clone();
                window.defer(cx, move |window, cx| {
                    if all_still(cx) {
                        end_fling(&event, window, cx);
                    }
                });
            });
        },
    )
    .absolute()
    .inset_0()
}
