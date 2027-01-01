use crate::motion::Instant;
use crate::ui_prelude::*;
use fuju::{Color, Rect};

use crate::session::Subscription;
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
    state: Model<SpeechState>,
    compact: bool,
    playhead: Playhead,
    _state: Subscription,
}

impl TakeStrip {
    pub(super) fn new(state: Model<SpeechState>, compact: bool, cx: &mut ModelCx<Self>) -> Self {
        let _state = cx.observe(&state, |_, _, cx| cx.changed());
        Self {
            state,
            compact,
            playhead: Playhead::default(),
            _state,
        }
    }

    pub(super) fn set_compact(&mut self, compact: bool, cx: &mut ModelCx<Self>) {
        self.compact = compact;
        cx.changed();
    }
}

impl Component for TakeStrip {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let state = self.state.read(cx);
        let recording = state.active_take().is_some();
        let hearing = recording && state.status() == SpeechStatus::Recording;
        let limit = state.take().map(|take| recording_seconds(take.max_bytes));
        let heard = state.levels().heard();
        let levels: Vec<f32> = state.levels().recent().collect();
        let at = if recording {
            let now = cx.clock().now();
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
        let (height, bar) = if self.compact { (32., 3.) } else { (24., 2.) };
        let time = kids!(
            hstack()
                .fixed()
                .single_line()
                .gap_sm(cx)
                .font_family(typography.mono.clone())
                .text_token(if self.compact {
                    &typography.sm
                } else {
                    &typography.mono_md
                }),
            block().ink(ink).child(stopwatch(millis)),
            ..limit.map(|limit| block().ink(quiet).child(format!("/ {}", clock(limit))))
        );
        kids!(
            hstack().fill_width().items_center().gap_md(cx),
            time,
            waveform(levels, heard, at, (bar, height), ink, window.scale_factor())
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
    (bar, height): (f32, f32),
    ink: Color,
    scale: f32,
) -> impl IntoWidget {
    let snap = move |x: f32| (x * scale).round() / scale;
    let dot = 1. / scale;
    let pitch = snap(bar + GAP);
    let bar = snap(bar).max(dot);
    let pitch = pitch.max(bar + dot);
    crate::scene::canvas(move |canvas| {
        let width = canvas.size.width;
        let newest = snap(width - pitch * (at - heard as f64 + 1.) as f32);
        let fade = EDGE_FADE.min(width / 2.).max(dot);
        for (back, level) in levels.iter().rev().enumerate() {
            let x = newest - pitch * back as f32;
            if x >= width {
                continue;
            }
            if x + bar <= 0. {
                break;
            }
            let h = snap((canvas.size.height * level.clamp(0., 1.)).max(bar));
            let y = snap((canvas.size.height - h) / 2.);
            let shown = ((x + bar / 2.) / fade).clamp(0., 1.);
            canvas.fill(Rect::new(x, y, bar, h), ink.opacity(shown), bar / 2.);
        }
    })
    .clip()
    .grow()
    .min_width(0.)
    .height(height)
}
