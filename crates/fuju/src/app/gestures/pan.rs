//! Offer a pan before choosing a scroll owner. Once accepted, the same
//! listener phase receives every subsequent move, even outside its bounds.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Owner {
    pub node: NodeId,
    capture: bool,
}

impl Owner {
    pub fn send(self, app: &mut App, phase: Touch, origin: Point, position: Point) {
        app.send(
            self.node,
            &Event::Pan {
                phase,
                origin,
                travel: position - origin,
            },
            self.capture,
        );
    }
}

impl App {
    pub(super) fn offer_pan(
        &mut self,
        path: &[NodeId],
        origin: Point,
        travel: Point,
    ) -> Option<Owner> {
        let start = Event::Pan {
            phase: Touch::Start,
            origin,
            travel,
        };
        self.pointer.target = path.first().copied();
        self.pointer.prevent = false;
        let claimed = path
            .iter()
            .rev()
            .map(|&node| Owner {
                node,
                capture: true,
            })
            .chain(path.iter().map(|&node| Owner {
                node,
                capture: false,
            }))
            .find(|owner| self.send(owner.node, &start, owner.capture) || self.pointer.prevent);
        self.pointer.target = None;
        self.pointer.prevent = false;
        claimed
    }

    pub(in crate::app) fn cancel_inactive_pan(&mut self) -> bool {
        let owner = self.pointer.primary.as_ref().and_then(|p| p.pan);
        if let Some(owner) = owner
            && (!self.available(owner.node) || !self.in_scope(owner.node))
        {
            self.cancel_contacts();
            return true;
        }
        false
    }
}
