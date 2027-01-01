//! A single-threaded dependency graph. Each runtime owns all state, memo values,
//! jobs and scopes. Handles name a particular slot generation in that runtime.
//!
//! Read operations track the current computation. Writes mark its dependants
//! for a later flush. Effects and event handlers can read their own writes,
//! including through chains of cached derived values.

mod graph;
mod input;
mod keyed;
mod tasks;
mod time;
pub use time::{Clock, Timer, Wait};

pub use graph::Rx;
pub use input::{Formula, Input, TextInput, bind};
pub use keyed::{EntryScope, KeyDelta, Keyed};
pub use tasks::Addr;

use graph::{Graph, Job, Phase, Signal};
use slotmap::{SlotMap, new_key_type};
use std::{
    any::Any,
    cell::{Cell, OnceCell},
    collections::BTreeSet,
    fmt,
    hash::{Hash, Hasher},
    marker::PhantomData,
    ops::{Deref, DerefMut},
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};
use tasks::Mailbox;

new_key_type! {
    struct OwnerId;
    struct ValueId;
    struct ObserverId;
    struct TaskId;
    struct InboxId;
}

static NEXT_WORLD: AtomicU64 = AtomicU64::new(1);

/// The lifetime of a mounted part of the application. An ID does not keep it alive.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ScopeId {
    world: u64,
    key: OwnerId,
}

type Cleanup = Box<dyn FnOnce(&mut Tx)>;

#[derive(Default)]
struct Scope {
    parent: Option<OwnerId>,
    // Teardown can run user destructors. Iteration by slot key keeps
    // identical scope histories reproducible even when slots are reused.
    children: BTreeSet<OwnerId>,
    values: Vec<ValueId>,
    observers: Vec<ObserverId>,
    tasks: BTreeSet<TaskId>,
    clock_owner: OnceCell<Rc<()>>,
    inboxes: BTreeSet<InboxId>,
    cleanup: Vec<Cleanup>,
}

/// A handle referred to an instance which has already left its owner.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Gone;

impl fmt::Display for Gone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the state owner has been disposed")
    }
}

impl std::error::Error for Gone {}

struct Value {
    payload: Box<dyn Any>,
    signal: OnceCell<Rc<Signal>>,
    derived: Option<ObserverId>,
    on_remove: Option<fn(&mut Runtime, &dyn Any)>,
}

impl Value {
    fn signal(&self) -> &Rc<Signal> {
        self.signal.get_or_init(Rc::default)
    }

    fn track(&self, rx: &Rx) {
        if rx.tracking() {
            rx.track(self.signal());
        }
    }
}

/// A subscription point for a model whose storage and mutation live outside
/// the runtime. Call track while reading the model, and invalidate after
/// writes, including removal. Ordinary state does both automatically.
///
/// One dependency can have readers in a single runtime at a time. The last
/// reader releases its subscription table, even if the model outlives the UI.
#[derive(Default)]
pub struct Dependency {
    current: std::cell::RefCell<(u64, std::rc::Weak<Signal>)>,
}

impl Dependency {
    /// Include this model in the current computation's dependencies.
    #[track_caller]
    pub fn track(&self, rx: &Rx) {
        if !rx.tracking() {
            return;
        }
        let mut current = self.current.borrow_mut();
        let signal = if let Some(signal) = current.1.upgrade() {
            rx.check(current.0);
            signal
        } else {
            let signal = Rc::new(Signal::default());
            *current = (rx.world, Rc::downgrade(&signal));
            signal
        };
        rx.track(&signal);
    }

    /// Schedule readers and make lazy projections see the new value immediately.
    #[track_caller]
    pub fn invalidate(&self, tx: &mut Tx) {
        let current = self.current.borrow();
        if let Some(signal) = current.1.upgrade() {
            tx.check(current.0);
            tx.runtime.changed(&signal);
        }
    }
}

type LocalSlot<T> = PhantomData<(Rc<()>, fn(T) -> T)>;

