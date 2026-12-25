use crate::motion::Instant;
use crate::ui_prelude::*;
use gpui::{Bounds, ContentMask, Hsla, Subscription, canvas, fill, point, size};
use tcode_client::speech::{LEVEL_PERIOD, SpeechStatus, recording_seconds};

use super::client::SpeechState;

const GAP: f32 = 3.;
const EDGE_FADE: f32 = 24.;
const CATCH_UP: f64 = 3.;
const SETTLE: f64 = 1.75;

#[derive(Default)]
struct Playhead {
    at: f64,
    since: Option<Instant>,
}

impl Playhead {
    fn advance(&mut self, heard: u64, now: Instant, glide: bool) -> f64 {
        let heard = heard as f64;
        if !glide {
            *self = Self {
                at: heard,
                since: None,
            };
            return heard;
        }
        let stepped = self.since.map_or(0., |since| {
            now.saturating_duration_since(since).as_secs_f64() / LEVEL_PERIOD.as_secs_f64()
        });
        let mut at = (self.at + stepped).min(heard);
        if heard - at > CATCH_UP {
            at = heard - SETTLE;
        }
        *self = Self {
            at,
            since: (at < heard).then_some(now),
        };
        at
    }
}

pub(super) struct TakeStrip {
    state: Entity<SpeechState>,
    compact: bool,
    playhead: Playhead,
    _state: Subscription,
}

impl TakeStrip {
    pub(super) fn new(state: Entity<SpeechState>, compact: bool, cx: &mut Context<Self>) -> Self {
        let _state = cx.observe(&state, |_, _, cx| cx.notify());
        Self {
            state,
            compact,
            playhead: Playhead::default(),
            _state,
        }
    }

    pub(super) fn set_compact(&mut self, compact: bool, cx: &mut Context<Self>) {
        self.compact = compact;
        cx.notify();
    }
}

impl Render for TakeStrip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.state.read(cx);
        let recording = state.active_take().is_some();
        let hearing = recording && state.status() == SpeechStatus::Recording;
        let limit = state.take().map(|take| recording_seconds(take.max_bytes));
        let heard = state.levels().heard();
        let levels: Vec<f32> = state.levels().recent().collect();
        let at = if recording {
            let now = cx.background_executor().now();
            self.playhead.advance(heard, now, !cx.reduce_motion())
        } else {
            self.playhead.at
        };
        if recording && at < heard as f64 {
            window.request_animation_frame();
        }
        let millis = (at * LEVEL_PERIOD.as_millis() as f64) as u64;
        let (loud, quiet) = (cx.theme().foreground, cx.theme().muted_foreground);
        let ink = crate::motion::step("take-ink", if hearing { loud } else { quiet }, window, cx);
        let typography = &cx.theme().tokens.typography;
        let (height, bar) = if self.compact {
            (px(32.), px(3.))
        } else {
            (px(24.), px(2.))
        };
        let time = kids!(
            h_flex()
                .flex_none()
                .whitespace_nowrap()
                .gap_sm(cx)
                .font_family(typography.mono.clone())
                .text_token(if self.compact {
                    &typography.sm
                } else {
                    &typography.mono_md
                }),
            div().text_color(ink).child(stopwatch(millis)),
            ..limit.map(|limit| div().text_color(quiet).child(format!("/ {}", clock(limit))))
        );
        kids!(
            h_flex().w_full().items_center().gap_md(cx),
            time,
            waveform(levels, heard, at, bar, height, ink)
        )
    }
}

fn stopwatch(millis: u64) -> String {
    let tenths = millis / 100;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

fn clock(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn waveform(
    levels: Vec<f32>,
    heard: u64,
    at: f64,
    bar: Pixels,
    height: Pixels,
    ink: Hsla,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let dot = px(1. / window.scale_factor());
            let pitch = window.pixel_snap(bar + px(GAP));
            let bar = window.pixel_snap(bar).max(dot);
            let pitch = pitch.max(bar + dot);
            let newest =
                window.pixel_snap(bounds.right() - pitch * (at - heard as f64 + 1.) as f32);
            let middle = bounds.center().y;
            let fade = px(EDGE_FADE).min(bounds.size.width / 2.);
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for (back, level) in levels.iter().rev().enumerate() {
                    let left = newest - pitch * back as f32;
                    if left >= bounds.right() {
                        continue;
                    }
                    if left + bar <= bounds.left() {
                        break;
                    }
                    let tall =
                        window.pixel_snap((bounds.size.height * level.clamp(0., 1.)).max(bar));
                    let top = window.pixel_snap(middle - tall / 2.);
                    let rect = Bounds::new(point(left, top), size(bar, tall));
                    let shown = ((left + bar / 2. - bounds.left()) / fade).clamp(0., 1.);
                    window.paint_quad(fill(rect, ink.opacity(shown)).corner_radii(bar / 2.));
                }
            });
        },
    )
    .flex_1()
    .min_w_0()
    .h(height)
}
