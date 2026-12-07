use std::{
    cell::{Cell, RefCell},
    hash::{DefaultHasher, Hash, Hasher as _},
    rc::Rc,
};

use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Stateful, Styled as _, Window, div, prelude::FluentBuilder as _,
};
use gpui_base::motion::{Presence, PresencePhase};

const GLIDE: std::time::Duration = std::time::Duration::from_millis(200);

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
    id: ElementId,
    current: K,
    layers: Vec<(K, f32)>,
}

impl<K: Clone + Eq + Hash> Scene<K> {
    pub(crate) fn sample(
        &mut self,
        id: impl Into<ElementId>,
        current: K,
        window: &mut Window,
        cx: &mut App,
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
                ElementId::NamedChild(
                    std::sync::Arc::new(id.clone()),
                    format!("scene-{}", layer.generation).into(),
                ),
                index <= at,
            )
            .transition(gpui_base::motion::Transition::new(GLIDE))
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
    pub(crate) fn unshared(&self, scene: &K, shares: impl Fn(&K) -> bool) -> f32 {
        self.layers
            .iter()
            .skip_while(|(key, _)| key != scene)
            .skip(1)
            .filter(|(above, _)| !shares(above))
            .map(|(_, opacity)| 1. - opacity)
            .product()
    }

    pub(crate) fn scenes(&self) -> impl Iterator<Item = &K> {
        self.layers.iter().map(|(key, _)| key)
    }

    pub(crate) fn render(self, scenes: impl IntoIterator<Item = AnyElement>) -> Stateful<Div> {
        let id = self.id;
        div().id(id.clone()).relative().size_full().children(
            self.layers
                .into_iter()
                .zip(scenes)
                .map(|((key, opacity), content)| {
                    let mut hasher = DefaultHasher::new();
                    key.hash(&mut hasher);
                    let leaving = key != self.current;
                    div()
                        .id((id.clone(), format!("scene-layer-{}", hasher.finish())))
                        .absolute()
                        .inset_0()
                        .opacity(opacity)
                        .child(content)
                        .when(leaving, |el| el.child(super::shield()))
                        .into_any_element()
                }),
        )
    }
}

#[derive(Clone, Default)]
pub(crate) struct Epoch(Rc<EpochState>);

#[derive(Default)]
struct EpochState {
    shown: RefCell<Option<SharedString>>,
    count: Cell<u64>,
}

impl Epoch {
    pub(crate) fn show(&self, what: Option<&str>) -> bool {
        let mut shown = self.0.shown.borrow_mut();
        if shown.as_deref() == what {
            return false;
        }
        *shown = what.map(|what| SharedString::from(what.to_owned()));
        self.0.count.set(self.0.count.get() + 1);
        true
    }

    pub(crate) fn restart(&self) {
        self.0.count.set(self.0.count.get() + 1);
    }

    pub(crate) fn id(&self, id: impl Into<ElementId>) -> ElementId {
        ElementId::NamedChild(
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
