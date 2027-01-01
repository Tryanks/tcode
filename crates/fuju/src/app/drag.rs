//! Local typed drag data stays with the window for the duration of a gesture.
//! It can outlive the source row when a virtual list scrolls.
use super::*;
use std::{any::Any, fmt, path::PathBuf, rc::Rc};

#[derive(Clone)]
pub struct DragData(Rc<dyn Any>);
impl DragData {
    pub fn new<T: 'static>(value: T) -> Self {
        Self(Rc::new(value))
    }
    pub fn get<T: 'static>(&self) -> Option<&T> {
        self.0.downcast_ref()
    }
}
impl fmt::Debug for DragData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("DragData")
            .field(&self.0.as_ref().type_id())
            .finish()
    }
}
impl PartialEq for DragData {
    fn eq(&self, b: &Self) -> bool {
        Rc::ptr_eq(&self.0, &b.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragPhase {
    Enter,
    Over,
    Leave,
    Drop,
}

pub(crate) type DragSource = Box<dyn FnMut(&mut Cx, Point) -> Option<DragData>>;

impl View<'_> {
    /// Start a drag after the pointer moves past the threshold, or after a
    /// held touch. The callback receives the grab point in local coordinates.
    pub fn drag_source<T: 'static>(
        self,
        mut start: impl FnMut(&mut Cx, Point) -> Option<T> + 'static,
    ) -> Self {
        self.tree.borrow_mut().nodes[self.id].drag_source =
            Some(Box::new(move |cx, p| start(cx, p).map(DragData::new)));
        self
    }
    /// Consume a matching payload on release. Returning false lets the
    /// enclosing drop target decide.
    pub fn on_drop<T: 'static>(
        self,
        mut drop: impl FnMut(&mut Cx, &T, Point) -> bool + 'static,
    ) -> Self {
        self.on_event(move |cx, e| {
            let Event::Drag {
                phase,
                position,
                data,
            } = e
            else {
                return false;
            };
            data.get::<T>().is_some_and(|v| match phase {
                DragPhase::Over => true,
                DragPhase::Drop => drop(cx, v, *position),
                _ => false,
            })
        })
    }
}

#[derive(Default)]
pub(super) struct DragState {
    pub candidate: Option<(NodeId, Point)>,
    active: Option<Active>,
}
struct Active {
    source: Option<NodeId>,
    data: DragData,
    path: Vec<NodeId>,
    position: Point,
}

impl App {
    /// Borrow the payload for the drag currently over this window.
    pub fn drag_data(&self) -> Option<&DragData> {
        self.drag.active.as_ref().map(|active| &active.data)
    }
    pub(super) fn prepare_drag(&mut self, path: &[NodeId], position: Point) {
        let tree = self.tree.borrow();
        self.drag.candidate = path
            .iter()
            .find(|&&id| tree.nodes[id].drag_source.is_some())
            .map(|&id| (id, position));
    }
    pub(super) fn start_drag(&mut self, position: Point, held: bool) -> bool {
        let Some((source, start)) = self.drag.candidate else {
            return false;
        };
        let delta = position - start;
        if !held && delta.x.hypot(delta.y) < self.gesture_settings().click_distance {
            return false;
        }
        self.drag.candidate = None;
        if !self.available(source) || !self.in_scope(source) {
            return false;
        }
        let data = {
            let mut t = self.tree.borrow_mut();
            let n = &mut t.nodes[source];
            let grab = n.world.inverse().unwrap_or_default().point(start);
            self.rt
                .run(n.scope, |cx| n.drag_source.as_mut().unwrap()(cx, grab))
        };
        let Some(data) = data else { return false };
        self.cancel_press();
        self.drag.active = Some(Active {
            source: Some(source),
            data,
            path: vec![],
            position,
        });
        self.tree.borrow_mut().changed = true;
        true
    }
    pub(super) fn drag_move(&mut self, position: Point) -> bool {
        let target = self
            .hit_test(position)
            .filter(|&id| self.available(id) && self.in_scope(id));
        let path = self.path(target);
        let Some(active) = &mut self.drag.active else {
            return false;
        };
        active.position = position;
        let data = active.data.clone();
        let previous = std::mem::replace(&mut active.path, path.clone());
        let event = |phase| Event::Drag {
            phase,
            position,
            data: data.clone(),
        };
        for &id in &previous {
            if !path.contains(&id) {
                self.send(id, &event(DragPhase::Leave), false);
            }
        }
        for &id in path.iter().rev() {
            if !previous.contains(&id) {
                self.send(id, &event(DragPhase::Enter), false);
            }
        }
        self.route(&path, &event(DragPhase::Over))
    }
    pub(super) fn finish_drag(&mut self, position: Option<Point>) -> bool {
        self.drag.candidate = None;
        let Some(active) = self.drag.active.take() else {
            return false;
        };
        let accepted = if let Some(position) = position {
            let target = self
                .hit_test(position)
                .filter(|&id| self.available(id) && self.in_scope(id));
            self.route(
                &self.path(target),
                &Event::Drag {
                    phase: DragPhase::Drop,
                    position,
                    data: active.data.clone(),
                },
            )
        } else {
            false
        };
        for id in active.path {
            self.send(
                id,
                &Event::Drag {
                    phase: DragPhase::Leave,
                    position: position.unwrap_or(active.position),
                    data: active.data.clone(),
                },
                false,
            );
        }
        let finished = Event::DragFinished { accepted };
        let root = self.tree.borrow().root;
        self.send(root, &finished, true);
        if let Some(id) = active.source {
            self.send(id, &finished, false);
        }
        self.tree.borrow_mut().changed = true;
        accepted
    }
    /// End the current drag without dropping its payload.
    pub fn cancel_drag(&mut self) {
        if self.rt.is_failed() {
            return;
        }
        self.finish_drag(None);
        self.flush();
    }
    /// Native file drags use a `Vec<PathBuf>` payload. A web host may pass
    /// its own typed file handles instead.
    /// Returns true when a target accepts this payload during hover.
    pub fn drag_external(&mut self, data: DragData, position: Point) -> bool {
        if !self.begin_input() {
            return false;
        }
        if self
            .drag
            .active
            .as_ref()
            .is_some_and(|a| a.source.is_some())
        {
            self.finish_drag(None);
        }
        self.pointer.locate(position, PointerKind::Mouse);
        if let Some(active) = &mut self.drag.active {
            active.data = data;
        } else {
            self.drag.active = Some(Active {
                source: None,
                data,
                path: vec![],
                position,
            });
        }
        let accepted = self.drag_move(position);
        self.flush();
        accepted
    }
    /// Offer a host-provided payload at a window position and report whether the drop was
    /// accepted.
    pub fn drop_external(&mut self, data: DragData, position: Point) -> bool {
        if self.rt.is_failed() {
            return false;
        }
        self.drag_external(data, position);
        let accepted = self.finish_drag(Some(position));
        self.flush();
        accepted
    }
    /// Offer file paths as drag data, falling back to [Event::Files] if no drop target accepts
    /// them.
    pub fn drop_files(&mut self, files: Vec<PathBuf>, position: Point) -> bool {
        if self.rt.is_failed() {
            return false;
        }
        if self.drop_external(DragData::new(files.clone()), position) {
            return true;
        }
        let target = self
            .hit_test(position)
            .filter(|&id| self.available(id) && self.in_scope(id));
        let handled = self.route(&self.path(target), &Event::Files(files));
        self.flush();
        handled
    }
}
