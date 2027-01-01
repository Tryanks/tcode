//! Frame-driven movement for a held mouse button or a released finger.
use super::*;

impl App {
    pub(in crate::app) fn start_middle(&mut self, path: &[NodeId], position: Point) -> bool {
        if self.pointer.kind != PointerKind::Mouse
            || self.pressed.is_some()
            || self.drag_data().is_some()
        {
            return false;
        }
        let t = self.tree.borrow();
        for &target in path {
            let n = &t.nodes[target];
            if n.editor.is_some()
                || n.role == Role::TextInput
                || n.custom.as_ref().is_some_and(|e| e.text_input().is_some())
            {
                return false;
            }
            if let Some(origin) = PanOrigin::new(target, n, position) {
                self.pointer.middle = Some(origin);
                return true;
            }
        }
        false
    }

    pub(in crate::app) fn refresh_middle(&mut self) -> bool {
        let Some(origin) = self.pointer.middle else {
            return false;
        };
        let next = if self.available(origin.target) && self.in_scope(origin.target) {
            PanOrigin::new(
                origin.target,
                &self.tree.borrow().nodes[origin.target],
                origin.position,
            )
        } else {
            None
        };
        if next == Some(origin) {
            return false;
        }
        self.stop_motion();
        self.pointer.middle = next;
        if let Some(pan) = next {
            self.move_middle(pan);
        }
        true
    }

    pub(in crate::app) fn end_middle(&mut self) {
        if self.pointer.middle.take().is_some() {
            self.stop_motion();
        }
    }

    pub(in crate::app) fn move_middle(&mut self, pan: PanOrigin) {
        if pan.speed(self.pointer.position) == Point::ZERO {
            self.stop_motion();
        } else if self.pointer.motion.is_none() {
            let pointer = self.window().pointer();
            self.scroll_motion(pan.target, move |cx, dt| {
                let speed = pointer.get(cx).map(|p| pan.speed(p)).unwrap_or_default();
                (times(speed, dt.as_secs_f32().min(0.05)), true)
            });
        }
    }

    pub(in crate::app) fn cancel_scroll(&mut self) {
        self.stop_motion();
        self.pointer.middle = None;
    }

    fn stop_motion(&mut self) {
        if let Some(timer) = self.pointer.motion.take() {
            self.cancel_timer(timer);
            self.pointer.serial += 1;
        }
    }

    pub(super) fn fling(&mut self, node: NodeId, mut velocity: Point) {
        self.scroll_motion(node, move |_, dt| {
            let retain = (-5.8 * dt.as_secs_f32()).exp();
            let delta = times(velocity, (1. - retain) / 5.8);
            velocity = times(velocity, retain);
            (delta, distance(velocity) > 12.)
        });
    }
    fn scroll_motion(
        &mut self,
        node: NodeId,
        mut step: impl FnMut(&mut Cx, Duration) -> (Point, bool) + 'static,
    ) {
        let Some(scope) = self.tree.borrow().nodes.get(node).map(|n| n.scope) else {
            return;
        };
        self.stop_motion();
        let serial = self.pointer.serial;
        let queue = self.tree.borrow().requests;
        self.pointer.motion = Some(self.rt.run(scope, |cx| {
            cx.on_frame(move |cx, dt| {
                if dt.is_zero() {
                    return true;
                }
                let (delta, keep) = step(cx, dt);
                queue.update(cx, |q| {
                    q.push(ui::Request::ScrollMotion(node, serial, delta))
                });
                keep
            })
        }));
    }
    pub(in crate::app) fn apply_motion(&mut self, id: NodeId, serial: u64, delta: Point) {
        if serial != self.pointer.serial {
            return;
        }
        if self.available(id) && self.in_scope(id) {
            let mut t = self.tree.borrow_mut();
            let n = &mut t.nodes[id];
            if n.user_scroll && n.scroll_by(delta) != Point::ZERO {
                n.scroll_source = if self.pointer.middle.is_some() {
                    ScrollSource::MiddleButton
                } else {
                    ScrollSource::Touch
                };
                t.changed = true;
                return;
            }
        }
        self.stop_motion();
    }
}

impl PanOrigin {
    fn new(target: NodeId, node: &Node, position: Point) -> Option<Self> {
        (node.middle_scroll
            && node.user_scroll
            && node.effective_enabled
            && node.scrollable
            && node.scroll_max != Point::ZERO)
            .then_some(Self {
                target,
                position,
                horizontal: node.scroll_max.x > 0.,
                vertical: node.scroll_max.y > 0.,
            })
    }
    fn speed(self, pointer: Point) -> Point {
        let axis = |distance: f32, active| {
            if active {
                distance.signum() * (distance.abs() - 6.).max(0.) * 8.
            } else {
                0.
            }
        };
        let offset = pointer - self.position;
        Point::new(
            axis(offset.x, self.horizontal),
            axis(offset.y, self.vertical),
        )
    }
}
