use crate::ui_prelude::*;
use gpui::Hsla;

crate::tr_scope!("rewind.");
fn divider(id: SharedString, label: String, tint: Hsla, cx: &App) -> AnyElement {
    divider_in(id, label, tint, None, None, cx)
}

fn divider_in(
    id: SharedString,
    label: String,
    tint: Hsla,
    icon: Option<IconName>,
    motion: Option<&crate::motion::owned::Owned>,
    cx: &App,
) -> AnyElement {
    let label_id = ss!("{id}-label");
    let motion = motion.cloned();
    let label = crate::motion::Sampled::new(move |window, cx| {
        let build = |label: &String, _: &mut gpui::Window, _: &mut App| {
            div().child(label.clone()).into_any_element()
        };
        crate::motion::Clock::from(motion.as_ref()).cross_fade(
            label_id,
            label,
            &crate::motion::Curve::STEP,
            window,
            cx,
            build,
        )
    });
    let selector = id.to_string();
    h_flex()
        .id(id)
        .dbg(selector)
        .w_full()
        .items_center()
        .justify_center()
        .child(
            h_flex()
                .min_w_0()
                .flex_shrink_1()
                .items_center()
                .gap_1p5()
                .text_xs_tok(cx)
                .text_color(tint)
                .when_some(icon.clone(), |row, icon| {
                    row.child(Icon::new(icon).flex_none())
                })
                .child(
                    div()
                        .min_w_0()
                        .when(icon.is_none(), Styled::text_center)
                        .child(label),
                ),
        )
        .into_any_element()
}

pub(crate) fn context_compacted_divider(
    id: &str,
    compaction: &agent::Compaction,
    motion: &crate::motion::owned::Owned,
    cx: &App,
) -> AnyElement {
    if compaction.trigger.as_deref() == Some("clear") {
        return kids!(
            v_flex().w_full().items_center().gap_0p5(),
            divider_in(
                ss!("context-cleared-{id}"),
                tr_s!("chat.context_cleared"),
                cx.theme().muted_foreground,
                Some(IconName::Eraser),
                Some(motion),
                cx,
            ),
            div()
                .max_w_full()
                .text_xs_tok(cx)
                .text_center()
                .muted_fg(cx)
                .child(tr!("chat.context_cleared_detail"))
        )
        .into_any_element();
    }
    let label = if compaction.in_progress {
        tr_s!("chat.context_compacting")
    } else {
        let auto = compaction.trigger.as_deref() == Some("auto");
        let label = match (auto, compaction.pre_tokens) {
            (true, Some(tokens)) => tr!(
                "chat.context_compacted_auto_from",
                tokens = crate::context_meter::format_tokens(Some(tokens))
            ),
            (true, None) => tr!("chat.context_compacted_auto"),
            (false, Some(tokens)) => tr!(
                "chat.context_compacted_from",
                tokens = crate::context_meter::format_tokens(Some(tokens))
            ),
            (false, None) => tr!("chat.context_compacted"),
        }
        .into_owned();
        match compaction.trigger.as_deref() {
            Some(trigger) if trigger != "auto" && trigger != "manual" => {
                format!("{label} · {trigger}")
            }
            _ => label,
        }
    };
    divider_in(
        ss!("context-compacted-{id}"),
        label,
        cx.theme().muted_foreground,
        Some(IconName::Minimize2),
        Some(motion),
        cx,
    )
}

pub(crate) fn session_moved_divider(
    id: &str,
    from: &std::path::Path,
    to: &std::path::Path,
    cx: &App,
) -> AnyElement {
    divider_in(
        ss!("moved-{id}"),
        tr_s!(
            "chat.session_moved",
            from = from.to_string_lossy(),
            to = to.to_string_lossy()
        ),
        cx.theme().muted_foreground,
        Some(IconName::ArrowRightLeft),
        None,
        cx,
    )
}

pub(crate) fn thread_moved_divider(id: &str, from: &str, cx: &App) -> AnyElement {
    divider_in(
        ss!("thread-moved-{id}"),
        tr_s!("machines.moved_in.from", machine = from),
        cx.theme().muted_foreground,
        Some(IconName::ArrowRightLeft),
        None,
        cx,
    )
}

