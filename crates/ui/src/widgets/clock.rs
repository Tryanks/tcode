use crate::ui_prelude::*;
use std::time::Duration;

use crate::scene::Control;
use crate::session::Task;

pub(crate) type ClockText = fn(u64) -> SmolStr;

pub(crate) struct Clock {
    id: ViewKey,
    at_ms: u64,
    until: bool,
    text: ClockText,
}

impl Clock {
    pub(crate) fn since(id: impl Into<ViewKey>, since_ms: u64, text: ClockText) -> Self {
        Self {
            id: id.into(),
            at_ms: since_ms,
            until: false,
            text,
        }
    }

    pub(crate) fn until(id: impl Into<ViewKey>, deadline_secs: u64, text: ClockText) -> Self {
        Self {
            id: id.into(),
            at_ms: deadline_secs.saturating_mul(1000),
            until: true,
            text,
        }
    }
}

impl Control for Clock {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let Self {
            id,
            at_ms,
            until,
            text,
        } = self;
        window.local((id, at_ms), cx, move |_, cx| {
            Ticks::new(at_ms, until, text, cx)
        })
    }
}

struct Ticks {
    at_ms: u64,
    until: bool,
    text: ClockText,
    _tick: Task<()>,
}

impl Ticks {
    fn new(at_ms: u64, until: bool, text: ClockText, cx: &mut ModelCx<Self>) -> Self {
        let tick = cx.spawn(async move |this, cx| {
            loop {
                let now = crate::time::executor_millis(&cx.clock());
                if until && now >= at_ms {
                    break;
                }
                let into_second = (i128::from(now) - i128::from(at_ms)).rem_euclid(1000) as u64;
                cx.clock()
                    .sleep(Duration::from_millis(1000 - into_second))
                    .await;
                if this.update(cx, |_, cx| cx.changed()).is_err() {
                    break;
                }
            }
        });
        Self {
            at_ms,
            until,
            text,
            _tick: tick,
        }
    }
}

impl Component for Ticks {
    fn view(&mut self, _: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let now = crate::time::now_millis(cx);
        let distance = if self.until {
            self.at_ms.saturating_sub(now).div_ceil(1000) * 1000
        } else {
            now.saturating_sub(self.at_ms)
        };
        block().child(super::fade_text((self.text)(distance)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use crate::test_frames::{Driver, TestPage};

    use super::*;

    thread_local! {
        static SHOWN: Cell<Option<u64>> = const { Cell::new(None) };
    }

    fn record(distance: u64) -> SmolStr {
        SHOWN.with(|shown| shown.set(Some(distance)));
        SmolStr::default()
    }

    struct Since(u64);

    impl Component for Since {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            block().child(Clock::since("clock", self.0, record))
        }
    }

    fn draw(cx: &mut Driver) -> Option<u64> {
        cx.flush();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        SHOWN.with(Cell::get)
    }

    #[test]
    fn a_clock_counts_the_seconds_the_executor_passes() {
        let cx = &mut crate::test_frames::TestPage::new();
        let started = cx.update(|cx| crate::time::now_millis(cx)) - 5_000;
        let (_, cx) = cx.mount(|_, _| Since(started));
        assert_eq!(draw(cx), Some(5_000));
        cx.advance(Duration::from_secs(1));
        assert_eq!(draw(cx), Some(6_000));
    }
}
