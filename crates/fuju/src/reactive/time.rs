//! The host advances the UI clock. A delayed callback needs a single wake,
//! whereas a frame callback runs once per frame until it returns false.
use super::{Cx, Runtime, ScopeId};
use std::{
    collections::BTreeMap,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

/// A cancellation token for a scheduled callback. Dropping the token leaves
/// the callback scheduled. Removing the owning scope cancels it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Timer {
    scope: ScopeId,
    id: u64,
}
impl Timer {
    pub fn cancel(self, cx: &mut Cx) -> bool {
        cx.tx.runtime.rx.check(self.scope.world);
        cx.tx.runtime.timers.entries.remove(&self.id).is_some()
    }
}

type Callback = Box<dyn FnMut(&mut Cx, Duration) -> bool>;
struct Entry {
    scope: ScopeId,
    delay: Duration,
    last: Instant,
    callback: Option<Callback>,
}

struct Alarms {
    manual: Option<Instant>,
    wall: Option<std::time::SystemTime>,
    next: u64,
    pending: BTreeMap<(Instant, u64), Waker>,
}

#[derive(Clone)]
pub struct Clock(Arc<Mutex<Alarms>>);

impl Default for Clock {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Alarms {
            manual: None,
            wall: None,
            next: 0,
            pending: BTreeMap::new(),
        })))
    }
}

impl Clock {
    pub fn now(&self) -> Instant {
        self.0.lock().unwrap().manual.unwrap_or_else(Instant::now)
    }

    pub fn wall_time(&self) -> std::time::SystemTime {
        self.0
            .lock()
            .unwrap()
            .wall
            .unwrap_or_else(std::time::SystemTime::now)
    }

    pub fn sleep(&self, duration: Duration) -> impl Future<Output = ()> + use<> {
        Delay {
            clock: self.clone(),
            deadline: self.now() + duration,
            registered: None,
        }
    }

    fn next(&self) -> Option<Duration> {
        let alarms = self.0.lock().unwrap();
        let (&(deadline, _), _) = alarms.pending.first_key_value()?;
        Some(deadline.saturating_duration_since(alarms.manual.unwrap_or_else(Instant::now)))
    }

    fn step(&self, now: Instant, manual: Option<Duration>) {
        let mut alarms = self.0.lock().unwrap();
        alarms.manual = manual.map(|dt| alarms.manual.unwrap_or(now) + dt);
        alarms.wall = manual.map(|dt| alarms.wall.unwrap_or_else(std::time::SystemTime::now) + dt);
        let at = alarms.manual.unwrap_or(now);
        let mut ready = Vec::new();
        while alarms
            .pending
            .first_key_value()
            .is_some_and(|((deadline, _), _)| *deadline <= at)
        {
            ready.push(alarms.pending.pop_first().unwrap().1);
        }
        drop(alarms);
        for waiter in ready {
            waiter.wake()
        }
    }
}

struct Delay {
    clock: Clock,
    deadline: Instant,
    registered: Option<u64>,
}

impl Future for Delay {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        let mut alarms = this.clock.0.lock().unwrap();
        if this.deadline <= alarms.manual.unwrap_or_else(Instant::now) {
            return Poll::Ready(());
        }
        let id = *this.registered.get_or_insert_with(|| {
            alarms.next += 1;
            alarms.next
        });
        alarms
            .pending
            .insert((this.deadline, id), cx.waker().clone());
        Poll::Pending
    }
}

impl Drop for Delay {
    fn drop(&mut self) {
        if let Some(id) = self.registered {
            self.clock
                .0
                .lock()
                .unwrap()
                .pending
                .remove(&(self.deadline, id));
        }
    }
}

#[derive(Default)]
pub(super) struct Timers {
    pub(super) clock: Clock,
    entries: BTreeMap<u64, Entry>,
    next: u64,
}
impl Timers {
    pub(super) fn cancel_scope(&mut self, scope: ScopeId) {
        self.entries.retain(|_, entry| entry.scope != scope);
    }
}
impl Runtime {
    fn schedule(&mut self, scope: ScopeId, delay: Duration, callback: Callback) -> Timer {
        let id = self.timers.next;
        self.timers.next += 1;
        self.timers.entries.insert(
            id,
            Entry {
                scope,
                delay,
                last: Instant::now(),
                callback: Some(callback),
            },
        );
        Timer { scope, id }
    }

    /// Duration until the next frame or timer callback. An idle runtime
    /// returns None. Hosts should also respond to the mailbox waker.
    pub fn next_wake(&self) -> Option<Duration> {
        if self.is_failed() {
            return None;
        }
        if self.has_pending() {
            return Some(Duration::ZERO);
        }
        let now = Instant::now();
        self.timers
            .entries
            .values()
            .map(|e| {
                e.delay
                    .saturating_sub(now.saturating_duration_since(e.last))
            })
            .chain(self.timers.clock.next())
            .min()
    }

    /// Run due callbacks using elapsed wall time.
    pub fn tick(&mut self) {
        self.step(None)
    }
    /// Advance each pending callback by exactly this interval.
    pub fn advance(&mut self, dt: Duration) {
        self.step(Some(dt))
    }
    fn step(&mut self, manual: Option<Duration>) {
        self.flush();
        if self.is_failed() {
            return;
        }
        let now = Instant::now();
        self.timers.clock.step(now, manual);
        self.flush();
        let mut ready = Vec::new();
        for (&id, e) in &mut self.timers.entries {
            let elapsed = manual.unwrap_or_else(|| now.saturating_duration_since(e.last));
            e.last = now;
            e.delay = e.delay.saturating_sub(elapsed);
            if e.delay.is_zero() {
                ready.push((id, elapsed))
            }
        }
        // A callback can cancel itself or another ready callback. Anything it
        // schedules is first eligible on the next turn.
        for (id, dt) in ready {
            let Some(e) = self.timers.entries.get_mut(&id) else {
                continue;
            };
            let mut f = e.callback.take().unwrap();
            let scope = e.scope;
            if self.run(scope, |cx| f(cx, dt)) {
                if let Some(e) = self.timers.entries.get_mut(&id) {
                    e.callback = Some(f)
                }
            } else {
                self.timers.entries.remove(&id);
            }
        }
        self.flush()
    }
}

impl Cx<'_> {
    /// Run once after a delay, on this owner's UI thread.
    pub fn after(&mut self, delay: Duration, f: impl FnOnce(&mut Cx) + 'static) -> Timer {
        let mut run = Some(f);
        self.tx.runtime.schedule(
            self.scope,
            delay,
            Box::new(move |cx, _| {
                run.take().unwrap()(cx);
                false
            }),
        )
    }
    pub fn next_window_frame(&mut self, f: impl FnOnce(&mut Cx) + 'static) -> Timer {
        let root = self.tx.runtime.root();
        let mut f = Some(f);
        self.tx.runtime.schedule(
            root,
            Duration::ZERO,
            Box::new(move |cx, _| {
                f.take().unwrap()(cx);
                false
            }),
        )
    }
    pub fn next_frame(&mut self, f: impl FnOnce(&mut Cx) + 'static) -> Timer {
        self.after(Duration::ZERO, f)
    }
    /// Return true to request another frame. The interval is measured from
    /// registration on the first frame and from the last callback thereafter.
    pub fn on_frame(&mut self, f: impl FnMut(&mut Cx, Duration) -> bool + 'static) -> Timer {
        self.tx
            .runtime
            .schedule(self.scope, Duration::ZERO, Box::new(f))
    }
}
