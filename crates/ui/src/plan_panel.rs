use crate::icon::{Icon, IconName};
use crate::theme::ActiveTheme as _;
use crate::typography::TextRole as _;
use crate::widgets::spinner::Spinner;
use agent::{PlanStep, PlanStepStatus};
use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_base::{InteractiveElementExt as _, h_flex, v_flex};

use crate::material;
use crate::sizing::Sizable as _;
use crate::store::WorkspaceStore;

const GLIDE: std::time::Duration = std::time::Duration::from_millis(200);

const ROWS: std::time::Duration = std::time::Duration::from_millis(200);

const CHANGE: std::time::Duration = std::time::Duration::from_millis(200);

/// How long what is drawn here only some of the time takes to come in or go.
const SHOW: std::time::Duration = std::time::Duration::from_millis(200);

pub struct PlanPanel {
    store: Entity<WorkspaceStore>,
    session_id: Option<String>,
    vscroll: ScrollHandle,
    last: (Option<String>, Vec<PlanStep>),
}

impl PlanPanel {
    pub fn new(store: Entity<WorkspaceStore>, session_id: Option<String>) -> Self {
        Self {
            store,
            session_id,
            vscroll: ScrollHandle::new(),
            last: (None, Vec::new()),
        }
    }

    pub(crate) fn set_session(&mut self, session_id: Option<String>, cx: &mut Context<Self>) {
        if self.session_id != session_id {
            self.session_id = session_id;
            cx.notify();
        }
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        material::empty_state(
            Icon::new(IconName::ListOrdered),
            crate::tr!("tasks.empty_title"),
            crate::tr!("tasks.empty_desc"),
            cx,
        )
        .into_any_element()
    }
}

impl Render for PlanPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let plan = self
            .store
            .read(cx)
            .session_plan_for(self.session_id.as_deref(), cx)
            .filter(|plan| shown(plan))
            .map(|plan| (explanation(plan), plan.steps.clone()));
        let empty = plan.is_none();
        if let Some(plan) = plan {
            self.last = plan;
        }
        let fade =
            crate::motion::CrossFade::new("plan-panel", usize::from(!empty), 2, CHANGE, window, cx)
                .fill();
        let mut layers = Vec::new();
        if fade.shows(0) {
            layers.push((0, self.render_empty(cx)));
        }
        if fade.shows(1) {
            let compact = crate::window_seam::window_is_compact(window, cx);
            let inset = if compact {
                material::COMPACT_PAGE_INSET
            } else {
                material::CARD_INSET
            };
            let (explanation, steps) = self.last.clone();
            let column = v_flex()
                .w_full()
                .min_w_0()
                .px(px(inset))
                .py_3()
                .children(render_explanation(
                    "plan-explanation",
                    explanation,
                    compact,
                    window,
                    cx,
                ))
                .when(!steps.is_empty(), |column| {
                    column.child(
                        v_flex()
                            .w_full()
                            .gap_1()
                            .child(
                                div()
                                    .pt_1()
                                    .text_caption(cx)
                                    .child(crate::widgets::fade_text(crate::tr!("tasks.steps"))),
                            )
                            .child(material::rail_detail(
                                render_steps(
                                    "plan-steps",
                                    &steps,
                                    compact,
                                    StepLayout::Marked,
                                    window,
                                    cx,
                                ),
                                cx,
                            )),
                    )
                });
            layers.push((
                1,
                v_flex()
                    .size_full()
                    .child(crate::scroll::page_viewport(
                        "plan-scroll-bounce",
                        &self.vscroll,
                        div()
                            .id("plan-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .lock_scroll_axis()
                            .track_scroll(&self.vscroll)
                            .child(column),
                    ))
                    .into_any_element(),
            ));
        }
        v_flex().size_full().child(fade.render(layers).size_full())
    }
}

/// Whether `plan` has anything to show: steps, or only what the agent said
/// of it.
pub(crate) fn shown(plan: &tcode_protocol::SessionPlan) -> bool {
    !plan.steps.is_empty() || explanation(plan).is_some()
}

pub(crate) fn explanation(plan: &tcode_protocol::SessionPlan) -> Option<String> {
    plan.explanation
        .as_deref()
        .map(str::trim)
        .filter(|explanation| !explanation.is_empty())
        .map(str::to_owned)
}