/// A read-only reference to a local value. Copying this handle never copies
/// the value or extends its lifetime. Use `try_with` when the owner can go away.
pub struct Read<T> {
    world: u64,
    id: ValueId,
    // Invariant in T and local to one UI thread, even for Send values.
    marker: LocalSlot<T>,
}

/// A writable local value. Give a child [State::read] to share just its contents.
pub struct State<T>(Read<T>);

macro_rules! handle {
    ($kind:ident) => {
        impl<T> Copy for $kind<T> {}
        impl<T> Clone for $kind<T> {
            fn clone(&self) -> Self {
                *self
            }
        }
        impl<T> PartialEq for $kind<T> {
            fn eq(&self, other: &Self) -> bool {
                self.identity() == other.identity()
            }
        }
        impl<T> Eq for $kind<T> {}
        impl<T> Hash for $kind<T> {
            fn hash<H: Hasher>(&self, hasher: &mut H) {
                self.identity().hash(hasher)
            }
        }
        impl<T> fmt::Debug for $kind<T> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_tuple(stringify!($kind))
                    .field(&self.identity())
                    .finish()
            }
        }
    };
}
handle!(Read);
handle!(State);

impl<T> Read<T> {
    fn identity(self) -> (u64, ValueId) {
        (self.world, self.id)
    }
}

impl<T> State<T> {
    fn identity(self) -> (u64, ValueId) {
        self.0.identity()
    }

    /// A handle with no write methods.
    pub fn read(self) -> Read<T> {
        self.0
    }
}

impl<T> Deref for State<T> {
    type Target = Read<T>;
    fn deref(&self) -> &Read<T> {
        &self.0
    }
}

impl<T: 'static> Read<T> {
    /// Reads a small copyable value and registers the dependency.
    #[track_caller]
    pub fn get(self, rx: &Rx) -> T
    where
        T: Copy,
    {
        self.with(rx, |value| *value)
    }

    /// Reads an owned copy. For large values prefer [Read::with].
    #[track_caller]
    pub fn cloned(self, rx: &Rx) -> T
    where
        T: Clone,
    {
        self.with(rx, T::clone)
    }

    /// Borrows the value only for the duration of the callback.
    /// Panics on use after disposal or with a different runtime.
    #[track_caller]
    pub fn with<R>(self, rx: &Rx, read: impl FnOnce(&T) -> R) -> R {
        self.try_with(rx, read).expect("read of disposed state")
    }

    /// Also subscribes to destruction. Once gone, this instance never returns.
    /// A keyed lookup is a better fit when a replacement should be observed.
    #[track_caller]
    pub fn try_with<R>(self, rx: &Rx, read: impl FnOnce(&T) -> R) -> Result<R, Gone> {
        rx.check(self.world);
        let value = rx.values.get(self.id).ok_or(Gone)?;
        if let Some(producer) = value.derived {
            rx.refresh(producer);
            value.track(rx);
            let memo = value.payload.downcast_ref::<graph::Memo<T>>().unwrap();
            Ok(read(memo.cache.borrow().as_ref().unwrap()))
        } else {
            value.track(rx);
            Ok(read(value.payload.downcast_ref::<T>().unwrap()))
        }
    }

    /// Projects a field for a single binding. This allocates no extra graph node.
    pub fn select<U, F>(self, f: F) -> Formula<U, impl Fn(&Rx) -> U + 'static>
    where
        F: Fn(&T) -> U + 'static,
    {
        bind(move |rx| self.with(rx, &f))
    }
}

