use crate::motion::STEP;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui::{AnyElement, IntoElement, ListState, Pixels, Point, Window, px};

use super::keyed::{flip_offset, prepaint_gliding};
use super::wrap_prepaint;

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
        id: impl Into<gpui::ElementId>,
        child: impl IntoElement,
    ) -> AnyElement {
        let id = id.into();
        let from = self.clone();
        wrap_prepaint(
            Some(id.clone()),
            child.into_any_element(),
            move |_, bounds, child, window, cx| {
                let jump = from
                    .0
                    .borrow_mut()
                    .remove(&index)
                    .map(|was| was - bounds.origin)
                    .filter(|jump| jump.x.abs() >= px(1.) || jump.y.abs() >= px(1.))
                    .unwrap_or_default();
                let offset = flip_offset(super::Clock::Element, id.clone(), jump, STEP, window, cx);
                prepaint_gliding(offset, window, |window| {
                    child.as_mut().expect("child").prepaint(window, cx)
                });
            },
        )
    }
}
