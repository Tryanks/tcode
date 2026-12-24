use crate::ui_prelude::*;
use std::borrow::Cow;
use std::time::Duration;

use crate::widgets::spinner::Spinner;
use gpui::{
    Animation, AnimationExt as _, ClickEvent, Div, Hsla, RenderOnce, Role, Stateful, StyledText,
    Task,
};
use std::rc::Rc;

use super::super::model::{TurnTimeClause, format_elapsed, format_local_time, turn_time_clauses};
use crate::time::now_millis;
use tcode_core::session::TurnMeta;

type Shown = (Option<u64>, bool);

#[derive(IntoElement)]
struct WorkingIndicator {
    id: ElementId,
    started_at: Option<u64>,
    stopping: bool,
}

impl RenderOnce for WorkingIndicator {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let started_at = (!self.stopping).then_some(self.started_at).flatten();
        let stopping = self.stopping;
        window.with_global_id(self.id, |id, window| {
            window.with_element_state(id, |held: Option<(Shown, Entity<WorkingClock>)>, _| {
                let view = match held {
                    Some((held, view)) if held == (started_at, stopping) => view,
                    _ => cx.new(|_| WorkingClock {
                        started_at,
                        stopping,
                        tick: None,
                    }),
                };
                (view.clone(), ((started_at, stopping), view))
            })
        })
    }
}

struct WorkingClock {
    started_at: Option<u64>,
    stopping: bool,
    tick: Option<Task<()>>,
}

impl Render for WorkingClock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.reduce_motion() || self.started_at.is_none() {
            self.tick = None;
        } else if self.tick.is_none() {
            self.tick = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        }
        working_indicator("working".into(), self.started_at, self.stopping, window, cx)
    }
}

pub(crate) fn shimmer_label(id: SharedString, label: Cow<'static, str>, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let foreground = cx.theme().foreground;
    let char_starts = label
        .char_indices()
        .map(|(start, _)| start)
        .collect::<Vec<_>>();
    let char_count = char_starts.len().max(1) as f32;

    h_flex()
        .gap(px(0.))
        .text_body(false, cx)
        .children(char_starts.iter().enumerate().map(|(index, &start)| {
            let end = char_starts.get(index + 1).copied().unwrap_or(label.len());
            let glyph = SharedString::from(label[start..end].to_owned());
            let animation_id = ss!("{id}-glyph-{index}");
            let position = (index as f32 + 0.5) / char_count;

            div().child(StyledText::new(glyph)).with_animation(
                animation_id,
                Animation::new(Duration::from_millis(1400)).repeat_synced(),
                move |element, delta| {
                    let center = -0.15 + delta * 1.3;
                    let intensity = (1. - (position - center).abs() / 0.15).clamp(0., 1.);
                    element.text_color(Hsla {
                        h: muted.h + (foreground.h - muted.h) * intensity,
                        s: muted.s + (foreground.s - muted.s) * intensity,
                        l: muted.l + (foreground.l - muted.l) * intensity,
                        a: muted.a + (foreground.a - muted.a) * intensity,
                    })
                },
            )
        }))
        .into_any_element()
}

pub(crate) fn working_indicator(
    id: SharedString,
    started_at: Option<u64>,
    stopping: bool,
    window: &mut Window,
    cx: &App,
) -> impl IntoElement {
    const DELAYS_MS: [u64; 9] = [90, 180, 270, 0, 90, 180, 90, 180, 270];
    const CYCLE_MS: u64 = 650;

    let foreground = cx.theme().foreground;
    let mut pixels = div().grid().grid_cols(3).gap(px(1.5));
    for (cell, delay_ms) in DELAYS_MS.into_iter().enumerate() {
        let animation_id = ss!("{id}-pixel-{cell}");
        pixels = pixels.child(
            div()
                .size(px(4.))
                .rounded(px(1.))
                .bg(foreground)
                .with_animation(
                    animation_id,
                    Animation::new(Duration::from_millis(CYCLE_MS)).repeat_synced(),
                    move |element, delta| {
                        let phase = (delta + 1. - delay_ms as f32 / CYCLE_MS as f32) % 1.;
                        let triangle = 1. - (phase * 2. - 1.).abs();
                        let eased = triangle * triangle * (3. - 2. * triangle);
                        element.opacity(0.15 + eased * 0.85)
                    },
                ),
        );
    }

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
            SharedString::from(label.clone().into_owned()),
            theme.font_family.clone(),
            typography.sm.size,
            window,
        ) - crate::typography::baseline_below_centre(
            SharedString::from(elapsed.clone()),
            typography.mono.clone(),
            typography.xs.size,
            window,
        );
        div()
            .text_meta_mono(false, cx)
            .relative()
            .top(drop)
            .child(elapsed)
    });
    kids!(
        h_flex().gap(px(10.)).items_center().muted_fg(cx),
        pixels,
        shimmer_label(ss!("{id}-label"), label, cx),
        ..timer
    )
}