impl<T: 'static> State<T> {
    /// Writes only if the value differs. Returns whether it changed.
    #[track_caller]
    pub fn set(self, tx: &mut Tx<'_>, value: T) -> bool
    where
        T: PartialEq,
    {
        if self.with(tx, |old| *old == value) {
            return false;
        }
        self.update(tx, |slot| *slot = value);
        true
    }

    /// Modifies the value and schedules its readers, without a comparison.
    #[track_caller]
    pub fn update<R>(self, tx: &mut Tx<'_>, edit: impl FnOnce(&mut T) -> R) -> R {
        self.try_update(tx, edit).expect("write to disposed state")
    }

    /// Modifies this exact instance if it still exists. Marks it changed before
    /// handing out a mutable reference, even when the edit returns an error.
    #[track_caller]
    pub fn try_update<R>(self, tx: &mut Tx<'_>, edit: impl FnOnce(&mut T) -> R) -> Result<R, Gone> {
        let runtime = &mut tx.runtime;
        runtime.rx.check(self.world);
        if let Some(signal) = runtime
            .rx
            .values
            .get(self.id)
            .ok_or(Gone)?
            .signal
            .get()
            .cloned()
        {
            runtime.changed(&signal);
        }
        Ok(edit(
            runtime.rx.values[self.id].payload.downcast_mut().unwrap(),
        ))
    }
}

/// Restricted write access. A batch defers delivery to observers but does not
/// roll back values on errors. No UI tree or platform call is exposed here.
pub struct Tx<'a> {
    runtime: &'a mut Runtime,
}

impl Deref for Tx<'_> {
    type Target = Rx;
    fn deref(&self) -> &Rx {
        &self.runtime.rx
    }
}

/// Event and task completion context, scoped to the owner of the callback.
pub struct Cx<'a> {
    tx: Tx<'a>,
    pub(crate) input: Option<crate::EventInfo>,
    pub(crate) key: Option<Rc<crate::KeyInput>>,
    pub(crate) capture: bool,
    pub(crate) prevent: bool,
    pub(crate) keep_focus: bool,
    scope: ScopeId,
}

impl<'a> Deref for Cx<'a> {
    type Target = Tx<'a>;
    fn deref(&self) -> &Self::Target {
        &self.tx
    }
}

impl DerefMut for Cx<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.tx
    }
}

impl Cx<'_> {
    /// Present only while handling routed input. The position is in window
    /// coordinates. Positions in the event itself are local to the receiver.
    pub fn event_info(&self) -> Option<crate::EventInfo> {
        self.input
    }
    /// The physical position, unmodified key and prospective text of the
    /// current key event. Also available to a bound action during dispatch.
    pub fn key_input(&self) -> Option<&crate::KeyInput> {
        self.key.as_deref()
    }
    /// Keep mouse movement and release routed to this receiver.
    pub fn capture_pointer(&mut self) {
        self.capture = true
    }
    /// During a primary pointer down, leave focus alone for this press.
    /// The pointer still captures and the release can still activate the
    /// target. An explicit focus request from a handler still takes effect.
    pub fn keep_focus_on_press(&mut self) {
        self.keep_focus = true
    }
    /// Suppress default handling without stopping other event listeners.
    pub fn prevent_default(&mut self) {
        self.prevent = true
    }
    /// Check whether the default behavior of the current event has been suppressed.
    pub fn default_prevented(&self) -> bool {
        self.prevent
    }
    /// Return the owner of this callback and the resources it creates.
    pub fn scope(&self) -> ScopeId {
        self.scope
    }

    /// Groups writes with no UI access. The caller may use the result to run
    /// platform commands once the mutable borrow of the model is over.
    pub fn batch<R>(&mut self, f: impl FnOnce(&mut Tx<'_>) -> R) -> R {
        f(&mut self.tx)
    }
}

/// One UI owner and its dependency graph. All entry points are synchronous
/// except work explicitly posted to an [Addr] or scheduled by [Runtime::task].
pub struct Runtime {
    rx: Rx,
    scopes: SlotMap<OwnerId, Scope>,
    root: ScopeId,
    mailbox: Mailbox,
    timers: Rc<time::Timers>,
    failed: Cell<bool>,
    flushing: bool,
    epoch: u64,
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.mailbox.close();
        // A host may already be unwinding a callback outside our entry
        // points (e.g. building, measuring, or painting a custom element).
        if !self.is_failed() && !std::thread::panicking() {
            self.dispose_scope(self.root);
        }
    }
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

