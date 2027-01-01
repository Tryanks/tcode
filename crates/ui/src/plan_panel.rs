use crate::scene::Interactive as _;
use crate::scene::Scroller;
use crate::ui_prelude::*;
use crate::widgets::spinner::Spinner;
use agent::{PlanStep, PlanStepStatus};

use crate::material;
use crate::store::WorkspaceStore;

pub struct PlanPanel {
    store: Model<WorkspaceStore>,
    session_id: Option<String>,
    vscroll: Scroller,
    last: (Option<String>, Vec<PlanStep>),
}

impl PlanPanel {
    pub fn new(store: Model<WorkspaceStore>, session_id: Option<String>) -> Self {
        Self {
            store,
            session_id,
            vscroll: Scroller::new(),
            last: (None, Vec::new()),
        }
    }

    pub(crate) fn set_session(&mut self, session_id: Option<String>, cx: &mut ModelCx<Self>) {
        if self.session_id != session_id {
            self.session_id = session_id;
            cx.changed();
        }
    }

    fn render_empty(&self, cx: &mut ModelCx<Self>) -> Widget {
        material::empty_state(
            Icon::new(IconName::ListOrdered),
            tr!("tasks.empty_title"),
            tr!("tasks.empty_desc"),
            cx,
        )
        .widget()
    }
}

impl Component for PlanPanel {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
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
        let body = crate::motion::CrossFade::binary("plan-panel", !empty, window, cx)
            .fill()
            .render_pair(
                window,
                cx,
                |_, cx| self.render_empty(cx),
                |window, cx| {
                    let compact = crate::window_seam::window_is_compact(window, cx);
                    let inset = if compact {
                        material::COMPACT_PAGE_INSET
                    } else {
                        material::CARD_INSET
                    };
                    let (explanation, steps) = self.last.clone();
                    let column = kids!(vstack()
                        .full_min()
                        .pad_x(inset)
                        .pad_y(12.0), ..render_explanation(
                            "plan-explanation",
                            explanation,
                            compact,
                            window,
                            cx,
                        ), if !steps.is_empty() => kids!(vstack()
                                    .fill_width()
                                    .gap(4.0), block()
                                            .pad_top(4.0)
                                            .text_caption(cx)
                                            .child(fade_text(tr!("tasks.steps"))), material::rail_detail(
                                        render_steps(
                                            "plan-steps",
                                            &steps,
                                            compact,
                                            StepLayout::Marked,
                                            window,
                                            cx,
                                        ),
                                        cx,
                                    )));
                    vstack()
                        .fill()
                        .child(crate::scroll::page_viewport(
                            "plan-scroll-bounce",
                            &self.vscroll,
                            block()
                                .id("plan-scroll")
                                .grow_min_h()
                                .overflow_y_scroll()
                                .track_scroll(&self.vscroll)
                                .child(column),
                        ))
                        .widget()
                },
            );
        vstack().fill().child(body.fill())
    }
}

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
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Option<Widget> {
    crate::motion::fold_opt(id, explanation, window, cx, |text, _, cx| {
        block()
            .fill_width()
            .pad_bottom(cx.theme().tokens.spacing.sm)
            .text_secondary(compact, cx)
            .muted_fg(cx)
            .child(text.clone())
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepLayout {
    Marked,
    Dense,
}

pub(crate) fn render_steps(
    id: &'static str,
    steps: &[PlanStep],
    compact: bool,
    layout: StepLayout,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let mut seen = std::collections::HashMap::<&str, usize>::new();
    let keyed = steps.iter().map(|step| {
        let repeat = seen.entry(step.step.as_str()).or_default();
        let key = ss!("{repeat}:{}", step.step);
        *repeat += 1;
        (key, step.clone())
    });
    crate::motion::keyed(id, keyed, window, cx, |key, step, _, cx| match layout {
        StepLayout::Marked => render_step(key, step, compact, cx),
        StepLayout::Dense => render_dense_step(key, step, compact, cx),
    })
    .render(vstack().full_min().gap(4.0))
}

fn render_step(key: &SmolStr, step: &PlanStep, compact: bool, cx: &ClientUi) -> Widget {
    let muted = cx.theme().muted_foreground;
    let foreground = cx.theme().foreground;
    let primary = cx.theme().primary;
    let status = step.status;
    let marker_id = ss!("plan-step-marker-{key}");
    let text_id = ss!("plan-step-text-{key}");
    let marker = crate::motion::Sampled::new(move |window, cx| {
        crate::motion::cross_fade_part(marker_id, status, window, cx, move |status, _, _| {
            match status {
                PlanStepStatus::Completed => Icon::new(IconName::CircleCheck).ink(muted).widget(),
                PlanStepStatus::InProgress => Spinner::new().color(primary).widget(),
                PlanStepStatus::Pending => Icon::new(IconName::CircleDot).ink(muted).widget(),
            }
        })
    });
    let completed = status == PlanStepStatus::Completed;
    let label = step.step.clone();
    let text = crate::motion::Sampled::new(move |window, cx| {
        let color = crate::motion::step(
            text_id,
            if completed { muted } else { foreground },
            window,
            cx,
        );
        block()
            .grow_min()
            .ink(color)
            .when(completed, |text| text.line_through())
            .child(label)
            .widget()
    });

    let key = key.clone();
    kids!(
        hstack()
            .id(ss!("plan-step-{key}"))
            .dbg(format!("plan-step-{key}"))
            .fill_width()
            .pad_y(4.0)
            .gap(8.0)
            .items_start()
            .text_body(compact, cx),
        hstack()
            .fixed()
            .height(if compact {
                cx.theme().tokens.typography.md.line_height
            } else {
                cx.theme().tokens.typography.sm.line_height
            })
            .child(marker),
        text
    )
    .widget()
}

fn render_dense_step(key: &SmolStr, step: &PlanStep, compact: bool, cx: &ClientUi) -> Widget {
    let theme = cx.theme();
    let (muted, foreground, primary) = (theme.muted_foreground, theme.foreground, theme.primary);
    let status = step.status;
    let completed = status == PlanStepStatus::Completed;
    let text_id = ss!("plan-step-text-{key}");
    let label = step.step.clone();
    let text = crate::motion::Sampled::new(move |window, cx| {
        let color = crate::motion::step(
            text_id,
            match status {
                PlanStepStatus::Completed => muted,
                PlanStepStatus::InProgress => primary,
                PlanStepStatus::Pending => foreground,
            },
            window,
            cx,
        );
        block()
            .grow_min()
            .ink(color)
            .when(completed, |text| text.line_through())
            .child(label)
            .widget()
    });
    let spinner_id = ss!("plan-step-spinner-{key}");
    let line_height = if compact {
        cx.theme().tokens.typography.md.line_height
    } else {
        cx.theme().tokens.typography.sm.line_height
    };
    let spinner = crate::motion::Sampled::new(move |window, cx| {
        let running = (status == PlanStepStatus::InProgress).then_some(());
        crate::motion::shown(spinner_id, running, window, cx)
            .map(|shown| {
                shown.fold_across(
                    hstack().height(line_height).pad_left(8.0).child(
                        Spinner::new()
                            .color(primary)
                            .with_size(crate::sizing::Size::XSmall),
                    ),
                )
            })
            .unwrap_or_else(crate::empty)
    });

    let key = key.clone();
    kids!(
        hstack()
            .id(ss!("plan-step-{key}"))
            .dbg(format!("plan-step-{key}"))
            .fill_width()
            .pad_y(4.0)
            .items_start()
            .text_body(compact, cx),
        text,
        spinner
    )
    .widget()
}