pub(crate) fn render_explanation(
    id: &'static str,
    explanation: Option<String>,
    compact: bool,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let shown = crate::motion::shown(id, explanation, SHOW, window, cx)?;
    Some(
        shown.fold(
            div()
                .w_full()
                .pb(cx.theme().tokens.spacing.sm)
                .text_secondary(compact, cx)
                .text_color(cx.theme().muted_foreground)
                .child(shown.value.clone()),
        ),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepLayout {
    /// A marker column before each step's text.
    Marked,
    Dense,
}

pub(crate) fn render_steps(
    id: &'static str,
    steps: &[PlanStep],
    compact: bool,
    layout: StepLayout,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let mut seen = std::collections::HashMap::<&str, usize>::new();
    let keyed = steps.iter().map(|step| {
        let repeat = seen.entry(step.step.as_str()).or_default();
        let key = SharedString::from(format!("{repeat}:{}", step.step));
        *repeat += 1;
        (key, step.clone())
    });
    crate::motion::keyed(
        id,
        keyed,
        ROWS,
        window,
        cx,
        |key, step, _, cx| match layout {
            StepLayout::Marked => render_step(key, step, compact, cx),
            StepLayout::Dense => render_dense_step(key, step, compact, cx),
        },
    )
    .render(v_flex().w_full().min_w_0().gap_1())
}

fn render_step(key: &SharedString, step: &PlanStep, compact: bool, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let foreground = cx.theme().foreground;
    let primary = cx.theme().primary;
    let status = step.status;
    let marker_id = SharedString::from(format!("plan-step-marker-{key}"));
    let text_id = SharedString::from(format!("plan-step-text-{key}"));
    let marker = crate::motion::Sampled::new(move |window, cx| {
        crate::motion::cross_fade_part(
            marker_id,
            status,
            CHANGE,
            window,
            cx,
            move |status, _, _| match status {
                PlanStepStatus::Completed => Icon::new(IconName::CircleCheck)
                    .text_color(muted)
                    .into_any_element(),
                PlanStepStatus::InProgress => Spinner::new().color(primary).into_any_element(),
                PlanStepStatus::Pending => Icon::new(IconName::CircleDot)
                    .text_color(muted)
                    .into_any_element(),
            },
        )
    });
    let completed = status == PlanStepStatus::Completed;
    let label = step.step.clone();
    let text = crate::motion::Sampled::new(move |window, cx| {
        let color = gpui_base::motion::transition(
            text_id,
            if completed { muted } else { foreground },
            gpui_base::motion::Transition::new(GLIDE),
            window,
            cx,
        );
        div()
            .flex_1()
            .min_w_0()
            .text_color(color)
            .when(completed, |text| text.line_through())
            .child(label)
            .into_any_element()
    });

    let key = key.clone();
    h_flex()
        .id(SharedString::from(format!("plan-step-{key}")))
        .debug_selector(move || format!("plan-step-{key}"))
        .w_full()
        .py_1()
        .gap_2()
        .items_start()
        .text_body(compact, cx)
        .child(
            h_flex()
                .flex_none()
                .h(if compact {
                    cx.theme().tokens.typography.md.line_height
                } else {
                    cx.theme().tokens.typography.sm.line_height
                })
                .child(marker),
        )
        .child(text)
        .into_any_element()
}

fn render_dense_step(key: &SharedString, step: &PlanStep, compact: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (muted, foreground, primary) = (theme.muted_foreground, theme.foreground, theme.primary);
    let status = step.status;
    let completed = status == PlanStepStatus::Completed;
    let text_id = SharedString::from(format!("plan-step-text-{key}"));
    let label = step.step.clone();
    let text = crate::motion::Sampled::new(move |window, cx| {
        let color = gpui_base::motion::transition(
            text_id,
            match status {
                PlanStepStatus::Completed => muted,
                PlanStepStatus::InProgress => primary,
                PlanStepStatus::Pending => foreground,
            },
            gpui_base::motion::Transition::new(GLIDE),
            window,
            cx,
        );
        div()
            .flex_1()
            .min_w_0()
            .text_color(color)
            .when(completed, |text| text.line_through())
            .child(label)
            .into_any_element()
    });
    let spinner_id = SharedString::from(format!("plan-step-spinner-{key}"));
    let line_height = if compact {
        cx.theme().tokens.typography.md.line_height
    } else {
        cx.theme().tokens.typography.sm.line_height
    };
    let spinner = crate::motion::Sampled::new(move |window, cx| {
        let running = (status == PlanStepStatus::InProgress).then_some(());
        crate::motion::shown(spinner_id, running, CHANGE, window, cx)
            .map(|shown| {
                shown.fold_across(
                    h_flex().h(line_height).pl_2().child(
                        Spinner::new()
                            .color(primary)
                            .with_size(crate::sizing::Size::XSmall),
                    ),
                )
            })
            .unwrap_or_else(|| div().into_any_element())
    });

    let key = key.clone();
    h_flex()
        .id(SharedString::from(format!("plan-step-{key}")))
        .debug_selector(move || format!("plan-step-{key}"))
        .w_full()
        .py_1()
        .items_start()
        .text_body(compact, cx)
        .child(text)
        .child(spinner)
        .into_any_element()
}
