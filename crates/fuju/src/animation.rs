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
        Self::new(
            self.x.interpolate(end.x, t),
            self.y.interpolate(end.y, t),
            self.width.interpolate(end.width, t),
            self.height.interpolate(end.height, t),
        )
    }
}
impl Interpolate for Edges {
    fn interpolate(self, end: Self, t: f32) -> Self {
        Self::new(
            self.left.interpolate(end.left, t),
            self.top.interpolate(end.top, t),
            self.right.interpolate(end.right, t),
            self.bottom.interpolate(end.bottom, t),
        )
    }
}
impl Interpolate for Corners {
    fn interpolate(self, end: Self, t: f32) -> Self {
        Self::new(
            self.top_left.interpolate(end.top_left, t),
            self.top_right.interpolate(end.top_right, t),
            self.bottom_right.interpolate(end.bottom_right, t),
            self.bottom_left.interpolate(end.bottom_left, t),
        )
    }
}
impl Interpolate for Color {
    /// Interpolate in premultiplied sRGB so a transparent endpoint cannot
    /// tint the visible part of a fade.
    fn interpolate(self, end: Self, t: f32) -> Self {
        if t <= 0. || self == end {
            return self;
        }
        if t >= 1. {
            return end;
        }
        let start_weight = self.a as f32 * (1. - t);
        let end_weight = end.a as f32 * t;
        let alpha = start_weight + end_weight;
        if alpha == 0. {
            return Self::TRANSPARENT;
        }
        let c = |a: u8, b: u8| {
            ((a as f32 * start_weight + b as f32 * end_weight) / alpha).round() as u8
        };
        Self::rgba(
            c(self.r, end.r),
            c(self.g, end.g),
            c(self.b, end.b),
            alpha.round() as u8,
        )
    }
}

impl Ui<'_> {
    /// Follow a value. Retargeting starts at the last interpolated value.
    pub fn animate<T: Interpolate>(
        &mut self,
        source: Read<T>,
        duration: Duration,
        easing: Easing,
    ) -> Read<T> {
        self.animate_with(source, duration, move |t| easing.sample(t))
    }

    /// Follow a value using an application easing function. The function
    /// receives normalized elapsed time. Completion always uses the exact target.
    pub fn animate_with<T: Interpolate>(
        &mut self,
        source: Read<T>,
        duration: Duration,
        curve: impl Fn(f32) -> f32 + Clone + 'static,
    ) -> Read<T> {
        if duration.is_zero() {
            return source;
        }
        let initial = self.peek(|rx| source.get(rx));
        let shown = self.state(initial);
        let mut active: Option<Timer> = None;
        let window = self.window().info();
        let goal = self.memo(move |rx| (source.get(rx), window.get(rx).preferences.reduce_motion));
        self.effect(
            move |rx| goal.get(rx),
            move |cx, (end, reduce_motion)| {
                if let Some(timer) = active.take() {
                    timer.cancel(cx);
                }
                let start = shown.get(cx);
                if reduce_motion || start == end {
                    shown.set(cx, end);
                    return;
                }
                let curve = curve.clone();
                let mut elapsed = Duration::ZERO;
                active = Some(cx.on_frame(move |cx, dt| {
                    elapsed = elapsed.saturating_add(dt);
                    let running = elapsed < duration;
                    let t = elapsed.as_secs_f32() / duration.as_secs_f32();
                    shown.set(
                        cx,
                        if running {
                            start.interpolate(end, curve(t))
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

    /// Repeat a unit phase while the window can display motion. Use the
    /// resting phase when motion is disabled or the period is zero.
    pub fn cycle(&mut self, period: Duration, rest: f32) -> Read<f32> {
        self.cycle_while(period, rest, |_| true)
    }

    /// Start each active period at zero. Inactive or hidden cycles schedule
    /// no frames. Track application visibility in `active` for offscreen items.
    pub fn cycle_while(
        &mut self,
        period: Duration,
        rest: f32,
        active: impl Fn(&Rx) -> bool + 'static,
    ) -> Read<f32> {
        let phase = self.state(rest);
        if period.is_zero() {
            return phase.read();
        }
        let period = period.as_nanos();
        let window = self.window().info();
        let running = self.memo(move |rx| {
            let info = window.get(rx);
            !info.preferences.reduce_motion && !info.occluded && !info.suspended && active(rx)
        });
        let mut timer: Option<Timer> = None;
        self.effect(
            move |rx| running.get(rx),
            move |cx, run| {
                if let Some(old) = timer.take() {
                    old.cancel(cx);
                }
                if !run {
                    phase.set(cx, rest);
                    return;
                }
                phase.set(cx, 0.);
                let mut nanos = 0;
                timer = Some(cx.on_frame(move |cx, dt| {
                    nanos = (nanos + dt.as_nanos()) % period;
                    phase.set(cx, (nanos as f64 / period as f64) as f32);
                    true
                }));
            },
        );
        phase.read()
    }
}
