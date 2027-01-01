use super::{ObserverId, Runtime, Value, ValueId};
use slotmap::SlotMap;
use std::{
    cell::{Cell, RefCell},
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    rc::Rc,
};

/// Read-only access during a binding or derived calculation.
/// A nested memo registers its own inputs, while the caller watches its output.
pub struct Rx {
    pub(super) world: u64,
    pub(super) values: SlotMap<ValueId, Value>,
    pub(super) graph: Graph,
}

#[derive(Default)]
pub(super) struct Signal {
    pub(super) producer: Cell<Option<ObserverId>>,
    revision: Cell<u64>,
    // Observer -> the last evaluation of that observer that read this signal.
    readers: RefCell<HashMap<ObserverId, u64>>,
    cleanup: Option<Box<dyn Fn()>>,
}

impl Signal {
    pub(super) fn cleanup(f: impl Fn() + 'static) -> Self {
        let mut s = Self::default();
        s.cleanup = Some(Box::new(f));
        s
    }

    fn advance(&self) {
        self.revision.set(self.revision.get() + 1);
    }
}

impl Drop for Signal {
    fn drop(&mut self) {
        if let Some(f) = self.cleanup.take() {
            f()
        }
    }
}

struct Dependency {
    signal: Rc<Signal>,
    revision: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Phase {
    Structure,
    Property,
    Effect,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    First,
    Clean,
    Check,
    Computing,
}

pub(super) type Job = Box<dyn FnMut(&mut Runtime, ObserverId)>;

enum Work {
    Memo {
        value: ValueId,
        refresh: fn(&Value, &Rx) -> bool,
    },
    Job {
        phase: Phase,
        run: Option<Job>,
    },
}

struct Observer {
    order: u64,
    work: Work,
    status: Cell<Status>,
    inputs: RefCell<Vec<Dependency>>,
    spare: RefCell<Vec<Dependency>>,
    evaluation: Cell<u64>,
    epoch: u64,
    runs: u32,
}

#[derive(Default)]
pub(super) struct Graph {
    observers: SlotMap<ObserverId, Observer>,
    active: Cell<Option<ObserverId>>,
    order: u64,
    pending: BinaryHeap<Reverse<(Phase, u64, ObserverId)>>,
    stack: Vec<ObserverId>,
}

type Same<T> = Box<dyn Fn(&T, &T) -> bool>;

pub(super) struct Memo<T> {
    pub(super) cache: RefCell<Option<T>>,
    compute: Box<dyn Fn(&Rx) -> T>,
    same: Same<T>,
}

impl<T: 'static> Memo<T> {
    pub(super) fn new(
        f: impl Fn(&Rx) -> T + 'static,
        same: impl Fn(&T, &T) -> bool + 'static,
    ) -> Self {
        Self {
            cache: RefCell::new(None),
            compute: Box::new(f),
            same: Box::new(same),
        }
    }

    fn refresh(value: &Value, rx: &Rx) -> bool {
        let memo = value.payload.downcast_ref::<Self>().unwrap();
        let next = (memo.compute)(rx);
        if memo
            .cache
            .borrow()
            .as_ref()
            .is_some_and(|old| (memo.same)(old, &next))
        {
            return false;
        }
        memo.cache.replace(Some(next));
        true
    }
}

impl Graph {
    fn insert(&mut self, work: Work) -> ObserverId {
        self.order += 1;
        self.observers.insert(Observer {
            order: self.order,
            work,
            status: Cell::new(Status::First),
            inputs: RefCell::default(),
            spare: RefCell::default(),
            evaluation: Cell::new(0),
            epoch: 0,
            runs: 0,
        })
    }

