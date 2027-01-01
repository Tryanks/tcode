use crate::ui_prelude::*;

use agent::{PlanStep, PlanStepStatus};
use tcode_protocol::SessionPlan;

use super::RailView;

fn plan<'a>(rail: &RailView, cx: &'a ClientUi) -> Option<&'a SessionPlan> {
    rail.workspace_store
        .read(cx)
        .session_plan_for(rail.session_id.as_deref(), cx)
        .filter(|plan| crate::plan_panel::shown(plan))
}

fn steps<'a>(rail: &RailView, cx: &'a ClientUi) -> Option<&'a [PlanStep]> {
    plan(rail, cx)
        .map(|plan| plan.steps.as_slice())
        .filter(|steps| !steps.is_empty())
}

pub(super) fn present(rail: &RailView, cx: &ClientUi) -> bool {
    plan(rail, cx).is_some()
}

pub(super) fn summary(rail: &RailView, cx: &ClientUi) -> Option<SmolStr> {
    let steps = steps(rail, cx)?;
    let done = steps
        .iter()
        .filter(|step| step.status == PlanStepStatus::Completed)
        .count();
    let progress = tr!("tasks.progress", done = done, total = steps.len());
    Some(
        match steps
            .iter()
            .find(|step| step.status == PlanStepStatus::InProgress)
        {
            Some(step) => format!("{progress} · {}", step.step),
            None => progress.into_owned(),
        }
        .into(),
    )
}

pub(super) fn body(
    rail: &RailView,
    window: &mut Surface,
    cx: &mut ModelCx<RailView>,
) -> Option<Widget> {
    let (explanation, steps) = rail
        .motion
        .keep_last(
            "rail-plan-steps",
            plan(rail, cx).map(|plan| (crate::plan_panel::explanation(plan), plan.steps.clone())),
        )
        .unwrap_or_default();
    if steps.is_empty() && explanation.is_none() {
        return None;
    }
    Some(
        kids!(vstack()
        .full_min(), ..crate::plan_panel::render_explanation(
            "rail-plan-explanation",
            explanation,
            false,
            window,
            cx,
        ), if !steps.is_empty() => crate::plan_panel::render_steps(
                "rail-plan-steps",
                &steps,
                false,
                crate::plan_panel::StepLayout::Dense,
                window,
                cx,
            ))
        .widget(),
    )
}
