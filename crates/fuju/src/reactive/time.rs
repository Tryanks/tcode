use super::{Cx, Gone, Runtime, ScopeId, tasks::Scheduler};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    pin::Pin,
    rc::{Rc, Weak},
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Timer {
    scope: ScopeId,
    id: u64,
}
impl Timer {
    pub fn cancel(self, cx: &mut Cx) -> bool {
        cx.tx.runtime.rx.check(self.scope.world);
        let removed = cx.tx.runtime.timers.entries.borrow_mut().remove(&self.id);
        removed.is_some()
    }
}

#[derive(Clone)]
pub struct Clock {
    scope: ScopeId,
    owner: Weak<()>,
    timers: Weak<Timers>,
    host: Scheduler,
}

impl Clock {
    fn scheduler(&self) -> Result<Rc<Timers>, Gone> {
        let timers = self.timers.upgrade().ok_or(Gone)?;
        if self.owner.strong_count() == 0 || timers.closed.get() {
            return Err(Gone);
        }
        Ok(timers)
    }

    pub fn elapsed(&self) -> Result<Duration, Gone> {
        Ok(self.scheduler()?.elapsed.get())
    }

    pub fn sleep(&self, delay: Duration) -> Wait {
        self.wait(Phase::Tick, delay)
    }
    pub fn next_frame(&self) -> Wait {
        self.sleep(Duration::ZERO)
    }
    pub fn after_frame(&self) -> Wait {
        self.wait(Phase::Paint, Duration::ZERO)
    }
    fn wait(&self, phase: Phase, delay: Duration) -> Wait {
        Wait {
            clock: self.clone(),
            phase,
            delay,
            registered: None,
        }
    }
}

