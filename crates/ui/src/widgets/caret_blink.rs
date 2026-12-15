use gpui::{App, Context, Task};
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

    pub fn draw(&mut self, cx: &mut Context<Self>) -> bool {
        self.drawn = true;
        match interval(cx) {
            Some(interval) if self.ticks.is_none() => self.ticks = Some(Self::tick(interval, cx)),
            Some(_) => {}
            None => self.restart(),
        }
        self.shown
    }

    fn tick(mut next: Duration, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(next).await;
                let interval = this.update(cx, |this, cx| {
                    if !std::mem::take(&mut this.drawn) {
                        this.restart();
                        return None;
                    }
                    let interval = interval(cx);
                    this.shown = interval.is_none() || !this.shown;
                    cx.notify();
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

fn interval(cx: &App) -> Option<Duration> {
    cx.try_global::<gpui_base::Theme>()
        .map(|theme| theme.cursor_blink)
        .unwrap_or_default()
        .interval()
}