pub(crate) fn worktree_divider(
    id: &str,
    request: &agent::WorktreeRequest,
    answer: &agent::WorktreeAnswer,
    cx: &App,
) -> AnyElement {
    use agent::{WorktreeAnswer, WorktreeRequest};
    let (label, refused) = match (request, answer) {
        (WorktreeRequest::Create { .. }, WorktreeAnswer::Ready { .. }) => {
            unreachable!("a worktree Tcode made ready stays out of the flow")
        }
        (WorktreeRequest::Create { name, .. }, WorktreeAnswer::Refused { error }) => (
            tr!("chat.worktree_create_refused", name = name, error = error),
            true,
        ),
        (WorktreeRequest::Remove { path }, WorktreeAnswer::Refused { error }) => (
            tr!(
                "chat.worktree_remove_refused",
                path = path.to_string_lossy(),
                error = error
            ),
            true,
        ),
        (WorktreeRequest::Remove { path }, _) => (
            tr!("chat.worktree_removed", path = path.to_string_lossy()),
            false,
        ),
        (WorktreeRequest::Create { name, .. }, WorktreeAnswer::Removed) => {
            (tr!("chat.worktree_removed", path = name), false)
        }
    };
    let label = label.into_owned();
    if refused {
        super::notices::alert_line(format!("worktree-{id}"), label, cx)
    } else {
        divider(ss!("worktree-{id}"), label, cx.theme().muted_foreground, cx)
    }
}

pub(crate) fn rewind_reason(failure: &agent::RewindFailure, harness: &str) -> String {
    use agent::RewindFailureReason as Reason;
    let reason = match failure.reason {
        Reason::TurnRunning => t!("reason.turn_running"),
        Reason::Busy => t!("reason.busy", harness = harness),
        Reason::TargetNotFound => t!("reason.target_not_found"),
        Reason::ConversationChanged => t!("reason.conversation_changed"),
        Reason::CannotCutHere => t!("reason.cannot_cut_here"),
        Reason::NothingToRestore => t!("reason.nothing_to_restore"),
        Reason::Conflicts => t!("reason.conflicts"),
        Reason::UsageLimited => t!("reason.usage_limited"),
        Reason::Expired => t!("reason.expired"),
        Reason::SaveFailed => t!("reason.save_failed", harness = harness),
        Reason::Unsupported => t!("reason.unsupported"),
        Reason::ProcessGone => t!("reason.process_gone", harness = harness),
        Reason::Other => t!("reason.other", harness = harness),
    };
    match failure.detail.as_deref() {
        Some(detail) => t!("reason_detail", reason = reason, detail = detail),
        None => reason,
    }
    .into_owned()
}

pub(crate) fn rewound_label(rewound: &tcode_core::session::Rewound, harness: &str) -> String {
    let mut label = if !rewound.mode.includes_conversation() {
        ts!("divider.files")
    } else if rewound.later_history == agent::LaterHistory::Branch {
        ts!("divider.branch")
    } else if rewound.removed.is_empty() {
        ts!("divider.conversation")
    } else if rewound.removed_turns == 1 {
        ts!("divider.turns_one")
    } else {
        ts!("divider.turns", count = rewound.removed_turns.max(1))
    };
    if let Some(incomplete) = &rewound.incomplete {
        let reason = rewind_reason(&incomplete.failure, harness);
        label = if rewound.mode.includes_conversation() {
            t!("incomplete.files", reason = reason)
        } else {
            t!("incomplete.conversation", reason = reason)
        }
        .into_owned();
    }
    label
}

#[cfg(test)]
mod tests {
    use agent::{RewindFailure, RewindFailureReason};

    #[test]
    fn a_rewind_failure_reads_with_the_words_its_harness_gave() {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        crate::set_locale(crate::LANGUAGE_ENGLISH);
        let refused = RewindFailure::new(
            RewindFailureReason::Other,
            "no checkpoint named c-1".to_owned(),
        );
        assert_eq!(
            super::rewind_reason(&refused, "Codex"),
            "Codex refused. (no checkpoint named c-1)"
        );
        let expired = RewindFailure::new(RewindFailureReason::Expired, None);
        assert_eq!(
            super::rewind_reason(&expired, "Codex"),
            "the request expired."
        );
    }
}
