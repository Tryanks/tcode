use super::super::*;
use crate::widgets::Collapsible;
use crate::widgets::menu::{ContextMenuExt as _, CopyText};
use agent::{Goal, GoalStatus};

pub(crate) fn status_label(status: GoalStatus) -> String {
    match status {
        GoalStatus::Active => tr!("composer.goal_active"),
        GoalStatus::Paused => tr!("composer.goal_paused"),
        GoalStatus::Blocked => tr!("composer.goal_blocked"),
        GoalStatus::UsageLimited => tr!("composer.goal_usage_limited"),
        GoalStatus::BudgetLimited => tr!("composer.goal_budget_limited"),
        GoalStatus::Complete => tr!("composer.goal_complete"),
    }
    .into_owned()
}

fn status_mark(status: GoalStatus, cx: &ClientUi) -> (IconName, Color) {
    let theme = cx.theme();
    match status {
        GoalStatus::Active => (IconName::CircleDot, theme.primary),
        GoalStatus::Paused => (IconName::Pause, theme.muted_foreground),
        GoalStatus::Complete => (IconName::CircleCheck, theme.success_foreground),
        GoalStatus::Blocked | GoalStatus::UsageLimited | GoalStatus::BudgetLimited => {
            (IconName::TriangleAlert, theme.warning_foreground)
        }
    }
}

pub(crate) fn usage_line(goal: &Goal) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(secs) = goal.time_used_secs.filter(|secs| *secs > 0) {
        parts.push(crate::chat::model::format_elapsed_seconds(secs * 1000));
    }
    match (goal.tokens_used, goal.token_budget) {
        (used, Some(budget)) => parts.push(tr_s!(
            "composer.goal_tokens_of_budget",
            used = crate::context_meter::format_tokens(Some(used.unwrap_or(0))),
            budget = crate::context_meter::format_tokens(Some(budget))
        )),
        (Some(used), None) if used > 0 => parts.push(tr_s!(
            "composer.goal_tokens",
            used = crate::context_meter::format_tokens(Some(used))
        )),
        _ => {}
    }
    if let Some(checks) = goal.checks.filter(|checks| *checks > 0) {
        parts.push(tr_s!("composer.goal_checks", count = checks));
    }
    parts.join(" · ")
}

