use crate::ui_prelude::*;
use std::borrow::Cow;
use std::time::Duration;

use crate::scene::RichText;
use crate::scene::RunStyle;
use crate::scene::{Activation, Block, Control};
use crate::session::Task;
use crate::widgets::spinner::Spinner;
use fuju::Role;
use std::rc::Rc;

use super::super::model::{TurnTimeClause, format_elapsed, format_local_time, turn_time_clauses};
use crate::time::now_millis;
use tcode_core::session::TurnMeta;

struct WorkingIndicator {
    id: ViewKey,
    started_at: Option<u64>,
    stopping: bool,
}

impl Control for WorkingIndicator {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let started_at = (!self.stopping).then_some(self.started_at).flatten();
        let stopping = self.stopping;
        window.local(
            (self.id, (started_at.unwrap_or(0), u64::from(stopping))),
            cx,
            |_, _| WorkingClock {
                started_at,
                stopping,
                tick: None,
            },
        )
    }
}

struct WorkingClock {
    started_at: Option<u64>,
    stopping: bool,
    tick: Option<Task<()>>,
}

impl Component for WorkingClock {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        if !cx.reduce_motion() || self.started_at.is_none() {
            self.tick = None;
        } else if self.tick.is_none() {
            self.tick = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.clock().sleep(Duration::from_millis(100)).await;
                    if this.update(cx, |_, cx| cx.changed()).is_err() {
                        break;
                    }
                }
            }));
        }
        working_indicator("working".into(), self.started_at, self.stopping, window, cx)
    }
}

pub(crate) fn shimmer_label(id: SmolStr, label: Cow<'static, str>, cx: &ClientUi) -> Widget {
    let muted = cx.theme().muted_foreground;
    let foreground = cx.theme().foreground;
    let label = SmolStr::from(label.as_ref());
    let text = Widget::cycle(
        Duration::from_millis(1400),
        0.,
        (label, muted, foreground),
        |(label, muted, foreground), phase, _| {
            use unicode_segmentation::UnicodeSegmentation;
            let count = label.graphemes(true).count().max(1) as f32;
            let center = -0.15 + phase * 1.3;
            let highlights = label
                .grapheme_indices(true)
                .enumerate()
                .map(|(i, (start, glyph))| {
                    let position = (i as f32 + 0.5) / count;
                    let intensity = (1. - (position - center).abs() / 0.15).clamp(0., 1.);
                    let color = crate::theme::mix(muted, foreground, intensity);
                    (
                        start..start + glyph.len(),
                        RunStyle {
                            color: Some(color),
                            ..Default::default()
                        },
                    )
                });
            block().child(RichText::new(label.clone()).with_highlights(highlights))
        },
    );
    block().id(id).text_body(false, cx).child(text).widget()
}

pub(crate) fn working_indicator(
    id: SmolStr,
    started_at: Option<u64>,
    stopping: bool,
    window: &mut Surface,
    cx: &ClientUi,
) -> impl IntoWidget {
    const DELAYS_MS: [u64; 9] = [90, 180, 270, 0, 90, 180, 90, 180, 270];
    const CYCLE_MS: u64 = 650;

    let foreground = cx.theme().foreground;
    let pixels = Widget::cycle(
        Duration::from_millis(CYCLE_MS),
        0.,
        foreground,
        |color, delta, _| {
            block()
                .grid()
                .grid_cols(3)
                .gap(1.5)
                .children(DELAYS_MS.map(|delay_ms| {
                    let phase = (delta + 1. - delay_ms as f32 / CYCLE_MS as f32) % 1.;
                    let triangle = 1. - (phase * 2. - 1.).abs();
                    let eased = triangle * triangle * (3. - 2. * triangle);
                    block()
                        .size(4.)
                        .round(1.)
                        .background(color)
                        .opacity(0.15 + eased * 0.85)
                }))
        },
    );

    let label = if stopping {
        tr!("background.stopping")
    } else {
        tr!("chat.working")
    };
    let timer = started_at.map(|start| {
        let elapsed = format_elapsed(now_millis(cx).saturating_sub(start));
        let theme = cx.theme();
        let typography = &theme.tokens.typography;
        let drop = crate::typography::baseline_below_centre(
            SmolStr::from(label.clone().into_owned()),
            theme.font_family.clone(),
            typography.sm.size,
            window,
        ) - crate::typography::baseline_below_centre(
            SmolStr::from(elapsed.clone()),
            typography.mono.clone(),
            typography.xs.size,
            window,
        );
        block().text_meta_mono(false, cx).top(drop).child(elapsed)
    });
    kids!(
        hstack().gap(10.).items_center().muted_fg(cx),
        pixels,
        shimmer_label(ss!("{id}-label"), label, cx),
        ..timer
    )
}

pub(crate) type ClickHandler = Rc<dyn Fn(&Activation, &mut Surface, &mut ClientUi)>;

#[derive(Clone)]
pub(crate) struct RunningActivityRow {
    pub(crate) id: String,
    pub(crate) icon: SmolStr,
    pub(crate) label: String,
    pub(crate) mono: bool,
    pub(crate) on_click: ClickHandler,
}

const MAX_SHOWN_RUNNING_ACTIVITIES: usize = 3;

