//! The host advances the UI clock. A delayed callback needs a single wake,
//! whereas a frame callback runs once per frame until it returns false.
use super::{Cx, Runtime, ScopeId};
use std::{
    collections::BTreeMap,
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

#[derive(Default)]
pub(super) struct Timers {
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
        if self.is_failed() || self.timers.entries.is_empty() {
            return;
        }
        let now = Instant::now();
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
