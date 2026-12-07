use std::time::Duration;

use gpui::VisualTestContext;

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

pub(crate) fn occlude(cx: &mut VisualTestContext, insets: gpui::Edges<gpui::Pixels>) {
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
