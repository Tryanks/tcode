use crate::motion::STEP;
use crate::ui_prelude::*;
use std::{cell::RefCell, collections::HashSet, rc::Rc};

use crate::session::{Subscription, WeakModel};
use fuju::{Point, Rect};

use crate::motion::Curve;

use super::{
    LIFT, child_id,
    keyed::{FlipBounds, flip_offset},
};

type Content = Rc<dyn Fn(f32, &mut Surface, &mut ClientUi) -> Widget>;

pub(crate) fn refresh(cx: &mut ClientUi) {
    if let Some(host) = cx
        .try_global::<WeakModel<Layer>>()
        .and_then(WeakModel::upgrade)
    {
        cx.invalidate(host.id());
    }
}

pub(crate) fn lift(
    key: impl Into<SmolStr>,
    grab: Point,
    content: impl Fn(f32, &mut Surface, &mut ClientUi) -> Widget + 'static,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let key = key.into();
    if let Some(host) = host(window, cx) {
        let pointer = window.mouse_position();
        host.update(cx, |host, cx| {
            for ghost in &mut host.ghosts {
                ghost.release();
            }
            let (at, width) = match host.slots.get(&key) {
                Some(slot) => (slot.origin(), Some(slot.width)),
                None => (pointer - grab, None),
            };
            host.ghosts.push(Ghost {
                id: host.next,
                key,
                content: Rc::new(content),
                grab: pointer - at,
                width,
                at,
                flight: Flight::Carried,
                fresh: true,
                shown: 1.,
            });
            host.next += 1;
            cx.changed();
        });
    }
}

pub(crate) fn land_in(bounds: Rect, window: &mut Surface, cx: &mut ClientUi) {
    let Some(host) = host(window, cx) else {
        return;
    };
    host.update(cx, |host, cx| {
        if let Some(ghost) = host.ghosts.last_mut()
            && matches!(
                ghost.flight,
                Flight::Carried | Flight::Landing { into: None, .. }
            )
        {
            ghost.flight = Flight::Landing {
                into: Some(bounds),
                toward: None,
            };
            cx.changed();
        }
    });
}

pub(crate) fn slot(
    key: impl Into<SmolStr>,
    element: impl IntoWidget,
    window: &Surface,
    cx: &ClientUi,
) -> Widget {
    let key = key.into();
    let Some(host) = host(window, cx) else {
        return element.widget();
    };
    let host = host.read(cx);
    let cover = host
        .ghosts
        .iter()
        .rev()
        .find(|ghost| ghost.key == key)
        .map(Ghost::cover);
    let slots = host.slots.clone();
    let seen = host.seen.clone();
    block()
        .when_some(cover, |slot, opacity| slot.opacity(opacity))
        .child(element)
        .widget()
        .positioned(move |at, _, _| {
            slots.measure(&key, at.placement_offset, at.bounds());
            seen.borrow_mut().insert(key.clone());
        })
}

pub(crate) fn lifted<E: Decorate>(el: E, lift: f32) -> E {
    let mut el = el.shadow_lg();
    for shadow in &mut el.style().props.shadows {
        shadow.color = shadow.color.opacity(lift);
    }
    el
}

fn host(_: &Surface, cx: &ClientUi) -> Option<Model<Layer>> {
    cx.try_global::<WeakModel<Layer>>()?.upgrade()
}

pub(crate) struct DragGhosts {
    layer: Model<Layer>,
    _layer_changed: Subscription,
}

struct Layer {
    ghosts: Vec<Ghost>,
    next: u64,
    slots: FlipBounds,
    seen: Rc<RefCell<HashSet<SmolStr>>>,
}

struct Ghost {
    id: u64,
    key: SmolStr,
    content: Content,
    grab: Point,
    width: Option<f32>,
    at: Point,
    flight: Flight,
    fresh: bool,
    shown: f32,
}

enum Flight {
    Carried,
    Landing {
        into: Option<Rect>,
        toward: Option<(Toward, Point)>,
    },
}

#[derive(Clone, Copy)]
enum Toward {
    Rect,
    Slot,
    Here,
}

