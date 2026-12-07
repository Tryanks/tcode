use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui::{AnyElement, App, Bounds, ElementId, IntoElement, ListState, Pixels, Point, Window, px};

use super::keyed::{flip_offset, prepaint_gliding};

const FLIP: std::time::Duration = std::time::Duration::from_millis(200);

#[derive(Clone, Default)]
pub(crate) struct ListFlip(Rc<RefCell<HashMap<usize, Point<Pixels>>>>);

impl ListFlip {
    pub(crate) fn replace<K: PartialEq>(
        &self,
        list: &ListState,
        old: impl Fn(usize) -> Option<K>,
        new: &[K],
        window: &mut Window,
    ) {
        let mut from = self.0.borrow_mut();
        from.clear();
        let bottom = list.viewport_bounds().bottom();
        for index in list.logical_scroll_top().item_ix..list.item_count() {
            let Some(bounds) = list.bounds_for_item(index) else {
                break;
            };
            if bounds.top() >= bottom {
                break;
            }
            if let Some(at) = old(index).and_then(|key| new.iter().position(|new| *new == key)) {
                from.insert(at, bounds.origin);
            }
        }
        drop(from);
        let flip = self.clone();
        window.on_next_frame(move |_, _| flip.0.borrow_mut().clear());
    }

    pub(crate) fn row(
        &self,
        index: usize,
        id: impl Into<ElementId>,
        child: impl IntoElement,
    ) -> AnyElement {
        FlipRow {
            id: id.into(),
            index,
            from: self.clone(),
            child: child.into_any_element(),
        }
        .into_any_element()
    }
}

struct FlipRow {
    id: ElementId,
    index: usize,
    from: ListFlip,
    child: AnyElement,
}

impl gpui::Element for FlipRow {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let jump = self
            .from
            .0
            .borrow_mut()
            .remove(&self.index)
            .map(|was| was - bounds.origin)
            .filter(|jump| jump.x.abs() >= px(1.) || jump.y.abs() >= px(1.))
            .unwrap_or_default();
        let offset = flip_offset(
            super::Clock::Element,
            self.id.clone(),
            jump,
            FLIP,
            window,
            cx,
        );
        prepaint_gliding(offset, window, |window| self.child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}