impl Runtime {
    pub fn new() -> Self {
        let world = NEXT_WORLD.fetch_add(1, Ordering::Relaxed);
        let mut scopes = SlotMap::with_key();
        let root = ScopeId {
            world,
            key: scopes.insert(Scope::default()),
        };
        Self {
            rx: Rx {
                world,
                values: SlotMap::with_key(),
                graph: Graph::default(),
            },
            scopes,
            root,
            mailbox: Mailbox::default(),
            timers: Default::default(),
            failed: Cell::new(false),
            flushing: false,
            epoch: 0,
        }
    }

    /// Stop all further application callbacks after an uncaught panic. A host
    /// catching a panic outside the runtime (such as in paint) should call this
    /// before dropping the affected runtime. Rust destructors still run.
    pub fn mark_failed(&self) {
        self.failed.set(true);
        self.mailbox.close();
        self.timers.close();
    }

    pub fn is_failed(&self) -> bool {
        self.failed.get()
    }

    fn finish<R>(&self, result: std::thread::Result<R>) -> R {
        result.unwrap_or_else(|payload| {
            // A panic may leave the graph partly updated. Do not reuse it.
            self.mark_failed();
            resume_unwind(payload)
        })
    }

    #[track_caller]
    pub(crate) fn enter<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        assert!(!self.is_failed(), "runtime has failed");
        let result = catch_unwind(AssertUnwindSafe(|| f(self)));
        self.finish(result)
    }

    pub fn root(&self) -> ScopeId {
        self.root
    }

    #[track_caller]
    pub fn is_alive(&self, scope: ScopeId) -> bool {
        self.rx.check(scope.world);
        !self.is_failed() && self.scopes.contains_key(scope.key)
    }

    #[track_caller]
    fn check_scope(&self, scope: ScopeId) {
        assert!(self.is_alive(scope), "scope is disposed");
    }

    #[track_caller]
    pub fn child(&mut self, parent: ScopeId) -> ScopeId {
        self.check_scope(parent);
        let key = self.scopes.insert(Scope {
            parent: Some(parent.key),
            ..Default::default()
        });
        self.scopes[parent.key].children.insert(key);
        ScopeId {
            world: parent.world,
            key,
        }
    }

    /// Runs on ordinary disposal, after all the owner's child scopes.
    pub fn on_dispose(&mut self, scope: ScopeId, f: impl FnOnce() + 'static) {
        self.on_detach(scope, move |_| f());
    }

    /// Internal bindings may have to clear state in a surviving owner.
    pub(crate) fn on_detach(&mut self, scope: ScopeId, f: impl FnOnce(&mut Tx) + 'static) {
        self.check_scope(scope);
        self.scopes[scope.key].cleanup.push(Box::new(f));
    }

    /// Revokes all handles, pending callbacks, subscriptions and tasks in
    /// the subtree. Returns false for an already disposed scope.
    pub fn dispose(&mut self, scope: ScopeId) -> bool {
        if self.is_failed() {
            return false;
        }
        self.rx.check(scope.world);
        if scope == self.root {
            self.mailbox.close()
        }
        self.enter(|rt| rt.dispose_scope(scope))
    }

    fn dispose_scope(&mut self, scope: ScopeId) -> bool {
        let Some(data) = self.scopes.remove(scope.key) else {
            return false;
        };
        if let Some(parent) = data.parent.and_then(|id| self.scopes.get_mut(id)) {
            parent.children.remove(&scope.key);
        }
        for id in data.observers {
            self.rx.graph.remove(id);
        }
        drop(data.clock_owner);
        self.mailbox.cancel(data.tasks, data.inboxes);
        self.timers.cancel_scope(scope);
        for key in data.children {
            self.dispose_scope(ScopeId {
                world: scope.world,
                key,
            });
        }
        for key in data.values {
            self.remove_value(key);
        }
        for f in data.cleanup.into_iter().rev() {
            f(&mut Tx { runtime: self })
        }
        true
    }

    // An observer can hold a weak read of one entry without ever
    // subscribing to its collection. Wake it just as for ordinary state.
    fn remove_value(&mut self, key: ValueId) {
        if let Some(value) = self.rx.values.remove(key) {
            if let Some(on_remove) = value.on_remove {
                on_remove(self, &*value.payload);
            }
            if let Some(signal) = value.signal.get() {
                self.changed(signal);
            }
        }
    }

    fn add_value<T: 'static>(&mut self, scope: ScopeId, value: T) -> Read<T> {
        self.check_scope(scope);
        let read = self.allocate(value);
        self.scopes[scope.key].values.push(read.id);
        read
    }

    fn allocate<T: 'static>(&mut self, value: T) -> Read<T> {
        let id = self.rx.values.insert(Value {
            payload: Box::new(value),
            signal: OnceCell::new(),
            derived: None,
            on_remove: None,
        });
        Read {
            world: self.root.world,
            id,
            marker: PhantomData,
        }
    }

    /// Allocates a value belonging to the given scope.
    pub fn state<T: 'static>(&mut self, scope: ScopeId, value: T) -> State<T> {
        State(self.add_value(scope, value))
    }

    /// Computes the first value on demand. Downstream jobs only run when
    /// this memo's output changes, even if its inputs changed several times.
    pub fn memo<T: PartialEq + 'static>(
        &mut self,
        scope: ScopeId,
        f: impl Fn(&Rx) -> T + 'static,
    ) -> Read<T> {
        self.memo_by(scope, f, PartialEq::eq)
    }

    pub fn memo_by<T: 'static>(
        &mut self,
        scope: ScopeId,
        f: impl Fn(&Rx) -> T + 'static,
        same: impl Fn(&T, &T) -> bool + 'static,
    ) -> Read<T> {
        let memo = graph::Memo::new(f, same);
        let slot = self.add_value(scope, memo);
        let read = Read {
            world: scope.world,
            id: slot.id,
            marker: PhantomData,
        };
        let observer = self.rx.graph.insert_memo::<T>(slot.id);
        self.scopes[scope.key].observers.push(observer);
        let v = &mut self.rx.values[slot.id];
        v.derived = Some(observer);
        v.signal().producer.set(Some(observer));
        read
    }

    /// Reads a snapshot without subscribing the caller.
    pub fn peek<R>(&self, read: impl FnOnce(&Rx) -> R) -> R {
        assert!(!self.is_failed(), "runtime has failed");
        self.finish(catch_unwind(AssertUnwindSafe(|| read(&self.rx))))
    }

    /// Enters an event scope. A host flushes before routing an input event
    /// and again before measuring and painting the next frame.
    #[track_caller]
    pub fn run<R>(&mut self, scope: ScopeId, f: impl FnOnce(&mut Cx<'_>) -> R) -> R {
        self.check_scope(scope);
        self.enter(|rt| {
            f(&mut Cx {
                tx: Tx { runtime: rt },
                input: None,
                key: None,
                capture: false,
                prevent: false,
                keep_focus: false,
                scope,
            })
        })
    }

    /// A structural observer. Runs once on registration, then before property
    /// bindings at every flush which changed one of its dependencies.
    pub fn structure<T: 'static>(
        &mut self,
        scope: ScopeId,
        compute: impl Fn(&Rx) -> T + 'static,
        apply: impl FnMut(&mut Runtime, T) + 'static,
    ) {
        self.register(scope, Phase::Structure, compute, apply);
    }

    pub(crate) fn property<T: 'static>(
        &mut self,
        scope: ScopeId,
        compute: impl Fn(&Rx) -> T + 'static,
        apply: impl FnMut(&mut Runtime, T) + 'static,
    ) {
        self.register(scope, Phase::Property, compute, apply);
    }

    /// Side effects run after structure and property bindings. Only reads in
    /// `compute` are tracked. Changes by `apply` join the current flush.
    pub fn effect<T: 'static>(
        &mut self,
        scope: ScopeId,
        compute: impl Fn(&Rx) -> T + 'static,
        mut apply: impl FnMut(&mut Cx<'_>, T) + 'static,
    ) {
        self.register(scope, Phase::Effect, compute, move |rt, val| {
            rt.run(scope, |cx| apply(cx, val))
        });
    }

    fn register<T: 'static>(
        &mut self,
        scope: ScopeId,
        phase: Phase,
        compute: impl Fn(&Rx) -> T + 'static,
        mut apply: impl FnMut(&mut Runtime, T) + 'static,
    ) {
        self.check_scope(scope);
        let runner: Job = Box::new(move |rt, id| {
            let result = rt.rx.compute(id, &compute);
            apply(rt, result);
        });
        let id = self.rx.graph.insert_job(phase, runner);
        self.scopes[scope.key].observers.push(id);
        self.enter(|rt| rt.execute(id));
    }

    fn execute(&mut self, id: ObserverId) {
        let Some(job) = self.rx.graph.take(id, self.epoch) else {
            return;
        };
        let mut job = job;
        job(self, id);
        self.rx.graph.restore(id, job);
    }

    fn changed(&mut self, signal: &Signal) {
        self.rx.changed(signal);
        if !self.flushing && self.rx.graph.has_jobs() {
            self.mailbox.request();
        }
    }

    /// True for both local invalidations and work posted from another thread.
    pub fn has_pending(&self) -> bool {
        !self.is_failed()
            && self.is_alive(self.root)
            && (self.rx.graph.has_jobs() || self.mailbox.has_messages())
    }

    /// Handles queued input in order, then settles local updates. Messages
    /// posted during this call wake the following turn, avoiding starvation.
    pub fn flush(&mut self) {
        self.settle(true)
    }

    pub(crate) fn settle(&mut self, receive: bool) {
        if self.flushing || self.is_failed() || !self.is_alive(self.root) {
            return;
        }
        if self.mailbox.begin_turn(receive) || self.rx.graph.has_jobs() {
            self.enter(Self::flush_pending)
        }
    }

    fn flush_pending(&mut self) {
        self.flushing = true;
        self.epoch += 1;
        self.drain_mailbox();
        while let Some(id) = self.rx.graph.pop() {
            if self.rx.needs_run(id) {
                self.execute(id);
            }
        }
        self.flushing = false;
    }
}