impl Ghost {
    fn release(&mut self) {
        if matches!(self.flight, Flight::Carried) {
            self.flight = Flight::Landing {
                into: None,
                toward: None,
            };
        }
    }

    fn cover(&self) -> f32 {
        match self.flight {
            Flight::Carried => 0.,
            Flight::Landing { .. } => 1. - self.shown,
        }
    }
}

impl DragGhosts {
    pub(crate) fn new(_: &mut Surface, cx: &mut ModelCx<Self>) -> Self {
        let layer = cx.model(|_| Layer {
            ghosts: Vec::new(),
            next: 0,
            slots: FlipBounds::default(),
            seen: Rc::default(),
        });
        cx.set_global(layer.downgrade());
        Self {
            _layer_changed: cx.observe(&layer, |_, _, cx| cx.changed()),
            layer,
        }
    }
}

impl Component for DragGhosts {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let layer = self.layer.read(cx);
        let seen = std::mem::take(&mut *layer.seen.borrow_mut());
        layer.slots.retain(|key| seen.contains(key));
        if layer.ghosts.is_empty() {
            return block().absolute().top(0.0).left(0.0).size(0.0).widget();
        }
        self.layer.update(cx, |layer, cx| layer.view(window, cx))
    }
}

impl Layer {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        if !cx.has_active_drag() {
            for ghost in &mut self.ghosts {
                ghost.release();
            }
        }
        let pointer = window.mouse_position();
        let mut drawn = Vec::with_capacity(self.ghosts.len());
        let slots = self.slots.clone();
        self.ghosts.retain_mut(|ghost| {
            let id = ViewKey::from(("drag-ghost", ghost.id as usize));
            let lift_id = child_id(&id, "lift");
            if std::mem::take(&mut ghost.fresh) {
                crate::motion::step(lift_id.clone(), 0f32, window, cx);
            }
            let carried = matches!(ghost.flight, Flight::Carried);
            let (lift, landed) = super::Clock::Element.glide(
                lift_id,
                if carried { 1f32 } else { 0. },
                &Curve::STEP,
                window,
                cx,
            );
            let slot = slots.get(&ghost.key);
            if let Some(slot) = slot {
                ghost.width = Some(slot.width);
            }
            let (at, shown, rest) = match &mut ghost.flight {
                Flight::Carried => {
                    flip_offset(
                        super::Clock::Element,
                        child_id(&id, "flight"),
                        Point::default(),
                        STEP,
                        window,
                        cx,
                    );
                    (pointer - ghost.grab, 1., false)
                }
                Flight::Landing { into, toward } => {
                    let (heading, target) = match (*into, slot) {
                        (Some(rect), _) => (Toward::Rect, rect.center() - ghost.grab),
                        (None, Some(slot)) => (Toward::Slot, slot.origin()),
                        (None, None) => (Toward::Here, toward.map_or(ghost.at, |(_, last)| last)),
                    };
                    let jump = toward.map_or(ghost.at, |(_, last)| last) - target;
                    *toward = Some((heading, target));
                    let offset = flip_offset(
                        super::Clock::Element,
                        child_id(&id, "flight"),
                        jump,
                        STEP,
                        window,
                        cx,
                    );
                    let shown = match heading {
                        Toward::Slot => (lift * 2.).min(1.),
                        Toward::Rect | Toward::Here => lift,
                    };
                    let settled = lift <= 0. && landed && offset == Point::default();
                    (target + offset, shown, settled)
                }
            };
            if rest {
                return false;
            }
            ghost.at = at;
            ghost.shown = shown;
            let key = ghost.key.clone();
            let content = (ghost.content)(lift, window, cx);
            drawn.push(
                block()
                    .pointer_events(fuju::PointerEvents::None)
                    .id(id)
                    .dbg(format!("drag-ghost-{key}"))
                    .absolute()
                    .left(at.x)
                    .top(at.y - LIFT / 2. * lift)
                    .when_some(ghost.width, |ghost, width| ghost.width(width))
                    .opacity(shown)
                    .child(content),
            );
            true
        });
        block()
            .absolute()
            .top(0.0)
            .left(0.0)
            .size(0.0)
            .children(drawn)
            .widget()
    }
}
