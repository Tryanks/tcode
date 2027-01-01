use crate::ui_prelude::*;
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone)]
pub struct Clock {
    source: fuju::Clock,
    started: Instant,
    wall: SystemTime,
}

impl Clock {
    pub(crate) fn new(source: fuju::Clock) -> Self {
        let elapsed = source.elapsed().unwrap_or_default();
        Self {
            source,
            started: Instant::now() - elapsed,
            wall: SystemTime::now() - elapsed,
        }
    }

    pub fn now(&self) -> Instant {
        self.started + self.source.elapsed().unwrap_or_default()
    }
    pub fn wall_time(&self) -> SystemTime {
        self.wall + self.source.elapsed().unwrap_or_default()
    }
    pub fn sleep(&self, delay: Duration) -> impl Future<Output = ()> + use<> {
        let wait = self.source.sleep(delay);
        async move {
            if wait.await.is_err() {
                std::future::pending().await
            }
        }
    }
}

crate::tr_scope!("time.");
use std::time::UNIX_EPOCH;

fn since_epoch(executor: &Clock) -> Duration {
    let now = executor.wall_time();
    now.duration_since(UNIX_EPOCH).unwrap_or_default()
}

pub(crate) fn executor_millis(executor: &Clock) -> u64 {
    since_epoch(executor).as_millis() as u64
}

pub(crate) fn now_local(cx: &ClientUi) -> chrono::DateTime<chrono::Local> {
    (std::time::UNIX_EPOCH + since_epoch(cx.clock())).into()
}

pub(crate) fn now_millis(cx: &ClientUi) -> u64 {
    executor_millis(cx.clock())
}

pub(crate) fn now_secs(cx: &ClientUi) -> u64 {
    now_millis(cx) / 1000
}

struct Minutes {
    _tick: crate::session::Task<()>,
}

pub(crate) fn redraw_each_minute(id: impl Into<ViewKey>, window: &mut Surface, cx: &mut ClientUi) {
    window.local(id, cx, |_, cx| Minutes {
        _tick: cx.spawn(async move |this, cx| {
            loop {
                cx.clock().sleep(Duration::from_secs(60)).await;
                if this.update(cx, |_, cx| cx.changed()).is_err() {
                    break;
                }
            }
        }),
    });
}

pub(crate) fn format_countdown(secs: u64) -> String {
    let hours = secs / 3_600;
    let minutes = (secs % 3_600) / 60;
    let seconds = secs % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

pub(crate) fn format_span(secs: u64) -> String {
    let minutes = secs.div_ceil(60);
    if minutes >= 1_440 {
        let hours = secs.div_ceil(3_600);
        ts!("span_days", days = hours / 24, hours = hours % 24)
    } else if minutes >= 60 {
        ts!("span_hours", hours = minutes / 60, minutes = minutes % 60)
    } else {
        ts!("span_minutes", minutes = minutes)
    }
}

pub(crate) fn format_moment(unix_secs: u64, now: chrono::DateTime<chrono::Local>) -> String {
    use chrono::{Local, TimeZone as _};
    let Some(at) = Local.timestamp_opt(unix_secs as i64, 0).single() else {
        return String::new();
    };
    let time = at.format("%-I:%M %p").to_string();
    match (at.date_naive() - now.date_naive()).num_days() {
        0 => time,
        1 => ts!("tomorrow_at", time = time),
        _ => ts!(
            "date_at",
            date = at.format("%Y-%m-%d").to_string(),
            time = time
        ),
    }
}

pub fn humanize_ago(secs: u64) -> String {
    if secs < 60 {
        ts!("just_now")
    } else if secs < 3600 {
        ts!("minutes_ago", count = secs / 60)
    } else if secs < 86_400 {
        ts!("hours_ago", count = secs / 3600)
    } else {
        ts!("days_ago", count = secs / 86_400)
    }
}

pub fn humanize_in(secs: u64) -> String {
    if secs < 3600 {
        ts!("in_minutes", count = secs.div_ceil(60).max(1))
    } else if secs < 86_400 {
        ts!("in_hours", count = secs.div_ceil(3600))
    } else {
        ts!("in_days", count = secs.div_ceil(86_400))
    }
}

#[cfg(test)]
mod tests {
    use super::humanize_in;

    #[test]
    fn a_time_ahead_reads_in_the_future() {
        assert_eq!(humanize_in(1), "in 1m");
        assert_eq!(humanize_in(301), "in 6m");
        assert_eq!(humanize_in(3601), "in 2h");
        assert_eq!(humanize_in(86_400), "in 1d");
    }
}
