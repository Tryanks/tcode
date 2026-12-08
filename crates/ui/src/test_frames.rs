use crate::ui_prelude::*;
use std::time::Duration;

use gpui::{
    Edges, GestureTuning, Modifiers, Point, TouchEvent, TouchId, TouchPhase, VisualTestContext,
    size,
};

const FRAME: Duration = Duration::from_millis(16);

pub(crate) fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
}

pub(crate) fn draw_settled(cx: &mut VisualTestContext) {
    draw(cx);
    loop {
        cx.run_until_parked();
        if cx.update(|window, cx| window.simulate_next_frame(cx)) == 0 {
            return;
        }
        cx.executor().advance_clock(FRAME);
    }
}

pub(crate) fn click_draw(cx: &mut VisualTestContext, selector: &'static str) {
    let center = cx.debug_bounds(selector).expect(selector).center();
    cx.simulate_click(center, Modifiers::default());
    draw(cx);
}

pub(crate) fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let center = cx.debug_bounds(selector).expect(selector).center();
    cx.simulate_click(center, Modifiers::default());
    draw_settled(cx);
}

pub(crate) fn touch(
    cx: &mut VisualTestContext,
    id: u64,
    phase: TouchPhase,
    position: Point<Pixels>,
) {
    cx.simulate_event(TouchEvent {
        id: TouchId(id),
        phase,
        position,
        predicted_position: None,
        force: None,
    });
    draw(cx);
}

pub(crate) fn tap(cx: &mut VisualTestContext, id: u64, pos: Point<Pixels>) {
    touch(cx, id, TouchPhase::Started, pos);
    touch(cx, id, TouchPhase::Ended, pos);
}

pub(crate) fn long_press(cx: &mut VisualTestContext, selector: &'static str) {
    let center = cx.debug_bounds(selector).expect(selector).center();
    touch(cx, 1, TouchPhase::Started, center);
    cx.executor()
        .advance_clock(GestureTuning::default().long_press_duration + Duration::from_millis(1));
    draw(cx);
    touch(cx, 1, TouchPhase::Ended, center);
}

pub(crate) fn assert_shown(cx: &mut VisualTestContext, selectors: &[&'static str]) {
    for selector in selectors {
        assert!(cx.debug_bounds(selector).is_some(), "expected `{selector}`");
    }
}

pub(crate) fn resize(cx: &mut VisualTestContext, width: f32, height: f32) {
    cx.simulate_resize(size(px(width), px(height)));
    draw(cx);
}

pub(crate) fn resize_phone(cx: &mut VisualTestContext) {
    resize(cx, 393., 852.);
}

pub(crate) const SELECT_ALL: &str = if cfg!(target_os = "macos") {
    "cmd-a"
} else {
    "ctrl-a"
};

pub(crate) struct EmptyRoot;

impl Render for EmptyRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

pub(crate) fn draw_ticks(cx: &mut VisualTestContext, ticks: usize) {
    for _ in 0..ticks {
        draw(cx);
    }
}

pub(crate) fn click_settled(cx: &mut VisualTestContext, selector: &'static str) {
    click_draw(cx, selector);
    draw_settled(cx);
}

pub(crate) fn long_press_at(cx: &mut VisualTestContext, position: Point<Pixels>) {
    for phase in [TouchPhase::Started, TouchPhase::Ended] {
        cx.simulate_event(gpui::LongPressEvent {
            phase,
            start_position: position,
            position,
        });
        draw(cx);
    }
}

pub(crate) fn resize_desktop(cx: &mut VisualTestContext) {
    resize(cx, 1200., 800.);
}

pub(crate) fn occlude(cx: &mut VisualTestContext, insets: Edges<Pixels>) {
    let (handle, viewport) =
        cx.update(|window, _| (window.window_handle(), window.viewport_size()));
    cx.simulate_window_visual_viewport_change(
        handle,
        gpui::Bounds::from_corners(
            gpui::point(insets.left, insets.top),
            gpui::point(
                viewport.width - insets.right,
                viewport.height - insets.bottom,
            ),
        ),
    );
}
