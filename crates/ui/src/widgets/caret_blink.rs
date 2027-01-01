use crate::session::{ClientUi, ModelCx, Task};
use std::time::Duration;

pub(crate) struct CaretBlink {
    shown: bool,
    drawn: bool,
    ticks: Option<Task<()>>,
}

impl CaretBlink {
    pub fn new() -> Self {
        Self {
            shown: true,
            drawn: false,
            ticks: None,
        }
    }

    pub fn restart(&mut self) {
        self.shown = true;
        self.ticks = None;
    }

    pub fn draw(&mut self, cx: &mut ModelCx<Self>) -> bool {
        self.drawn = true;
        match interval(cx) {
            Some(interval) if self.ticks.is_none() => self.ticks = Some(Self::tick(interval, cx)),
            Some(_) => {}
            None => self.restart(),
        }
        self.shown
    }

    fn tick(mut next: Duration, cx: &mut ModelCx<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.clock().sleep(next).await;
                let interval = this.update(cx, |this, cx| {
                    if !std::mem::take(&mut this.drawn) {
                        this.restart();
                        return None;
                    }
                    let interval = interval(cx);
                    this.shown = interval.is_none() || !this.shown;
                    cx.changed();
                    interval
                });
                match interval {
                    Ok(Some(interval)) => next = interval,
                    _ => break,
                }
            }
        })
    }
}

fn interval(cx: &ClientUi) -> Option<Duration> {
    (!cx.reduce_motion()).then_some(Duration::from_millis(530))
}
