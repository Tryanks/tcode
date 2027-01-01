use crate::motion::STEP;
use crate::ui_prelude::*;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

use crate::motion::Instant;

use fuju::{Point, Rect};

#[derive(Clone, Default)]
pub(crate) struct SharedMoves {
    moves: Rc<RefCell<Moves>>,
    scene: super::InScene,
}

#[derive(Default)]
struct Moves {
    frame: u64,
    clip: Option<Rect>,
    placed: HashMap<SmolStr, Placed>,
}

struct Placed {
    site: SmolStr,
    bounds: Option<Rect>,
    frame: u64,
    travel: Option<Travel>,
}

#[derive(Clone)]
struct Travel {
    from_site: SmolStr,
    from: Point,
    offset: Option<Point>,
    at: Instant,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Transit {
    pub(crate) from: SmolStr,
    pub(crate) progress: f32,
}

impl SharedMoves {
    pub(crate) fn in_scene(epoch: &super::Epoch) -> Self {
        Self {
            moves: Rc::default(),
            scene: super::InScene::new(epoch),
        }
    }

    fn moves(&self) -> std::cell::RefMut<'_, Moves> {
        let mut moves = self.moves.borrow_mut();
        if self.scene.entered() {
            moves.placed.clear();
        }
        moves
    }

    pub(crate) fn begin_frame(&self, clip: Rect, cx: &ClientUi) {
        let now = cx.clock().now();
        let mut moves = self.moves();
        moves.frame += 1;
        moves.clip = Some(clip);
        let frame = moves.frame;
        moves.placed.retain(|_, placed| {
            placed.frame + 2 >= frame
                || placed
                    .travel
                    .as_ref()
                    .is_some_and(|travel| !settled(travel, now))
        });
    }

    pub(crate) fn arrive(&self, key: &SmolStr, site: &SmolStr, cx: &ClientUi) -> Option<Transit> {
        let now = cx.clock().now();
        let reduce = cx.reduce_motion();
        let mut moves = self.moves();
        let frame = moves.frame;
        let placed = moves.placed.entry(key.clone()).or_insert_with(|| Placed {
            site: site.clone(),
            bounds: None,
            frame,
            travel: None,
        });
        if placed.site != *site {
            let from = placed
                .bounds
                .filter(|_| placed.frame + 1 == frame && !reduce)
                .map(|bounds| {
                    let drawn = placed
                        .travel
                        .as_ref()
                        .and_then(|travel| Some(travel.offset? * (1. - progress(travel, now))))
                        .unwrap_or_default();
                    bounds.origin() + drawn
                });
            placed.travel = from.map(|from| Travel {
                from_site: placed.site.clone(),
                from,
                offset: None,
                at: now,
            });
            placed.site = site.clone();
        }
        placed.frame = frame;
        if placed
            .travel
            .as_ref()
            .is_some_and(|travel| settled(travel, now))
        {
            placed.travel = None;
        }
        placed.travel.as_ref().map(|travel| Transit {
            from: travel.from_site.clone(),
            progress: progress(travel, now),
        })
    }

    pub(crate) fn departed(&self, key: &SmolStr, site: &SmolStr) -> bool {
        let moves = self.moves();
        moves
            .placed
            .get(key)
            .is_some_and(|placed| placed.site != *site && placed.frame + 1 >= moves.frame)
    }

    pub(crate) fn element(&self, key: impl Into<SmolStr>, child: impl IntoWidget) -> Widget {
        let key = key.into();
        let moves = self.clone();
        child.widget().positioned(move |at, window, cx| {
            let bounds = at.bounds();
            let now = cx.clock().now();
            let (travel, clip) = {
                let mut moves = moves.moves();
                let clip = moves.clip;
                let travel = moves.placed.get_mut(&key).and_then(|placed| {
                    placed.bounds = Some(bounds);
                    let travel = placed.travel.as_mut()?;
                    let offset = *travel.offset.get_or_insert(travel.from - bounds.origin());
                    Some(offset * (1. - progress(travel, now)))
                });
                (travel, clip)
            };
            if let Some(offset) = travel
                && offset != Point::ZERO
            {
                window.request_animation_frame();
                at.translate(offset);
                if let Some(clip) = clip {
                    at.clip = clip;
                }
            }
        })
    }
}

fn progress(travel: &Travel, now: Instant) -> f32 {
    crate::motion::Curve::STEP.progress(now.saturating_duration_since(travel.at))
}

fn settled(travel: &Travel, now: Instant) -> bool {
    now.saturating_duration_since(travel.at) >= STEP
}
