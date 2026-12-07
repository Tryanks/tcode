use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub type HostTimer = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

#[derive(Clone, Default)]
pub struct HostClock(Source);

#[derive(Clone, Default)]
enum Source {
    #[default]
    System,
    #[cfg(any(test, feature = "test-support"))]
    Manual(std::sync::Arc<ManualClock>),
}

impl HostClock {
    pub fn now(&self) -> Instant {
        match &self.0 {
            Source::System => Instant::now(),
            #[cfg(any(test, feature = "test-support"))]
            Source::Manual(clock) => clock.state().now,
        }
    }

    pub fn wall(&self) -> SystemTime {
        match &self.0 {
            Source::System => SystemTime::now(),
            #[cfg(any(test, feature = "test-support"))]
            Source::Manual(clock) => clock.state().wall,
        }
    }

    pub fn unix_millis(&self) -> u64 {
        self.wall()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64)
    }

    pub fn unix_secs(&self) -> u64 {
        self.unix_millis() / 1000
    }

    pub fn today(&self) -> chrono::NaiveDate {
        chrono::DateTime::<chrono::Local>::from(self.wall()).date_naive()
    }

    pub fn timer_at(&self, at: Instant) -> HostTimer {
        match &self.0 {
            Source::System => Box::pin(async move {
                smol::Timer::at(at).await;
            }),
            #[cfg(any(test, feature = "test-support"))]
            Source::Manual(clock) => clock.timer_at(at),
        }
    }

    pub fn timer(&self, duration: Duration) -> HostTimer {
        self.timer_at(self.now() + duration)
    }
}

impl agent::Timekeeper for HostClock {
    fn now(&self) -> Instant {
        HostClock::now(self)
    }

    fn timer_at(&self, at: Instant) -> HostTimer {
        HostClock::timer_at(self, at)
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
    wall: SystemTime,
    timers: Vec<(Instant, smol::channel::Sender<()>)>,
}

#[cfg(any(test, feature = "test-support"))]
impl ManualClock {
    pub fn starting_at(wall: SystemTime) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            state: std::sync::Mutex::new(ManualState {
                now: Instant::now(),
                wall,
                timers: Vec::new(),
            }),
            armed: smol::channel::unbounded(),
        })
    }

    pub fn host_clock(self: &std::sync::Arc<Self>) -> HostClock {
        HostClock(Source::Manual(self.clone()))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, ManualState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn timer_at(&self, at: Instant) -> HostTimer {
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

    pub fn advance(&self, duration: Duration) {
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

    pub async fn advance_to_timer_within(&self, within: Duration) {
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
