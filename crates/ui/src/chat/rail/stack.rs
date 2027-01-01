use crate::ui_prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use fuju::{Element, LayoutChildren, Limits, Rect, Size};

pub(super) const MIN_BODY: f32 = 72.;

pub(super) struct StackCard {
    pub(super) chrome: Widget,
    pub(super) header: Widget,
    pub(super) body: Option<Widget>,
    pub(super) rigid: bool,
    pub(super) fit: Option<Fit>,
    pub(super) presence: f32,
    pub(super) scale: Option<Scale>,
}

pub(super) struct Scale {
    pub(super) full: f32,
    pub(super) min: f32,
    pub(super) height: Rc<Cell<Option<f32>>>,
}

impl Scale {
    pub(super) fn now(&self) -> f32 {
        self.height.get().unwrap_or(self.full)
    }
}

pub(super) struct Fit {
    pub(super) rows: Vec<SmolStr>,
    pub(super) edge: f32,
    pub(super) fitted: Rc<RefCell<Fitted>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Fitted {
    pub(super) rows: HashMap<SmolStr, f32>,
    pub(super) more: Option<f32>,
    pub(super) shown: Option<usize>,
}

impl Fit {
    const SLACK: f32 = 0.5;

    fn heights(&self, fitted: &Fitted) -> Option<Vec<f32>> {
        let laid_out = |key| fitted.rows.get(key).copied().filter(|row| *row > 0.);
        let shortest = self.rows.iter().filter_map(laid_out).reduce(f32::min)?;
        Some(
            self.rows
                .iter()
                .map(|key| laid_out(key).unwrap_or(shortest))
                .collect(),
        )
    }

    fn demand(&self, fitted: &Fitted, laid_out: f32) -> Demand {
        let Some(heights) = self.heights(fitted) else {
            return Demand {
                natural: laid_out,
                min: least(laid_out, false),
            };
        };
        let natural = self.edge + heights.iter().sum::<f32>();
        let first = heights[0];
        Demand {
            natural,
            min: natural.min(self.edge + first + fitted.more.unwrap_or(first)),
        }
    }

