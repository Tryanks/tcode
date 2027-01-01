use crate::session::{ModelCx, Task};
use fuju::{Point, Rect};
use std::{cell::Cell, rc::Rc, time::Duration};

#[derive(Default)]
pub(crate) struct EdgeScroll {
    pub(crate) pointer: Option<Point>,
    velocity: Rc<Cell<f32>>,
    running: Option<Task<()>>,
}

impl EdgeScroll {
    pub(crate) fn speed(y: f32, viewport: Rect) -> Option<f32> {
        if viewport.is_empty() {
            return None;
        }
        let band = 32f32.min(viewport.height / 3.);
        let top = viewport.y + band - y;
        let bottom = y - viewport.bottom() + band;
        let direction = if top > 0. {
            -top
        } else if bottom > 0. {
            bottom
        } else {
            return None;
        };
        let factor = (direction.abs() / band).min(1.75);
        Some(direction.signum() * (36. + 520. * factor * factor))
    }

    pub(crate) fn stop(&mut self) {
        self.running.take();
        self.pointer = None;
    }

    pub(crate) fn set<T: 'static>(
        &mut self,
        speed: Option<f32>,
        cx: &mut ModelCx<T>,
        tick: impl Fn(f32, &mut T, &mut ModelCx<T>) + 'static,
    ) {
        let Some(speed) = speed else {
            self.stop();
            return;
        };
        self.velocity.set(speed);
        if self.running.is_some() {
            return;
        }
        let velocity = self.velocity.clone();
        self.running = Some(cx.spawn(async move |owner, cx| {
            let clock = cx.clock();
            let mut before = clock.now();
            loop {
                clock.sleep(Duration::ZERO).await;
                let now = clock.now();
                let dt = now
                    .saturating_duration_since(before)
                    .as_secs_f32()
                    .min(0.05);
                before = now;
                if owner
                    .update(cx, |value, cx| tick(dt * velocity.get(), value, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
}