#[derive(Clone)]
pub(crate) struct Worker {
    pub(crate) glyph: Icon,
    pub(crate) label: String,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn turn_working_indicator(
    turn: usize,
    started_at: Option<u64>,
    stopping: bool,
    worker: Option<Worker>,
    served_model: Option<String>,
    running_activities: &[RunningActivityRow],
    motion: &crate::motion::owned::Owned,
    cx: &ClientUi,
) -> Widget {
    let motion = motion.clone();
    let warning = cx.theme().warning_foreground;
    let primary = cx.theme().primary;
    let muted = cx.theme().muted_foreground;
    let radius = crate::material::radius_chip(cx);
    let header = kids!(
        hstack()
            .gap(8.0)
            .items_center()
            .text_body(false, cx)
            .ink(muted),
        WorkingIndicator {
            id: ss!("working-{turn}").into(),
            started_at,
            stopping,
        },
        ..worker.map(|worker| {
            kids!(
                hstack()
                    .id_dbg(ss!("working-model-{turn}"))
                    .min_width(0.0)
                    .gap(6.0)
                    .items_center(),
                worker.glyph.fixed().xsmall(),
                fade_text(worker.label)
            )
        }),
        crate::motion::Sampled::new(move |window, cx| {
            let id = ss!("served-model-{turn}");
            match motion.shown(id.clone(), served_model, window, cx) {
                Some(served) => {
                    let tooltip = tr_s!("chat.served_model_tooltip");
                    served.fade(
                        kids!(
                            hstack().id(id).gap(4.0).items_center().ink(warning),
                            crate::icon::Icon::new(crate::icon::IconName::TriangleAlert),
                            fade_text(served.value.clone())
                        )
                        .with_text_tooltip(tooltip),
                    )
                }
                None => crate::empty(),
            }
        })
    );
    if stopping || running_activities.is_empty() {
        return header.widget();
    }
    let shown = running_activities.len().min(MAX_SHOWN_RUNNING_ACTIVITIES);
    let more = running_activities.len().saturating_sub(shown);
    let rows = running_activities[..shown].iter().map(|row| {
        let selector = row.id.clone();
        let on_click = row.on_click.clone();
        kids!(
            crate::material::accessible_clickable(
                hstack(),
                ss!("working-activity-{}", row.id),
                Role::Button,
                row.label.clone(),
                cx,
            )
            .dbg(format!("working-activity-{selector}"))
            .self_start()
            .max_width(crate::scene::fraction(1.))
            .min_width(0.0)
            .pad_x(6.0)
            .pad_y(2.0)
            .gap(6.0)
            .items_center()
            .round(radius)
            .pointer()
            .ink(muted),
            crate::material::row_hover(radius, cx),
            Spinner::new().color(primary),
            Icon::empty().path(row.icon.clone()).xsmall().ink(muted),
            block()
                .grow_clip()
                .map_view(|text| {
                    if row.mono {
                        text.text_meta_mono(false, cx)
                    } else {
                        text.text_secondary(false, cx)
                    }
                })
                .child(fade_text(row.label.clone()))
        )
        .on_activate(move |event, window, cx| on_click(event, window, cx))
    });
    kids!(vstack()
        .full_min()
        .gap(4.0), header, ..rows, if more > 0 => block()
                    .pad_x(6.0)
                    .text_secondary(false, cx)
                    .ink(muted)
                    .child(tr!("chat.working_activities_more", count = more)))
    .widget()
}

fn turn_time_footer(
    id: SmolStr,
    clauses: Vec<TurnTimeClause>,
    actions: Option<Widget>,
    before_time: Option<Widget>,
    window: &Surface,
    cx: &ClientUi,
) -> Block {
    let warning = cx.theme().warning_foreground;
    let typography = &cx.theme().tokens.typography;
    let below_centre = |text: &str| {
        crate::typography::baseline_below_centre(
            SmolStr::from(text.to_owned()),
            typography.mono.clone(),
            typography.xs.size,
            window,
        )
    };
    let mono_baseline = below_centre("0");
    kids!(
        hstack()
            .id(id)
            .fill_width()
            .gap(6.0)
            .items_center()
            .text_meta_mono(false, cx),
        ..actions.map(|actions| block().fixed().child(actions)),
        kids!(
            hstack().grow_clip().justify_end(),
            ..before_time.map(|before| block().fixed().pad_right(6.0).child(before)),
            ..clauses.into_iter().enumerate().map(|(index, clause)| {
                let selector = clause.selector;
                let drop = mono_baseline - below_centre(&clause.text);
                let lead = if index > 0 { " · " } else { "" };
                let line = format!("{lead}{}", clause.text);
                let highlights = clause.warning.then(|| {
                    let style = crate::scene::RunStyle {
                        color: Some(warning),
                        ..Default::default()
                    };
                    (lead.len()..line.len(), style)
                });
                block()
                    .id(selector)
                    .clip_min()
                    .flex_shrink(SHRINK_STEP.powi(index as i32))
                    .top(drop)
                    .dbg(selector)
                    .child(fade_text(line).with_highlights(highlights))
                    .when_some(clause.tooltip, |text, tooltip| {
                        text.with_text_tooltip(tooltip)
                    })
            })
        )
    )
}

const SHRINK_STEP: f32 = 1000.;

pub(crate) fn finished_turn_time(
    timestamp: Option<u64>,
    turn: &TurnMeta,
    served_model: Option<&str>,
    actions: Option<Widget>,
    before_time: Option<Widget>,
    window: &Surface,
    cx: &ClientUi,
) -> Block {
    let clauses = turn_time_clauses(
        timestamp.map(format_local_time),
        turn.timing,
        turn.cost_usd,
        served_model,
    );
    turn_time_footer(
        ss!("turn-time-{}", timestamp.unwrap_or_default()),
        clauses,
        actions,
        before_time,
        window,
        cx,
    )
}