    pub(super) fn insert_memo<T: 'static>(&mut self, value: ValueId) -> ObserverId {
        self.insert(Work::Memo {
            value,
            refresh: Memo::<T>::refresh,
        })
    }

    pub(super) fn insert_job(&mut self, phase: Phase, run: Job) -> ObserverId {
        self.insert(Work::Job {
            phase,
            run: Some(run),
        })
    }

    pub(super) fn is_property(&self, id: ObserverId) -> bool {
        self.observers.get(id).is_some_and(|o| {
            matches!(
                o.work,
                Work::Job {
                    phase: Phase::Property,
                    ..
                }
            )
        })
    }

    pub(super) fn remove(&mut self, id: ObserverId) {
        if let Some(obs) = self.observers.remove(id) {
            for dep in obs.inputs.into_inner() {
                dep.signal.readers.borrow_mut().remove(&id);
            }
        }
    }

    pub(super) fn take(&mut self, id: ObserverId, epoch: u64) -> Option<Job> {
        let obs = self.observers.get_mut(id)?;
        if obs.epoch != epoch {
            obs.epoch = epoch;
            obs.runs = 0;
        }
        obs.runs += 1;
        assert!(
            obs.runs <= 100,
            "reactive cycle: observer {id:?} ran more than 100 times in a flush"
        );
        let Work::Job { run, .. } = &mut obs.work else {
            unreachable!()
        };
        Some(run.take().expect("recursive flush during a callback"))
    }

    pub(super) fn restore(&mut self, id: ObserverId, job: Job) {
        if let Some(obs) = self.observers.get_mut(id)
            && let Work::Job { run, .. } = &mut obs.work
        {
            *run = Some(job);
        }
    }

    pub(super) fn pop(&mut self) -> Option<ObserverId> {
        self.pending.pop().map(|Reverse((_, _, id))| id)
    }

    pub(super) fn has_jobs(&self) -> bool {
        !self.pending.is_empty()
    }
}

impl Rx {
    #[track_caller]
    pub(super) fn check(&self, world: u64) {
        assert_eq!(self.world, world, "handle belongs to a different runtime");
    }

    pub(super) fn tracking(&self) -> bool {
        self.graph.active.get().is_some()
    }

    pub(super) fn track(&self, signal: &Rc<Signal>) {
        if let Some(id) = self.graph.active.get() {
            let obs = &self.graph.observers[id];
            let stamp = obs.evaluation.get();
            if signal.readers.borrow_mut().insert(id, stamp) != Some(stamp) {
                obs.inputs.borrow_mut().push(Dependency {
                    signal: signal.clone(),
                    revision: signal.revision.get(),
                });
            }
        }
    }

    pub(super) fn compute<T>(&self, id: ObserverId, f: impl FnOnce(&Rx) -> T) -> T {
        let obs = &self.graph.observers[id];
        obs.status.set(Status::Computing);
        let stamp = obs.evaluation.get() + 1;
        obs.evaluation.set(stamp);
        obs.inputs.swap(&obs.spare);
        let parent = self.graph.active.replace(Some(id));
        let next = f(self);
        self.graph.active.set(parent);
        // Keep subscriptions that survived this computation. In particular,
        // repeatedly querying an absent key does not allocate a new source.
        for dep in obs.spare.borrow_mut().drain(..) {
            let mut readers = dep.signal.readers.borrow_mut();
            if readers.get(&id) != Some(&stamp) {
                readers.remove(&id);
            }
        }
        obs.status.set(Status::Clean);
        next
    }

    /// Mark the reachable graph once. Memos are only recalculated on demand.
    /// The heap runs structural parents before observers of disappearing rows.
    pub(super) fn changed(&mut self, signal: &Signal) {
        signal.advance();
        let graph = &mut self.graph;
        graph.stack.extend(signal.readers.borrow().keys().copied());
        while let Some(id) = graph.stack.pop() {
            let obs = &graph.observers[id];
            if obs.status.get() != Status::Clean {
                continue;
            }
            obs.status.set(Status::Check);
            match obs.work {
                Work::Job { phase, .. } => graph.pending.push(Reverse((phase, obs.order, id))),
                Work::Memo { value, .. } => {
                    graph
                        .stack
                        .extend(self.values[value].signal().readers.borrow().keys().copied());
                }
            }
        }
    }

    pub(super) fn needs_run(&self, id: ObserverId) -> bool {
        let Some(obs) = self.graph.observers.get(id) else {
            return false;
        };
        match obs.status.get() {
            Status::First => true,
            Status::Clean => false,
            Status::Computing => panic!("cyclic memo dependency at {id:?}"),
            Status::Check => {
                obs.status.set(Status::Computing);
                for dep in obs.inputs.borrow().iter() {
                    if let Some(upstream) = dep.signal.producer.get() {
                        self.refresh(upstream);
                    }
                    if dep.signal.revision.get() != dep.revision {
                        return true;
                    }
                }
                obs.status.set(Status::Clean);
                false
            }
        }
    }

    pub(super) fn refresh(&self, id: ObserverId) {
        if !self.needs_run(id) {
            return;
        }
        let Work::Memo { value, refresh } = self.graph.observers[id].work else {
            unreachable!()
        };
        let slot = &self.values[value];
        if self.compute(id, |rx| refresh(slot, rx)) {
            slot.signal().advance()
        }
    }
}
