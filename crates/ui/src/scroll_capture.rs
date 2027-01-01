use crate::ui_prelude::*;
use fuju::Rect;

pub use crate::chat::CaptureScroll;
use crate::chat::TimelineView;
use crate::shell::current_shell;

fn with_chat<R>(
    cx: &mut ClientUi,
    f: impl FnOnce(&mut TimelineView, &mut crate::session::ModelCx<TimelineView>) -> R,
) -> Option<R> {
    let timeline = current_shell(cx)?
        .read(cx)
        .capture_chat(cx)?
        .read(cx)
        .timeline();
    Some(timeline.update(cx, f))
}

pub fn viewport(cx: &mut ClientUi) -> Option<Rect> {
    with_chat(cx, |chat, _| chat.capture_viewport()).flatten()
}

pub fn scale_factor(window: &Surface) -> f32 {
    window.scale_factor()
}

pub fn begin(cx: &mut ClientUi) -> bool {
    with_chat(cx, |chat, cx| chat.capture_begin(cx)).unwrap_or(false)
}

pub fn scroll(cx: &mut ClientUi, offset: f32) -> Option<CaptureScroll> {
    with_chat(cx, |chat, cx| chat.capture_scroll(offset, cx)).flatten()
}

pub fn settled(cx: &mut ClientUi) -> bool {
    with_chat(cx, |chat, _| chat.capture_settled()).unwrap_or(true)
}

pub fn end(cx: &mut ClientUi) {
    with_chat(cx, |chat, cx| chat.capture_end(cx));
}