impl Composer {
    pub(in super::super) fn render_goal_strip(
        &self,
        goal: &Goal,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> impl crate::scene::IntoWidget {
        let state = self.composer_state(cx);
        let goal = goal.clone();
        let control = state.goal_control;
        let enabled = self.interactive(cx) && goal_offered(&state).is_some();
        let (icon, color) = status_mark(goal.status, cx);
        let theme = cx.theme();
        let pause = match goal.status {
            GoalStatus::Active => Some((GoalStatus::Paused, "composer.goal_pause")),
            GoalStatus::Paused | GoalStatus::Blocked | GoalStatus::UsageLimited => {
                Some((GoalStatus::Active, "composer.goal_resume"))
            }
            GoalStatus::BudgetLimited | GoalStatus::Complete => None,
        }
        .filter(|_| control.is_some_and(|control| control.pause));
        let foreground = theme.foreground;
        let touch = self.compact;
        let last_check = self
            .motion
            .shown(
                self.motion_key("goal-last-check"),
                goal.last_check
                    .clone()
                    .filter(|_| goal.status != GoalStatus::Complete),
                window,
                cx,
            )
            .map(|shown| {
                shown.fold(
                    block()
                        .fill_width()
                        .pad_top(2.0)
                        .text_secondary(touch, cx)
                        .child(tr!(
                            "composer.goal_last_check",
                            reason = shown.value.as_str()
                        )),
                )
            });
        let objective = goal.objective.clone();
        let status_icon =
            crate::motion::status_icon(self.motion_id("goal-status"), icon, color, window, cx);
        let pause = self
            .motion
            .shown(self.motion_key("goal-pause"), pause, window, cx)
            .map(|shown| {
                let (status, label) = shown.value;
                let icon = if status == GoalStatus::Paused {
                    IconName::Pause
                } else {
                    IconName::Play
                };
                shown.fold_across(
                    Button::new("goal-pause")
                        .motion(&self.button_motion())
                        .dbg("goal-pause")
                        .ghost_xs()
                        .touch(touch)
                        .icon(icon)
                        .disabled(!enabled)
                        .tooltip(tr!(label))
                        .on_activate(cx.handler(move |this, _, _, cx| {
                            this.workspace_store.update(cx, |store, _cx| {
                                store.set_goal_for(
                                    this.session_id.clone().unwrap_or_default(),
                                    None,
                                    Some(status),
                                )
                            });
                        })),
                )
            });

        let expanded = window.local(
            self.scene
                .id(("goal-expanded", crate::hash_key(&objective))),
            cx,
            |_, _| true,
        );
        let open = *expanded.read(cx);
        let (title, detail) = if open {
            (
                tr_s!("composer.goal_header", status = status_label(goal.status)),
                fade_flex(usage_line(&goal)),
            )
        } else {
            (
                tr_s!("chat.rail_goal"),
                block()
                    .grow_min()
                    .truncate()
                    .child(crate::chat::model::one_line(&objective)),
            )
        };
        let summary = kids!(
            crate::material::accessible_clickable(
                hstack().grow_min().gap(4.0).items_center(),
                "goal-toggle",
                Role::Button,
                title.clone(),
                cx,
            )
            .dbg("goal-toggle")
            .aria_expanded(open)
            .pointer()
            .self_stretch()
            .on_activate(window.listener_for(&expanded, |expanded, _, _, cx| {
                *expanded = !*expanded;
                cx.changed();
            })),
            status_icon,
            block().fixed().child(fade_text(title)),
            detail
        );
        let radius = crate::material::radius_button(cx);
        let header = kids!(
            hstack()
                .fill_width()
                .round(radius)
                .pad_x(4.0)
                .min_height(crate::material::bar_height(
                    crate::material::Bar::Section,
                    touch
                ))
                .gap(4.0)
                .items_center()
                .text_secondary(touch, cx),
            crate::material::row_hover(radius, cx),
            summary,
            ..pause,
            Button::new("goal-edit")
                .motion(&self.button_motion())
                .dbg("goal-edit")
                .ghost_xs()
                .touch(touch)
                .icon(IconName::Pencil)
                .disabled(!enabled)
                .tooltip(tr!("composer.goal_edit"))
                .on_activate(cx.handler({
                    let objective = objective.clone();
                    move |this, _, window, cx| this.edit_goal(&objective, window, cx)
                })),
            Button::new("goal-clear")
                .motion(&self.button_motion())
                .dbg("goal-clear")
                .ghost_xs()
                .touch(touch)
                .icon(IconName::Close)
                .disabled(!enabled)
                .tooltip(tr!("composer.goal_clear"))
                .on_activate(cx.handler(|this, _, _, cx| {
                    this.workspace_store.update(cx, |store, _cx| {
                        store.clear_goal_for(this.session_id.clone().unwrap_or_default())
                    });
                }))
        );

        let details = kids!(
            block()
                .id("goal-details")
                .fill_width()
                .max_height(180.)
                .overflow_y_scroll_area(),
            block()
                .fill_width()
                .pad_top(2.0)
                .text_body(touch, cx)
                .ink(foreground)
                .child(objective.clone()),
            ..last_check
        );
        kids!(
            vstack().id("goal-strip").fill_width(),
            header,
            Collapsible::new(self.motion_id("goal-body"), open)
                .motion(&self.motion)
                .fill_width()
                .pad_x(4.0)
                .content(details)
        )
        .context_menu(move |menu, _, _| {
            menu.menu(tr_s!("chat.copy_text"), CopyText(objective.clone()))
        })
    }

    pub(in super::super) fn edit_goal(
        &mut self,
        objective: &str,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let text = format!("/goal {objective}");
        let selection = "/goal ".len()..text.len();
        self.input.update(cx, |state, cx| {
            state.replace_all(text, window, cx);
            state.set_selected_range(selection, cx);
            if !crate::window_seam::is_mobile(cx) {
                state.focus(window, cx);
            }
        });
        self.recompute_trigger(cx);
        cx.changed();
    }
}
