//! A scroll area that brings a focused input into view.
//!
//! gpui-base's input asks the scroll containers around it to reveal it when
//! it gains focus and whenever the fully visible part of the window changes
//! (`Window::request_autoscroll`), which is how the field being typed in
//! stays above a software keyboard: the page is laid out above the keyboard
//! ([`crate::window_seam`]) and scrolls the field into what is left.
//!
//! Gap: in gpui-fast only `List` answers that request; a `Div` that scrolls
//! does not, so a field in one stayed wherever the keyboard covered it. The
//! areas here answer it for the handle they scroll. Remove this once a
//! scrolling `Div` does.
use crate::ui_prelude::*;

use gpui::{Bounds, point};
use gpui_base::ScrollbarHandle;

pub(super) fn reveals<H: ScrollbarHandle + Clone + 'static>(
    id: impl Into<ElementId>,
    handle: &H,
    element: impl gpui::IntoElement,
) -> gpui::AnyElement {
    let handle = handle.clone();
    crate::motion::wrap_prepaint(
        Some(id.into()),
        element.into_any_element(),
        move |id, _, child, window, cx| {
            let outside = window.take_autoscroll();
            child.as_mut().expect("child").prepaint(window, cx);
            let request = window.take_autoscroll();
            let viewport = handle.viewport_bounds();
            let offset = handle.offset();
            let id = id.expect("the area has an id");
            let passed_on =
                window.with_element_state::<Option<Pending>, _>(id, |pending, window| {
                    let asked = request.map(|request| Pending {
                        top: request.top() - viewport.top() - offset.y,
                        bottom: request.bottom() - viewport.top() - offset.y,
                        viewport,
                    });
                    let Some(pending) = asked.or(pending.flatten()) else {
                        return (None, None);
                    };
                    let shown = viewport.intersect(&window.fully_visible_bounds());
                    let mut y = offset.y;
                    if pending.bottom + y > shown.bottom() - viewport.top() {
                        y = shown.bottom() - viewport.top() - pending.bottom;
                    }
                    if pending.top + y < shown.top() - viewport.top() {
                        y = shown.top() - viewport.top() - pending.top;
                    }
                    if y != offset.y {
                        handle.set_offset(point(offset.x, y));
                    }
                    let settled = asked.is_none() && pending.viewport == viewport;
                    if !settled {
                        let view = window.current_view();
                        window.on_next_frame(move |_, cx| cx.notify(view));
                    }
                    let span = Bounds::from_corners(
                        point(viewport.left(), viewport.top() + pending.top + y),
                        point(viewport.right(), viewport.top() + pending.bottom + y),
                    );
                    (
                        Some(span),
                        (!settled).then_some(Pending {
                            viewport,
                            ..pending
                        }),
                    )
                });
            if let Some(bounds) = passed_on.or(outside) {
                window.request_autoscroll(bounds);
            }
        },
    )
}

#[derive(Clone, Copy)]
struct Pending {
    top: Pixels,
    bottom: Pixels,
    viewport: Bounds<Pixels>,
}