    fn fitting(&self, fitted: &Fitted, height: f32) -> usize {
        let Some(heights) = self.heights(fitted) else {
            return self.rows.len();
        };
        let room = height + Self::SLACK - self.edge;
        if heights.iter().sum::<f32>() <= room {
            return self.rows.len();
        }
        let room = room - fitted.more.unwrap_or(heights[0]);
        let mut taken = 0.;
        heights[..heights.len() - 1]
            .iter()
            .take_while(|row| {
                taken += **row;
                taken <= room
            })
            .count()
    }
}

pub(super) struct RailStack {
    pub(super) id: ViewKey,
    pub(super) cards: Vec<StackCard>,
    pub(super) gap: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Demand {
    natural: f32,
    min: f32,
}

impl Demand {
    fn at(&self, level: f32) -> f32 {
        level.min(self.natural).max(self.min)
    }
}

fn least(natural: f32, rigid: bool) -> f32 {
    if rigid {
        natural
    } else {
        natural.min(f32::from(MIN_BODY))
    }
}

fn allot(demands: &[Demand], presences: &[f32], room: f32) -> Vec<f32> {
    let room = room.max(0.);
    let taken = |height: &dyn Fn(&Demand) -> f32| -> f32 {
        demands
            .iter()
            .zip(presences)
            .map(|(demand, presence)| height(demand) * presence)
            .sum()
    };
    let natural = taken(&|demand| demand.natural);
    if natural <= room {
        return demands.iter().map(|demand| demand.natural).collect();
    }
    let floor = taken(&|demand| demand.min);
    if floor >= room {
        let scale = if floor > 0. { room / floor } else { 0. };
        return demands.iter().map(|demand| demand.min * scale).collect();
    }
    let at = |level: f32| taken(&|demand| demand.at(level));
    let mut stops: Vec<f32> = demands
        .iter()
        .flat_map(|demand| [demand.min, demand.natural])
        .collect();
    stops.sort_by(f32::total_cmp);
    let mut below = (0., at(0.));
    let mut level = stops.last().copied().unwrap_or(0.);
    for stop in stops {
        let taken = at(stop);
        if taken >= room {
            level = if taken > below.1 {
                below.0 + (room - below.1) * (stop - below.0) / (taken - below.1)
            } else {
                stop
            };
            break;
        }
        below = (stop, taken);
    }
    demands.iter().map(|demand| demand.at(level)).collect()
}

struct Layout {
    cards: Vec<Card>,
    gap: f32,
    changed: Rc<Cell<bool>>,
}

struct Card {
    chrome: usize,
    body: Option<usize>,
    rigid: bool,
    fit: Option<Fit>,
    presence: f32,
    scale: Option<Scale>,
}

impl crate::scene::Control for RailStack {
    fn compose(self, _: &mut Surface, _: &mut ClientUi) -> impl IntoWidget {
        let mut group = block().fill().id(self.id);
        let mut cards = Vec::with_capacity(self.cards.len());
        for StackCard {
            chrome,
            header,
            body,
            rigid,
            fit,
            presence,
            scale,
        } in self.cards
        {
            let index = group.children.len();
            group = group.child(chrome).child(header);
            let body = body.map(|widget| {
                group.children.push(widget);
                index + 2
            });
            cards.push(Card {
                chrome: index,
                body,
                rigid,
                fit,
                presence,
                scale,
            });
        }
        let changed = Rc::new(Cell::new(false));
        group
            .layout_children(Layout {
                cards,
                gap: self.gap,
                changed: changed.clone(),
            })
            .widget()
            .positioned(move |_, window, _| {
                if changed.take() {
                    window.request_animation_frame();
                }
            })
    }
}

impl Element for Layout {
    fn layout(&mut self, limits: Limits, children: &mut LayoutChildren) -> Size {
        let bounds = limits.min;
        if !children.is_final() {
            return bounds;
        }
        let width = bounds.width;
        let natural = Limits {
            min: Size::new(width, 0.),
            max: Size::new(width, f32::INFINITY),
        };
        let gap = f32::from(self.gap);
        let mut room = f32::from(bounds.height);
        let mut headers = Vec::with_capacity(self.cards.len());
        let mut demands = Vec::with_capacity(self.cards.len());
        let fitted: Vec<Option<Fitted>> = self
            .cards
            .iter()
            .map(|card| card.fit.as_ref().map(|fit| fit.fitted.borrow().clone()))
            .collect();
        for (card, fitted) in self.cards.iter_mut().zip(&fitted) {
            let presence = card.presence.clamp(0., 1.);
            let header = children.measure(card.chrome + 1, natural).height;
            let body = card
                .body
                .map_or(0., |body| children.measure(body, natural).height);
            room -= presence * (header + gap);
            headers.push(header);
            demands.push(match (&card.fit, fitted) {
                (Some(fit), Some(fitted)) => fit.demand(fitted, body),
                _ => Demand {
                    natural: body,
                    min: least(body, card.rigid),
                },
            });
        }
        let presences: Vec<f32> = self
            .cards
            .iter()
            .map(|card| card.presence.clamp(0., 1.))
            .collect();
        let mut lacking = demands
            .iter()
            .zip(&self.cards)
            .zip(&presences)
            .map(|((demand, card), presence)| {
                let min = match &card.scale {
                    Some(scale) => least(demand.natural + scale.full - scale.now(), card.rigid),
                    None => demand.min,
                };
                min * presence
            })
            .sum::<f32>()
            - room;
        for ((demand, card), presence) in demands.iter_mut().zip(&self.cards).zip(&presences) {
            let Some(scale) = &card.scale else {
                continue;
            };
            let give = if lacking > 0. && *presence > 0. {
                (lacking / presence).min(scale.full - scale.min).max(0.)
            } else {
                0.
            };
            lacking -= give * presence;
            let height = scale.full - give;
            demand.natural += height - scale.now();
            demand.min = least(demand.natural, card.rigid);
            if (height - scale.now()).abs() >= 0.5 {
                scale.height.set(Some(height));
                self.changed.set(true);
            }
        }
        let shares = allot(&demands, &presences, room);

        let mut top = 0.;
        for (index, card) in self.cards.iter_mut().enumerate() {
            let presence = presences[index];
            let header = headers[index];
            let shown = if presence > 0. { shares[index] } else { 0. };
            let full = header + shown;
            let height = full * presence;
            let card_bounds = Rect::new(0., top, width, height);
            if height > 0. {
                children.place(card.chrome, card_bounds);
                children.place_clipped(
                    card.chrome + 1,
                    Rect::new(0., top, width, header),
                    card_bounds,
                );
                if let Some(body) = card.body
                    && height > header
                {
                    let rect = Rect::new(0., top + header, width, shown);
                    children.place_clipped(body, rect, rect.intersection(card_bounds));
                }
            }
            if let (Some(fit), Some(began)) = (&card.fit, &fitted[index])
                && presence > 0.
            {
                let mut now = fit.fitted.borrow_mut();
                let rows = fit.fitting(&now, shown);
                if *now != *began || now.shown != Some(rows) {
                    now.shown = Some(rows);
                    self.changed.set(true);
                }
            }
            top += height + gap * presence;
        }
        bounds
    }
}
