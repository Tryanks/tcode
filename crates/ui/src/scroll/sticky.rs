use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, ElementId, InteractiveElement as _,
    IntoElement, ListState, ParentElement as _, Pixels, Styled as _, Window, div, point, size,
};

pub(crate) struct StickyHeader {
    pub(crate) section: Range<usize>,
    pub(crate) element: AnyElement,
}

struct Stuck {
    header: AnyElement,
    area: Bounds<Pixels>,
}

// upstream: #1388
pub(crate) fn sticky_header(
    id: impl Into<ElementId>,
    list: &ListState,
    viewport: impl IntoElement,
    header_over: impl Fn(usize, &mut Window, &mut App) -> Option<StickyHeader> + 'static,
) -> AnyElement {
    let list = list.clone();
    let stuck = Rc::new(RefCell::new(None::<Stuck>));
    let painted = stuck.clone();
    crate::motion::wrap_prepaint_paint(
        Some(id.into()),
        viewport.into_any_element(),
        move |_, bounds, child, window, cx| {
            child.as_mut().expect("child").prepaint(window, cx);
            let header = header_over(list.logical_scroll_top().item_ix, window, cx).filter(|it| {
                list.bounds_for_item(it.section.start)
                    .is_none_or(|row| row.top() < bounds.top())
            });
            *stuck.borrow_mut() = header.map(|StickyHeader { section, element }| {
                let width = bounds.size.width;
                let mut header = div()
                    .w(width)
                    .block_mouse_except_scroll()
                    .child(element)
                    .into_any_element();
                let height = header
                    .layout_as_root(
                        size(AvailableSpace::Definite(width), AvailableSpace::MinContent),
                        window,
                        cx,
                    )
                    .height;
                let shown = list
                    .bounds_for_item(section.end)
                    .map_or(height, |next| (next.top() - bounds.top()).min(height));
                let area = Bounds::new(bounds.origin, size(width, shown));
                window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                    header.prepaint_at(
                        point(bounds.left(), bounds.top() + shown - height),
                        window,
                        cx,
                    );
                });
                Stuck { header, area }
            });
        },
        move |child, window, cx| {
            let mut stuck = painted.borrow_mut();
            let Some(Stuck { header, area }) = stuck.as_mut() else {
                child.paint(window, cx);
                return;
            };
            let clip = window.content_mask().bounds;
            let below =
                Bounds::from_corners(point(clip.left(), area.bottom()), clip.bottom_right());
            window.with_content_mask(Some(ContentMask { bounds: below }), |window| {
                child.paint(window, cx);
            });
            window.with_content_mask(Some(ContentMask { bounds: *area }), |window| {
                header.paint(window, cx);
            });
        },
    )
}
