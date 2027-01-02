use crate::motion::STEP;
use crate::ui_prelude::*;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

use crate::scene::RowList;
use fuju::Point;

use super::keyed::flip_offset;

#[derive(Clone, Default)]
pub(crate) struct ListFlip(Rc<RefCell<HashMap<usize, Point>>>);

impl ListFlip {
    pub(crate) fn replace<K: PartialEq>(
        &self,
        list: &RowList,
        old: impl Fn(usize) -> Option<K>,
        new: &[K],
        window: &mut Surface,
    ) {
        let mut from = self.0.borrow_mut();
        from.clear();
        let bottom = list.viewport().bottom();
        for index in list.top().index..list.len() {
            let Some(bounds) = list.bounds_for_item(index) else {
                break;
            };
            if bounds.y >= bottom {
                break;
            }
            if let Some(at) = old(index).and_then(|key| new.iter().position(|new| *new == key)) {
                from.insert(at, bounds.origin());
            }
        }
        drop(from);
        let flip = self.clone();
        window.next_frame(move |_, _| flip.0.borrow_mut().clear());
    }

    pub(crate) fn row(
        &self,
        index: usize,
        id: impl Into<crate::scene::ViewKey>,
        child: impl IntoWidget,
    ) -> Widget {
        let id = id.into();
        let from = self.clone();
        let child = child.widget();
        Widget::build(move |window, _| {
            let motion = window.remember::<super::owned::Owned>(id);
            child.positioned(move |at, window, cx| {
                let jump = from
                    .0
                    .borrow_mut()
                    .remove(&index)
                    .map(|previous| previous - at.bounds().origin())
                    .filter(|jump| jump.x.abs() >= 1. || jump.y.abs() >= 1.)
                    .unwrap_or_default();
                if jump != Point::ZERO {
                    flip_offset(motion.clock(), "row", Point::ZERO, STEP, window, cx);
                }
                at.translate(flip_offset(motion.clock(), "row", jump, STEP, window, cx));
            })
        })
    }
}