impl<T> From<State<T>> for Read<T> {
    fn from(value: State<T>) -> Self {
        value.0
    }
}

/// A property input can install zero (a constant), one, or several observers.
/// Their generational IDs also remain in the owning scope for normal disposal.
#[derive(Clone, Copy)]
pub(crate) struct PropertyObserver(ObserverId);

impl Runtime {
    pub(crate) fn install_property(
        &mut self,
        scope: ScopeId,
        install: impl FnOnce(&mut Runtime),
    ) -> impl Iterator<Item = PropertyObserver> + '_ {
        let start = self.scopes[scope.key].observers.len();
        install(self);
        self.scopes[scope.key].observers[start..]
            .iter()
            .copied()
            .filter(|&id| self.rx.graph.is_property(id))
            .map(PropertyObserver)
    }

    // A directly presented box owns its configuration bindings. Its
    // children have their own scopes. Leave the box's state and delivery
    // addresses alone when replacing the bindings.
    pub(crate) fn clear_view_bindings(&mut self, scope: ScopeId) {
        self.check_scope(scope);
        for id in self.scopes[scope.key].observers.drain(..) {
            self.rx.graph.remove(id);
        }
    }

    pub(crate) fn unbind(&mut self, observer: PropertyObserver) {
        self.rx.graph.remove(observer.0);
    }
}
