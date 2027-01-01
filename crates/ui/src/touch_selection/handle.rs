use crate::ui_prelude::*;
use std::rc::Rc;

use fuju::{Point, Touch};

use crate::scene::Control;
use crate::touch_selection::{SelectionEdge, TouchHandle};

use super::TouchSelectionLayout;

pub(crate) type SnapshotSource = Rc<dyn Fn(&Surface, &ClientUi) -> Option<TouchSelectionLayout>>;
pub(crate) type DragHandler = Rc<dyn Fn(SelectionEdge, Touch, Point, &mut Surface, &mut ClientUi)>;

pub(crate) struct SelectionHandles {
    id: crate::scene::ViewKey,
    source: SnapshotSource,
    on_drag: DragHandler,
}

impl SelectionHandles {
    pub(crate) fn new(
        id: impl Into<crate::scene::ViewKey>,
        source: SnapshotSource,
        on_drag: DragHandler,
    ) -> Self {
        Self {
            id: id.into(),
            source,
            on_drag,
        }
    }
}

impl Control for SelectionHandles {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let mut host = block().id(self.id).absolute().size(0.);
        let Some(snapshot) = (self.source)(window, cx).filter(|s| !s.is_empty()) else {
            return host;
        };
        for edge in [SelectionEdge::Start, SelectionEdge::End] {
            if !snapshot.is_edge_visible(edge) {
                continue;
            }
            let caret = snapshot.edge(edge);
            let bounds = TouchHandle::hit_bounds(edge, caret);
            let color = cx.theme().primary;
            let drag = self.on_drag.clone();
            let handle = block()
                .id(if edge == SelectionEdge::Start {
                    "start"
                } else {
                    "end"
                })
                .popup(crate::overlay::floating(
                    fuju::PopupMode::NonModal,
                    fuju::Placement::At(bounds.origin()),
                ))
                .width(bounds.width)
                .height(bounds.height)
                .on_input(false, move |event, info, w, cx| {
                    if let fuju::Event::Touch { phase, .. } = event {
                        drag(edge, *phase, info.position, w, cx);
                        cx.stop_propagation();
                    }
                })
                .child(
                    block()
                        .absolute()
                        .left(bounds.width / 2. - 1.)
                        .top(caret.y - bounds.y)
                        .width(2.)
                        .height(caret.height)
                        .background(color),
                )
                .child(
                    block()
                        .absolute()
                        .size(TouchHandle::EXTENT)
                        .round(TouchHandle::EXTENT / 2.)
                        .left((bounds.width - TouchHandle::EXTENT) / 2.)
                        .top((bounds.height - TouchHandle::EXTENT) / 2.)
                        .background(color),
                );
            host = host.child(handle);
        }
        host
    }
}
