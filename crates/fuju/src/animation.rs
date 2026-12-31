//! Frame-driven transitions with deterministic time for headless hosts.
use crate::*;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default)]
pub enum Easing {
    Linear,
    #[default]
    EaseOut,
    EaseInOut,
}
impl Easing {
    pub fn sample(self, t: f32) -> f32 {
        let t = t.clamp(0., 1.);
        match self {
            Self::Linear => t,
            Self::EaseOut => 1. - (1. - t).powi(3),
            Self::EaseInOut => t * t * (3. - 2. * t),
        }
    }
}

pub trait Interpolate: Copy + PartialEq + 'static {
    fn interpolate(self, end: Self, progress: f32) -> Self;
}
impl Interpolate for f32 {
    fn interpolate(self, end: Self, t: f32) -> Self {
        self + (end - self) * t
    }
}
impl Interpolate for Point {
    fn interpolate(self, end: Self, t: f32) -> Self {
        Self::new(self.x.interpolate(end.x, t), self.y.interpolate(end.y, t))
    }
}
impl Interpolate for Size {
    fn interpolate(self, end: Self, t: f32) -> Self {
        Self::new(
            self.width.interpolate(end.width, t),
            self.height.interpolate(end.height, t),
        )
    }
}
impl Interpolate for Rect {
    fn interpolate(self, end: Self, t: f32) -> Self {
        Self::at(
            self.origin().interpolate(end.origin(), t),
            self.size().interpolate(end.size(), t),
        )
    }
}
impl Interpolate for Color {
    fn interpolate(self, end: Self, t: f32) -> Self {
        let c = |a: u8, b: u8| (a as f32).interpolate(b as f32, t).round() as u8;
        Self::rgba(
            c(self.r, end.r),
            c(self.g, end.g),
            c(self.b, end.b),
            c(self.a, end.a),
        )
    }
}

impl Ui<'_> {
    pub fn cycle(&mut self, duration: Duration, rest: f32) -> Read<f32> {
        let shown = self.state(rest);
        let mut active: Option<Timer> = None;
        let window = self.window().info();
        let rolling = self.memo(move |rx| {
            let info = window.get(rx);
            !duration.is_zero()
                && !info.preferences.reduce_motion
                && !info.suspended
                && !info.occluded
        });
        self.effect(
            move |rx| rolling.get(rx),
            move |cx, enabled| {
                if let Some(timer) = active.take() {
                    timer.cancel(cx);
                }
                if !enabled {
                    shown.set(cx, rest);
                    return;
                }
                let mut elapsed = Duration::ZERO;
                active = Some(cx.on_frame(move |cx, dt| {
                    elapsed = elapsed.saturating_add(dt);
                    let phase = (elapsed.as_secs_f64() / duration.as_secs_f64()).fract();
                    shown.set(cx, phase as f32);
                    true
                }));
            },
        );
        shown.read()
    }

    /// Follow a value. Retargeting starts at the last interpolated value.
    pub fn animate<T: Interpolate>(
        &mut self,
        source: Read<T>,
        duration: Duration,
        easing: Easing,
    ) -> Read<T> {
        let initial = self.peek(|rx| source.get(rx));
        let shown = self.state(initial);
        let mut active: Option<Timer> = None;
        let window = self.window().info();
        let reduced = self.memo(move |rx| window.get(rx).preferences.reduce_motion);
        self.effect(
            move |rx| (source.get(rx), reduced.get(rx)),
            move |cx, (end, reduce_motion)| {
                if let Some(timer) = active.take() {
                    timer.cancel(cx);
                }
                let start = shown.get(cx);
                if reduce_motion || start == end || duration.is_zero() {
                    shown.set(cx, end);
                    return;
                }
                let mut elapsed = Duration::ZERO;
                active = Some(cx.on_frame(move |cx, dt| {
                    elapsed = elapsed.saturating_add(dt);
                    let running = elapsed < duration;
                    let t = easing.sample(elapsed.as_secs_f32() / duration.as_secs_f32());
                    shown.set(
                        cx,
                        if running {
                            start.interpolate(end, t)
                        } else {
                            end
                        },
                    );
                    running
                }));
            },
        );
        shown.read()
    }
}
