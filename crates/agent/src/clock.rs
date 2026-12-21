use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

pub trait Timekeeper: Send + Sync {
    fn now(&self) -> Instant;
    fn timer_at(&self, at: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>>;
}

#[derive(Clone)]
pub struct Clock(Arc<dyn Timekeeper>);

impl Clock {
    pub fn new(timekeeper: impl Timekeeper + 'static) -> Self {
        Self(Arc::new(timekeeper))
    }

    pub fn now(&self) -> Instant {
        self.0.now()
    }

    pub fn timer_at(&self, at: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>> {
        self.0.timer_at(at)
    }
}

struct System;

impl Timekeeper for System {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn timer_at(&self, at: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>> {
        Box::pin(async move {
            smol::Timer::at(at).await;
        })
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new(System)
    }
}

impl fmt::Debug for Clock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Clock")
    }
}

#[cfg(any(test, feature = "test-support"))]
pub struct ManualClock {
    state: std::sync::Mutex<ManualState>,
    armed: (smol::channel::Sender<()>, smol::channel::Receiver<()>),
}

#[cfg(any(test, feature = "test-support"))]
struct ManualState {
    now: Instant,
    wall: std::time::SystemTime,
    timers: Vec<(Instant, smol::channel::Sender<()>)>,
}

#[cfg(any(test, feature = "test-support"))]
impl ManualClock {
    pub fn starting_at(wall: std::time::SystemTime) -> Arc<Self> {
        Arc::new(Self {
            state: std::sync::Mutex::new(ManualState {
                now: Instant::now(),
                wall,
                timers: Vec::new(),
            }),
            armed: smol::channel::unbounded(),
        })
    }

    pub fn clock(self: &Arc<Self>) -> Clock {
        Clock(self.clone())
    }

    fn state(&self) -> std::sync::MutexGuard<'_, ManualState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn now(&self) -> Instant {
        self.state().now
    }

    pub fn wall(&self) -> std::time::SystemTime {
        self.state().wall
    }

    pub fn timer_at(&self, at: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>> {
        let mut state = self.state();
        if at <= state.now {
            return Box::pin(std::future::ready(()));
        }
        let (fire, fired) = smol::channel::bounded(1);
        state.timers.retain(|(_, fire)| !fire.is_closed());
        state.timers.push((at, fire));
        drop(state);
        let _ = self.armed.0.try_send(());
        Box::pin(async move {
            let _ = fired.recv().await;
        })
    }

    pub fn advance(&self, duration: std::time::Duration) {
        let mut state = self.state();
        state.now += duration;
        state.wall += duration;
        let now = state.now;
        state.timers.retain(|(at, fire)| {
            if *at <= now {
                let _ = fire.try_send(());
                false
            } else {
                !fire.is_closed()
            }
        });
    }

    pub async fn next_timer(&self) -> Instant {
        loop {
            {
                let mut state = self.state();
                state.timers.retain(|(_, fire)| !fire.is_closed());
                if let Some(at) = state.timers.iter().map(|(at, _)| *at).min() {
                    return at;
                }
            }
            let _ = self.armed.1.recv().await;
        }
    }

    pub async fn advance_to_next_timer(&self) {
        let at = self.next_timer().await;
        let now = self.state().now;
        self.advance(at.saturating_duration_since(now));
    }

    pub async fn advance_to_timer_within(&self, within: std::time::Duration) {
        loop {
            {
                let mut state = self.state();
                state.timers.retain(|(_, fire)| !fire.is_closed());
                let (now, limit) = (state.now, state.now + within);
                let due = state
                    .timers
                    .iter()
                    .map(|(at, _)| *at)
                    .filter(|at| *at <= limit)
                    .min();
                if let Some(at) = due {
                    drop(state);
                    self.advance(at.saturating_duration_since(now));
                    return;
                }
            }
            let _ = self.armed.1.recv().await;
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Timekeeper for ManualClock {
    fn now(&self) -> Instant {
        ManualClock::now(self)
    }

    fn timer_at(&self, at: Instant) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>> {
        ManualClock::timer_at(self, at)
    }
}