pub(crate) type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Clone)]
pub(crate) struct RunningActivityRow {
    pub(crate) id: String,
    pub(crate) icon: SharedString,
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
    cx: &App,
) -> AnyElement {
    let motion = motion.clone();
    let warning = cx.theme().warning_foreground;
    let primary = cx.theme().primary;
    let muted = cx.theme().muted_foreground;
    let radius = crate::material::radius_chip(cx);
    let header = kids!(
        h_flex()
            .gap_2()
            .items_center()
            .text_body(false, cx)
            .text_color(muted),
        WorkingIndicator {
            id: ss!("working-{turn}").into(),
            started_at,
            stopping,
        },
        ..worker.map(|worker| {
            kids!(
                h_flex()
                    .id_dbg(ss!("working-model-{turn}"))
                    .min_w_0()
                    .gap_1p5()
                    .items_center(),
                worker.glyph.flex_none().xsmall(),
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
                            h_flex().id(id).gap_1().items_center().text_color(warning),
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
        return header.into_any_element();
    }
    let shown = running_activities.len().min(MAX_SHOWN_RUNNING_ACTIVITIES);
    let more = running_activities.len().saturating_sub(shown);
    let rows = running_activities[..shown].iter().map(|row| {
        let selector = row.id.clone();
        let on_click = row.on_click.clone();
        kids!(
            crate::material::accessible_clickable(
                h_flex(),
                ss!("working-activity-{}", row.id),
                Role::Button,
                row.label.clone(),
                cx,
            )
            .dbg(format!("working-activity-{selector}"))
            .relative()
            .self_start()
            .max_w_full()
            .min_w_0()
            .px_1p5()
            .py_0p5()
            .gap_1p5()
            .items_center()
            .rounded(radius)
            .cursor_pointer()
            .text_color(muted),
            crate::material::row_hover(radius, cx),
            Spinner::new().color(primary),
            Icon::empty()
                .path(row.icon.clone())
                .xsmall()
                .text_color(muted),
            div()
                .grow_clip()
                .map(|text| {
                    if row.mono {
                        text.text_meta_mono(false, cx)
                    } else {
                        text.text_secondary(false, cx)
                    }
                })
                .child(fade_text(row.label.clone()))
        )
        .on_click(move |event, window, cx| on_click(event, window, cx))
    });
    kids!(v_flex()
        .full_min()
        .gap_1(), header, ..rows, if more > 0 => div()
                    .px_1p5()
                    .text_secondary(false, cx)
                    .text_color(muted)
                    .child(tr!("chat.working_activities_more", count = more)))
    .into_any_element()
}

fn turn_time_footer(
    id: SharedString,
    clauses: Vec<TurnTimeClause>,
    actions: Option<AnyElement>,
    before_time: Option<AnyElement>,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let warning = cx.theme().warning_foreground;
    let typography = &cx.theme().tokens.typography;
    let below_centre = |text: &str| {
        crate::typography::baseline_below_centre(
            SharedString::from(text.to_owned()),
            typography.mono.clone(),
            typography.xs.size,
            window,
        )
    };
    let mono_baseline = below_centre("0");
    kids!(
        h_flex()
            .id(id)
            .w_full()
            .gap_1p5()
            .items_center()
            .text_meta_mono(false, cx),
        ..actions.map(|actions| div().flex_none().child(actions)),
        kids!(
            h_flex().grow_clip().justify_end(),
            ..before_time.map(|before| div().flex_none().pr_1p5().child(before)),
            ..clauses.into_iter().enumerate().map(|(index, clause)| {
                let selector = clause.selector;
                let drop = mono_baseline - below_centre(&clause.text);
                let lead = if index > 0 { " · " } else { "" };
                let line = format!("{lead}{}", clause.text);
                let highlights = clause.warning.then(|| {
                    let style = gpui::HighlightStyle {
                        color: Some(warning),
                        ..Default::default()
                    };
                    (lead.len()..line.len(), style)
                });
                div()
                    .id(selector)
                    .clip_min()
                    .flex_shrink(SHRINK_STEP.powi(index as i32))
                    .relative()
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
    actions: Option<AnyElement>,
    before_time: Option<AnyElement>,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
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
