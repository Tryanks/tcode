use crate::motion::STEP;
use crate::ui_prelude::*;
use std::{
    cell::{Cell, RefCell},
    hash::Hash,
    rc::Rc,
};

use crate::motion::{Presence, PresencePhase};
use crate::scene::Block;

pub(crate) struct Scene<K> {
    stack: Vec<Layer<K>>,
    generation: u64,
}

struct Layer<K> {
    key: K,
    generation: u64,
}

impl<K> Default for Scene<K> {
    fn default() -> Self {
        Self {
            stack: Vec::new(),
            generation: 0,
        }
    }
}

pub(crate) struct SceneFrame<K> {
    id: ViewKey,
    current: K,
    layers: Vec<(K, f32)>,
}

impl<K: Clone + Eq + Hash> Scene<K> {
    pub(crate) fn sample(
        &mut self,
        id: impl Into<ViewKey>,
        current: K,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> SceneFrame<K> {
        let id = id.into();
        if !self.stack.iter().any(|layer| layer.key == current) {
            self.generation += 1;
            self.stack.push(Layer {
                key: current.clone(),
                generation: self.generation,
            });
        }
        let at = self
            .stack
            .iter()
            .position(|layer| layer.key == current)
            .expect("pushed above");
        let mut layers = Vec::with_capacity(self.stack.len());
        let mut gone = Vec::new();
        for (index, layer) in self.stack.iter().enumerate() {
            if index == 0 {
                layers.push((layer.key.clone(), 1.));
                continue;
            }
            let sample = Presence::new(
                ViewKey::Child(
                    std::sync::Arc::new(id.clone()),
                    format!("scene-{}", layer.generation).into(),
                ),
                index <= at,
            )
            .transition(crate::motion::Curve::new(STEP))
            .sample(window, cx);
            match sample.phase {
                PresencePhase::Absent => gone.push(index),
                PresencePhase::Present => layers.push((layer.key.clone(), 1.)),
                PresencePhase::Entering | PresencePhase::Exiting => {
                    layers.push((layer.key.clone(), sample.progress))
                }
            }
        }
        for index in gone.into_iter().rev() {
            self.stack.remove(index);
        }
        if self.stack.last().is_some_and(|layer| layer.key == current)
            && layers
                .last()
                .is_some_and(|(key, opacity)| *key == current && *opacity >= 1.)
        {
            self.stack.drain(..self.stack.len() - 1);
            layers.drain(..layers.len() - 1);
        }
        SceneFrame {
            id,
            current,
            layers,
        }
    }
}

impl<K: Clone + Eq + Hash> SceneFrame<K> {
    pub(crate) fn scenes(&self) -> impl Iterator<Item = &K> {
        self.layers.iter().map(|(key, _)| key)
    }

    pub(crate) fn render(self, scenes: impl IntoIterator<Item = Widget>) -> Block {
        let id = self.id;
        block()
            .id(id.clone())
            .fill()
            .children(
                self.layers
                    .into_iter()
                    .zip(scenes)
                    .map(|((key, opacity), content)| {
                        let leaving = key != self.current;
                        kids!(block()
                        .id((id.clone(), format!("scene-layer-{}", crate::hash_key(&key))))
                        .fill_abs()
                        .opacity(opacity), content, if leaving => super::shield())
                        .widget()
                    }),
            )
    }
}

#[derive(Clone, Default)]
pub(crate) struct Epoch(Rc<EpochState>);

#[derive(Default)]
struct EpochState {
    shown: RefCell<Option<SmolStr>>,
    count: Cell<u64>,
}

impl Epoch {
    pub(crate) fn show(&self, what: Option<&str>) -> bool {
        let mut shown = self.0.shown.borrow_mut();
        if shown.as_deref() == what {
            return false;
        }
        *shown = what.map(|what| SmolStr::from(what.to_owned()));
        self.0.count.set(self.0.count.get() + 1);
        true
    }

    pub(crate) fn restart(&self) {
        self.0.count.set(self.0.count.get() + 1);
    }

    pub(crate) fn id(&self, id: impl Into<ViewKey>) -> ViewKey {
        ViewKey::Child(
            std::sync::Arc::new(id.into()),
            format!("scene-{}", self.count()).into(),
        )
    }

    fn count(&self) -> u64 {
        self.0.count.get()
    }
}

#[derive(Clone, Default)]
pub(crate) struct InScene(Option<(Epoch, Rc<Cell<u64>>)>);

impl InScene {
    pub(crate) fn new(epoch: &Epoch) -> Self {
        Self(Some((epoch.clone(), Rc::new(Cell::new(epoch.count())))))
    }

    pub(crate) fn entered(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|(epoch, seen)| seen.replace(epoch.count()) != epoch.count())
    }

    pub(crate) fn current(&self) -> bool {
        self.0
            .as_ref()
            .is_none_or(|(epoch, seen)| seen.get() == epoch.count())
    }
}
