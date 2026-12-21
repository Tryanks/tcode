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
    #[cfg(any(test, feature = "test-support"))]
    pub fn manual(clock: &std::sync::Arc<ManualClock>) -> Self {
        Self(Source::Manual(clock.clone()))
    }

    pub fn now(&self) -> Instant {
        match &self.0 {
            Source::System => Instant::now(),
            #[cfg(any(test, feature = "test-support"))]
            Source::Manual(clock) => clock.now(),
        }
    }

    pub fn wall(&self) -> SystemTime {
        match &self.0 {
            Source::System => SystemTime::now(),
            #[cfg(any(test, feature = "test-support"))]
            Source::Manual(clock) => clock.wall(),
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
pub use agent::ManualClock;
