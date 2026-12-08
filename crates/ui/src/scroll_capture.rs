use crate::ui_prelude::*;
use gpui::Bounds;

pub use crate::chat::CaptureScroll;
use crate::chat::TimelineView;
use crate::shell::current_window_shell;

fn with_chat<R>(
    cx: &mut App,
    f: impl FnOnce(&mut TimelineView, &mut gpui::Context<TimelineView>) -> R,
) -> Option<R> {
    let (window, shell) = current_window_shell(cx)?;
    window
        .update(cx, |_, _, cx| {
            let timeline = shell.read(cx).capture_chat(cx)?.read(cx).timeline();
            Some(timeline.update(cx, f))
        })
        .ok()
        .flatten()
}

pub fn viewport(cx: &mut App) -> Option<Bounds<Pixels>> {
    with_chat(cx, |chat, _| chat.capture_viewport()).flatten()
}

pub fn scale_factor(cx: &mut App) -> Option<f32> {
    let (window, _) = current_window_shell(cx)?;
    window.update(cx, |_, window, _| window.scale_factor()).ok()
}

pub fn begin(cx: &mut App) -> bool {
    with_chat(cx, |chat, cx| chat.capture_begin(cx)).unwrap_or(false)
}

pub fn scroll(cx: &mut App, offset: Pixels) -> Option<CaptureScroll> {
    with_chat(cx, |chat, cx| chat.capture_scroll(offset, cx)).flatten()
}

pub fn settled(cx: &mut App) -> bool {
    with_chat(cx, |chat, _| chat.capture_settled()).unwrap_or(true)
}

pub fn end(cx: &mut App) {
    with_chat(cx, |chat, cx| chat.capture_end(cx));
}