#[must_use = "the deadline is registered on the first poll"]
pub struct Wait {
    clock: Clock,
    phase: Phase,
    delay: Duration,
    registered: Option<u64>,
}
impl Future for Wait {
    type Output = Result<Duration, Gone>;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let timers = self.clock.scheduler()?;
        if let Some(id) = self.registered {
            let wake = cx.waker().clone();
            let mut entries = timers.entries.borrow_mut();
            let entry = entries.get_mut(&id).ok_or(Gone)?;
            match &mut entry.action {
                Action::Ready(at) => {
                    let at = *at;
                    entries.remove(&id);
                    self.registered = None;
                    Poll::Ready(Ok(at))
                }
                Action::Waiting(old) => {
                    let old = std::mem::replace(old, wake);
                    drop(entries);
                    drop(old);
                    Poll::Pending
                }
                Action::Callback(_) => unreachable!(),
            }
        } else {
            self.registered = Some(timers.insert(
                self.clock.scope,
                self.phase,
                self.delay,
                Action::Waiting(cx.waker().clone()),
            ));
            self.clock.host.changed();
            Poll::Pending
        }
    }
}
impl Drop for Wait {
    fn drop(&mut self) {
        if let Some(id) = self.registered.take()
            && let Some(timers) = self.clock.timers.upgrade()
        {
            let removed = timers.entries.borrow_mut().remove(&id);
            drop(removed);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Tick,
    Paint,
    Posted,
}

type Callback = Box<dyn FnMut(&mut Cx, Duration) -> bool>;
enum Action {
    Callback(Option<Callback>),
    Waiting(Waker),
    Ready(Duration),
}
struct Entry {
    scope: ScopeId,
    phase: Phase,
    delay: Duration,
    last: Instant,
    action: Action,
}

pub(super) struct Timers {
    entries: RefCell<BTreeMap<u64, Entry>>,
    next: Cell<u64>,
    elapsed: Cell<Duration>,
    last: Cell<Instant>,
    manual: Cell<bool>,
    closed: Cell<bool>,
}

impl Default for Timers {
    fn default() -> Self {
        Self {
            entries: Default::default(),
            next: Cell::new(0),
            elapsed: Cell::new(Duration::ZERO),
            last: Cell::new(Instant::now()),
            manual: Cell::new(false),
            closed: Cell::new(false),
        }
    }
}

impl Timers {
    pub(super) fn sample_input(&self) {
        if !self.manual.get() {
            self.sample(None);
        }
    }

    fn sample(&self, step: Option<Duration>) -> Instant {
        let now = Instant::now();
        let previous = self.last.replace(now);
        let dt = step.unwrap_or_else(|| now.saturating_duration_since(previous));
        self.elapsed.set(self.elapsed.get().saturating_add(dt));
        now
    }

    fn insert(&self, scope: ScopeId, phase: Phase, delay: Duration, action: Action) -> u64 {
        let id = self.next.get();
        self.next
            .set(id.checked_add(1).expect("timer id exhausted"));
        self.entries.borrow_mut().insert(
            id,
            Entry {
                scope,
                phase,
                delay,
                last: Instant::now(),
                action,
            },
        );
        id
    }
    pub(super) fn cancel_scope(&self, scope: ScopeId) {
        let removed: Vec<_> = self
            .entries
            .borrow_mut()
            .extract_if(.., |_, e| e.scope == scope)
            .map(|(_, e)| e)
            .collect();
        Self::wake_removed(removed)
    }
    pub(super) fn close(&self) {
        self.closed.set(true);
        let removed = std::mem::take(&mut *self.entries.borrow_mut());
        Self::wake_removed(removed.into_values())
    }
    fn wake_removed(removed: impl IntoIterator<Item = Entry>) {
        for e in removed {
            if let Action::Waiting(w) = e.action {
                w.wake()
            }
        }
    }
}
impl Runtime {
    pub fn clock(&self, scope: ScopeId) -> Clock {
        self.check_scope(scope);
        let owner = self.scopes[scope.key]
            .clock_owner
            .get_or_init(Default::default);
        Clock {
            scope,
            owner: Rc::downgrade(owner),
            timers: Rc::downgrade(&self.timers),
            host: self.mailbox.scheduler(),
        }
    }

    fn schedule(
        &mut self,
        scope: ScopeId,
        phase: Phase,
        delay: Duration,
        callback: Callback,
    ) -> Timer {
        let id = self
            .timers
            .insert(scope, phase, delay, Action::Callback(Some(callback)));
        Timer { scope, id }
    }

    pub fn next_wake(&self) -> Option<Duration> {
        if self.has_pending() {
            return Some(Duration::ZERO);
        }
        self.frame_delay()
    }

    pub(crate) fn frame_delay(&self) -> Option<Duration> {
        if self.is_failed() {
            return None;
        }
        if self.rx.graph.has_jobs() {
            return Some(Duration::ZERO);
        }
        let now = Instant::now();
        let manual = self.timers.manual.get();
        self.timers
            .entries
            .borrow()
            .values()
            .filter(|e| e.phase != Phase::Posted)
            .map(|e| {
                if manual {
                    e.delay
                } else {
                    e.delay
                        .saturating_sub(now.saturating_duration_since(e.last))
                }
            })
            .min()
    }

    pub fn tick(&mut self) {
        self.step(None)
    }
    pub fn advance(&mut self, dt: Duration) {
        self.step(Some(dt))
    }
    fn step(&mut self, manual: Option<Duration>) {
        self.timers.manual.set(manual.is_some());
        self.flush();
        if self.is_failed() {
            return;
        }
        let now = self.timers.sample(manual);
        let mut ready = Vec::new();
        let mut resumes_task = false;
        for (&id, e) in self.timers.entries.borrow_mut().iter_mut() {
            if e.phase != Phase::Tick {
                continue;
            }
            let elapsed = manual.unwrap_or_else(|| now.saturating_duration_since(e.last));
            e.last = now;
            e.delay = e.delay.saturating_sub(elapsed);
            if e.delay.is_zero() {
                resumes_task |= matches!(e.action, Action::Waiting(_));
                ready.push((id, elapsed))
            }
        }
        if ready.is_empty() {
            return;
        }
        for (id, dt) in ready {
            self.run_timer(id, dt);
        }
        self.flush();
        if resumes_task {
            self.flush();
        }
    }

    pub fn frame_finished(&mut self) {
        if self.is_failed() {
            return;
        }
        let mut posted = Vec::new();
        for (&id, e) in self.timers.entries.borrow_mut().iter_mut() {
            if e.phase == Phase::Paint {
                e.phase = Phase::Posted;
                posted.push((id, matches!(e.action, Action::Waiting(_))))
            }
        }
        for (id, waiting) in posted {
            if waiting {
                self.run_timer(id, Duration::ZERO)
            } else {
                self.mailbox.painted(id)
            }
        }
    }

    pub(super) fn run_timer(&mut self, id: u64, dt: Duration) {
        let (scope, action) = {
            let mut entries = self.timers.entries.borrow_mut();
            let Some(e) = entries.get_mut(&id) else {
                return;
            };
            let action = match &mut e.action {
                Action::Callback(f) => Action::Callback(f.take()),
                Action::Ready(_) => return,
                Action::Waiting(_) => {
                    e.phase = Phase::Posted;
                    std::mem::replace(&mut e.action, Action::Ready(self.timers.elapsed.get()))
                }
            };
            (e.scope, action)
        };
        match action {
            Action::Waiting(w) => w.wake(),
            Action::Callback(Some(mut f)) => {
                if self.run(scope, |cx| f(cx, dt)) {
                    if let Some(e) = self.timers.entries.borrow_mut().get_mut(&id) {
                        e.action = Action::Callback(Some(f))
                    }
                } else {
                    self.timers.entries.borrow_mut().remove(&id);
                }
            }
            _ => unreachable!(),
        }
    }
}

impl Cx<'_> {
    pub fn clock(&self) -> Clock {
        self.tx.runtime.clock(self.scope)
    }
    fn once(
        &mut self,
        owner: ScopeId,
        phase: Phase,
        delay: Duration,
        f: impl FnOnce(&mut Cx) + 'static,
    ) -> Timer {
        let mut run = Some(f);
        self.tx.runtime.schedule(
            owner,
            phase,
            delay,
            Box::new(move |cx, _| {
                run.take().unwrap()(cx);
                false
            }),
        )
    }
    pub fn after(&mut self, delay: Duration, f: impl FnOnce(&mut Cx) + 'static) -> Timer {
        self.once(self.scope, Phase::Tick, delay, f)
    }
    pub fn next_frame(&mut self, f: impl FnOnce(&mut Cx) + 'static) -> Timer {
        self.after(Duration::ZERO, f)
    }
    pub fn next_window_frame(&mut self, f: impl FnOnce(&mut Cx) + 'static) -> Timer {
        self.once(self.tx.runtime.root(), Phase::Tick, Duration::ZERO, f)
    }
    pub fn after_frame(&mut self, f: impl FnOnce(&mut Cx) + 'static) -> Timer {
        self.once(self.scope, Phase::Paint, Duration::ZERO, f)
    }
    pub fn on_frame(&mut self, f: impl FnMut(&mut Cx, Duration) -> bool + 'static) -> Timer {
        self.tx
            .runtime
            .schedule(self.scope, Phase::Tick, Duration::ZERO, Box::new(f))
    }
}
