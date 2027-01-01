use crate::ui_prelude::*;

use agent::{Goal, GoalStatus};

use super::RailView;

fn goal<'a>(rail: &RailView, cx: &'a ClientUi) -> Option<&'a Goal> {
    rail.workspace_store
        .read(cx)
        .session_status_for(rail.session_id.as_deref(), cx)?
        .goal
        .as_ref()
}

pub(super) fn present(rail: &RailView, cx: &ClientUi) -> bool {
    goal(rail, cx).is_some()
}

pub(super) fn summary(rail: &RailView, cx: &ClientUi) -> Option<SmolStr> {
    let goal = goal(rail, cx)?;
    let status = crate::composer::goal_status_label(goal.status);
    let usage = crate::composer::goal_usage_line(goal);
    Some(
        if usage.is_empty() {
            status
        } else {
            format!("{status} · {usage}")
        }
        .into(),
    )
}

pub(super) fn body(
    rail: &RailView,
    window: &mut Surface,
    cx: &mut ModelCx<RailView>,
) -> Option<Widget> {
    let goal = rail
        .motion
        .keep_last("rail-goal", goal(rail, cx).cloned())?;
    let verdict = rail
        .motion
        .shown(
            "rail-goal-last-check",
            goal.last_check
                .clone()
                .filter(|_| goal.status != GoalStatus::Complete),
            window,
            cx,
        )
        .map(|shown| {
            let reason = shown.value.clone();
            shown.fold(
                block()
                    .fill_width()
                    .pad_top(4.0)
                    .text_secondary(false, cx)
                    .child(tr!("composer.goal_last_check", reason = reason.as_str())),
            )
        });
    let objective = rail.motion.cross_fade_part(
        "rail-goal-objective",
        goal.objective.clone(),
        window,
        cx,
        |objective, _, cx| {
            block()
                .fill_width()
                .text_body(false, cx)
                .fg(cx)
                .child(objective.clone())
                .widget()
        },
    );
    Some(kids!(vstack().full_min().pad_x(4.0), objective, ..verdict).widget())
}
