use super::*;
use crate::app::sessions::SettleEffects;
use crate::app::snapshots::ActivityProjection;
use control_mcp::{
    BatchResult, DeleteThreadsParams, Expect, HandOverParams, Outcome, SetTitleParams,
    SettleSelfParams, ThreadChange, ThreadOp, UpdateThreadsParams,
};
use tcode_core::control::{
    FinishedWork, FollowUp, SelfSettleGrant, SelfSettleWhen, SettlementAutomation, action,
};
use tcode_core::project::SettledOverride;
use tcode_core::pull_request::PullRequestState;
use tcode_protocol::{Command, Principal};

const UNSETTLE_NOTE: &str = "override becomes active; nothing is restored";

impl AppState {
    pub(super) fn op_update_threads(
        &mut self,
        caller: &Caller,
        params: UpdateThreadsParams,
        cx: &mut HostCx,
    ) -> Answer {
        let positioned: BTreeSet<String> = params
            .changes
            .iter()
            .filter(|change| {
                change
                    .expect
                    .as_ref()
                    .is_some_and(|expect| expect.max_position.is_some())
                    && self
                        .batch_target(caller, &change.thread_id)
                        .is_ok_and(|meta| {
                            self.inbound_update_refusal(caller, &change.op, &meta)
                                .is_none()
                        })
            })
            .map(|change| change.thread_id.clone())
            .collect();
        if positioned.is_empty() {
            return Answer::Now(self.update_threads(caller, params, &HashMap::new(), cx));
        }
        let store = self.store.clone();
        let flush = self.store_write_barrier(cx);
        let host_cx = cx.clone();
        let caller = caller.clone();
        Answer::Later(cx.spawn_background(async move {
            let ends = match crate::host::await_barrier(flush, "channel closed").await {
                Ok(()) => Ok(host_cx
                    .unblock(move || {
                        positioned
                            .into_iter()
                            .map(|id| {
                                let end = store
                                    .snapshot_log(&id)
                                    .map(|log| log.end)
                                    .map_err(|error| error.to_string());
                                (id, end)
                            })
                            .collect::<HashMap<_, _>>()
                    })
                    .await),
                Err(error) => Err(format!("store write barrier failed: {error}")),
            };
            finish_on_host(host_cx, move |state, cx| {
                ends.and_then(|ends| state.update_threads(&caller, params, &ends, cx))
            })
            .await
        }))
    }

    fn update_threads(
        &mut self,
        caller: &Caller,
        params: UpdateThreadsParams,
        log_ends: &HashMap<String, Result<u64, String>>,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        let dry_run = params.dry_run.unwrap_or(false);
        let results: Vec<_> = params
            .changes
            .into_iter()
            .map(|change| self.update_thread(caller, change, dry_run, log_ends, cx))
            .collect();
        Ok(serde_json::json!({ "dry_run": dry_run, "results": results }))
    }

    fn update_thread(
        &mut self,
        caller: &Caller,
        change: ThreadChange,
        dry_run: bool,
        log_ends: &HashMap<String, Result<u64, String>>,
        cx: &mut HostCx,
    ) -> BatchResult {
        let target = change.thread_id;
        let skipped = |reason: String| BatchResult {
            target: target.clone(),
            outcome: Outcome::Skipped,
            reason: Some(reason),
            side_effects: None,
        };
        let meta = match self.batch_target(caller, &target) {
            Ok(meta) => meta,
            Err(reason) => return skipped(reason),
        };
        if let Some(reason) = self.inbound_update_refusal(caller, &change.op, &meta) {
            return skipped(reason);
        }
        if let Some(expect) = &change.expect
            && expect.max_position.is_some()
            && let Some(Err(error)) = log_ends.get(&target)
        {
            return skipped(format!("could not read the thread's log: {error}"));
        }
        if let Some(expect) = &change.expect
            && !self.expect_holds(&meta, expect, log_ends)
        {
            return skipped("changed_since_preview".into());
        }
        let command = match self.thread_command(&meta, &change.op) {
            Ok(command) => command,
            Err(reason) => return skipped(reason),
        };
        if matches!(change.op, ThreadOp::Archive)
            && descendant_session_ids(&self.sessions, &target).contains(&caller.thread_id)
        {
            return skipped("would archive the calling thread itself".into());
        }
        if let Err(error) = self.validate_command_target(&command) {
            return skipped(if error.code == "thread_busy" {
                "busy".into()
            } else {
                error.message
            });
        }
        let side_effects = if dry_run {
            match change.op {
                ThreadOp::Settle => describe_settle(self.settle_effects(&target)),
                ThreadOp::Unsettle => vec![UNSETTLE_NOTE.into()],
                _ => Vec::new(),
            }
        } else {
            let side_effects = self.apply_thread_op(&meta, &change.op, cx);
            let detail = match &change.op {
                ThreadOp::Rename { title } => Some(title.trim().to_owned()),
                ThreadOp::FollowUp { on: true, note } => note.clone(),
                _ => None,
            };
            self.audit(caller, &target, thread_op_name(&change.op), detail, cx);
            side_effects
        };
        BatchResult {
            target: target.clone(),
            outcome: if dry_run {
                Outcome::WouldApply
            } else {
                Outcome::Applied
            },
            reason: None,
            side_effects: (!side_effects.is_empty()).then_some(side_effects),
        }
    }

    fn expect_holds(
        &self,
        meta: &SessionMeta,
        expect: &Expect,
        log_ends: &HashMap<String, Result<u64, String>>,
    ) -> bool {
        expect.last_activity_at.is_none_or(|at| {
            self.thread_activity
                .get(&meta.id)
                .and_then(|activity| activity.last_activity_at())
                == Some(at)
        }) && expect.max_position.is_none_or(|position| {
            log_ends
                .get(&meta.id)
                .and_then(|end| end.as_ref().ok())
                .and_then(|end| end.checked_sub(1))
                == Some(position)
        }) && expect
            .state
            .as_deref()
            .is_none_or(|state| state.eq_ignore_ascii_case(thread_state(meta)))
    }

    fn thread_command(&self, meta: &SessionMeta, op: &ThreadOp) -> Result<Command, String> {
        let session_id = meta.id.clone();
        let archived = meta.archived_at.is_some();
        Ok(match op {
            ThreadOp::Settle if meta.is_settled() && !archived => {
                return Err("already settled".into());
            }
            ThreadOp::Settle => Command::SettleSession { session_id },
            ThreadOp::Unsettle if meta.settled_override == Some(SettledOverride::Active) => {
                return Err("already held active".into());
            }
            ThreadOp::Unsettle => Command::UnsettleSession { session_id },
            ThreadOp::Archive if archived => return Err("already archived".into()),
            ThreadOp::Archive => Command::ArchiveSession { session_id },
            ThreadOp::Unarchive if !archived => return Err("not archived".into()),
            ThreadOp::Unarchive => Command::UnarchiveSession { session_id },
            ThreadOp::Pin if meta.pinned_at.is_some() && !meta.is_settled() => {
                return Err("already pinned".into());
            }
            ThreadOp::Pin => Command::PinSession {
                session_id,
                order_key: None,
            },
            ThreadOp::Unpin if meta.pinned_at.is_none() && !archived => {
                return Err("not pinned".into());
            }
            ThreadOp::Unpin => Command::UnpinSession { session_id },
            ThreadOp::Rename { title } if title.trim().is_empty() => {
                return Err("a title cannot be empty".into());
            }
            ThreadOp::Rename { title } => Command::RenameSession {
                session_id,
                title: title.clone(),
            },
            ThreadOp::MarkRead => Command::MarkSessionRead {
                session_id,
                through: meta.updated_at,
            },
            ThreadOp::MarkUnread => Command::MarkSessionUnread { session_id },
            ThreadOp::FollowUp { on: false, .. } if meta.follow_up.is_none() => {
                return Err("not on Follow-up".into());
            }
            ThreadOp::FollowUp { on, note } => Command::SetFollowUp {
                session_id,
                on: *on,
                note: note.clone(),
            },
            ThreadOp::Park { on } if *on == meta.parked_at.is_some() => {
                return Err(if *on { "already parked" } else { "not parked" }.into());
            }
            ThreadOp::Park { on } => Command::SetParked {
                session_id,
                parked: *on,
            },
            ThreadOp::Keep { .. } if archived => {
                return Err("Unarchive this thread before changing its lifecycle.".into());
            }
            ThreadOp::Keep { on } if *on == meta.auto_settle_disabled_at.is_some() => {
                return Err(if *on { "already kept" } else { "not kept" }.into());
            }
            ThreadOp::Keep { on } => Command::SetAutoSettle {
                session_id,
                enabled: !on,
            },
        })
    }

    fn apply_thread_op(
        &mut self,
        meta: &SessionMeta,
        op: &ThreadOp,
        cx: &mut HostCx,
    ) -> Vec<String> {
        let id = meta.id.as_str();
        match op {
            ThreadOp::Settle => {
                return self
                    .settle_session(id, cx)
                    .map(describe_settle)
                    .unwrap_or_default();
            }
            ThreadOp::Unsettle => {
                self.unsettle_session(id, cx);
                return vec![UNSETTLE_NOTE.into()];
            }
            ThreadOp::Archive => self.archive_session(id, cx),
            ThreadOp::Unarchive => self.unarchive_session(id, cx),
            ThreadOp::Pin => self.pin_session(id, None, cx),
            ThreadOp::Unpin => self.unpin_session(id, cx),
            ThreadOp::Rename { title } => self.rename_session(id, title, cx),
            ThreadOp::MarkRead => self.mark_session_read(id, meta.updated_at, cx),
            ThreadOp::MarkUnread => self.mark_session_unread(id, cx),
            ThreadOp::FollowUp { on, note } => self.set_follow_up(id, *on, note.clone(), cx),
            ThreadOp::Park { on } => self.set_parked(id, *on, cx),
            ThreadOp::Keep { on } => self.set_auto_settle(id, !on, cx),
        }
        Vec::new()
    }

    pub(super) fn op_delete_threads(
        &mut self,
        caller: &Caller,
        params: DeleteThreadsParams,
        cx: &mut HostCx,
    ) -> Answer {
        let remove_worktree = params.remove_worktree.unwrap_or(false);
        let dry_run = params.dry_run.unwrap_or(false);
        let mut results = Vec::with_capacity(params.thread_ids.len());
        let mut removals = Vec::new();
        for target in params.thread_ids {
            let skipped = |reason: String| BatchResult {
                target: target.clone(),
                outcome: Outcome::Skipped,
                reason: Some(reason),
                side_effects: None,
            };
            let meta = match self.batch_target(caller, &target) {
                Ok(meta) => meta,
                Err(reason) => {
                    results.push(skipped(reason));
                    continue;
                }
            };
            let ids = descendant_session_ids(&self.sessions, &target);
            if target == caller.thread_id || ids.contains(&caller.thread_id) {
                results.push(skipped("would delete the calling thread itself".into()));
                continue;
            }
            if let Err(error) = self.validate_command_target(&Command::DeleteSession {
                session_id: target.clone(),
                remove_worktree,
            }) {
                results.push(skipped(error.message));
                continue;
            }
            let descendants = ids.iter().filter(|id| **id != target).count();
            let mut side_effects = vec![format!(
                "deletes \"{}\" and {descendants} thread(s) under it, permanently",
                meta.title
            )];
            if meta.worktree.is_some() {
                side_effects.push(if remove_worktree {
                    format!(
                        "removes its worktree {} unless another thread shares it",
                        meta.cwd.display()
                    )
                } else {
                    format!("keeps its worktree {}", meta.cwd.display())
                });
            }
            if dry_run {
                results.push(BatchResult {
                    target,
                    outcome: Outcome::WouldApply,
                    reason: None,
                    side_effects: Some(side_effects),
                });
                continue;
            }
            removals.push((
                results.len(),
                self.delete_session(&target, remove_worktree, cx),
            ));
            self.audit(
                caller,
                &caller.thread_id,
                action::DELETE_THREADS,
                Some(meta.title.clone()),
                cx,
            );
            results.push(BatchResult {
                target,
                outcome: Outcome::Applied,
                reason: None,
                side_effects: Some(side_effects),
            });
        }
        if removals.is_empty() {
            return Answer::Now(Ok(serde_json::json!({ "results": results })));
        }
        Answer::Later(cx.spawn_background(async move {
            for (index, removal) in removals {
                if let Err(error) = removal.await {
                    let result = &mut results[index];
                    result.outcome = Outcome::Failed;
                    result.reason = Some(error.message);
                }
            }
            Ok(serde_json::json!({ "results": results }))
        }))
    }

    pub(super) fn op_settle_self(
        &mut self,
        caller: &Caller,
        params: SettleSelfParams,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        let Some(consent_quote) = params.consent_quote else {
            return self.op_settle_finished(caller, &params.when, cx);
        };
        let consent_quote = consent_quote.trim();
        if consent_quote.is_empty() {
            return Err(
                "consent_required: quote the user's own words that let this thread \
                        settle itself; a question about settling is not consent"
                    .into(),
            );
        }
        let meta = self.find_meta(&caller.thread_id).ok_or("unknown thread")?;
        if let SelfSettleWhen::PrMerged { url } | SelfSettleWhen::PrClosed { url } = &params.when
            && pull_request_state(&meta, url).is_none()
        {
            return Err(format!(
                "no pull request {url} is linked to this thread; link it first"
            ));
        }
        let grant = SelfSettleGrant {
            when: params.when,
            consent_quote: consent_quote.to_owned(),
            granted_at: cx.clock().unix_secs(),
            turn_ended: false,
        };
        let when = describe_when(&grant.when);
        let detail = grant.consent_quote.clone();
        self.change_meta(&caller.thread_id, cx, |meta| meta.self_settle = Some(grant));
        self.audit(
            caller,
            &caller.thread_id,
            action::SETTLE_SELF,
            Some(detail),
            cx,
        );
        Ok(serde_json::json!({
            "status": "armed",
            "when": when,
            "note": "The host settles this thread only after its current turn has ended. A new \
                     message from the user withdraws the grant, a new turn withdraws one for \
                     end_of_turn, and the user can revoke it.",
        }))
    }

    fn op_settle_finished(
        &mut self,
        caller: &Caller,
        when: &SelfSettleWhen,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        let meta = self.find_meta(&caller.thread_id).ok_or("unknown thread")?;
        if *when != SelfSettleWhen::EndOfTurn {
            return Err(
                "consent_required: waiting for a pull request needs the user's own words in \
                 consent_quote; without them only end_of_turn is taken"
                    .into(),
            );
        }
        if meta.has_lead() {
            return Err("refused: this thread's lead settles it".into());
        }
        if self.settings.settlement_automation == SettlementAutomation::Off {
            return Err(
                "refused: the user turned automatic settlement off; this thread settles \
                        only when they ask for it"
                    .into(),
            );
        }
        if meta.stays_open() {
            return Err("refused: the user keeps this thread open".into());
        }
        let suggested = !self.settles_finished(&meta);
        self.change_meta(&caller.thread_id, cx, |meta| {
            meta.finished = Some(FinishedWork {
                turn_ended: false,
                suggested,
            });
        });
        self.audit(caller, &caller.thread_id, action::SETTLE_SELF, None, cx);
        let (status, note) = if suggested {
            (
                "suggested",
                "Once this turn has ended, Tcode suggests to the user that they settle this \
                 thread. It stays open until they do. A new turn withdraws the suggestion.",
            )
        } else {
            (
                "armed",
                "The host settles this thread once this turn has ended, nothing it started is \
                 running, and the user has read it and left the thread. A new message or turn \
                 withdraws it, and the user can keep the thread open.",
            )
        };
        Ok(serde_json::json!({ "status": status, "note": note }))
    }

    fn settles_finished(&self, meta: &SessionMeta) -> bool {
        let rule = self.settlement_rule(meta);
        self.settings.settlement_automation == SettlementAutomation::ExplicitSignals
            && !(rule.after_days_from_project && rule.after_days.is_none())
    }

    pub(super) fn op_hand_over(
        &mut self,
        caller: &Caller,
        params: HandOverParams,
    ) -> Result<serde_json::Value, String> {
        let note = params.note.trim().to_owned();
        if note.is_empty() {
            return Err("note is empty: say what the other model needs to go on".into());
        }
        if self.runs_native_subagents_itself(&caller.thread_id)
            || self.awaits_subagents(&caller.thread_id)
        {
            return Err(
                "refused: a subagent of this thread is running; hand over once it has ended".into(),
            );
        }
        let active = self.resident(&caller.thread_id).ok_or("unknown thread")?;
        if active.meta.dual.is_none() {
            return Err("refused: this thread no longer has a second model".into());
        }
        if !active.turn_in_flight || active.interrupt_requested {
            return Err("refused: this turn is over".into());
        }
        if let Some(active) = self.resident_mut(&caller.thread_id) {
            active.hand_over = Some(note);
        }
        Ok(serde_json::json!({
            "accepted": true,
            "next": "End your turn now. The other model starts when it ends.",
        }))
    }

    pub(super) fn op_set_title(
        &mut self,
        caller: &Caller,
        params: SetTitleParams,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        let meta = self
            .current_meta(&caller.thread_id)
            .ok_or("unknown thread")?;
        if !matches!(
            meta.title_origin,
            Some(TitleOrigin::Placeholder | TitleOrigin::Automatic)
        ) {
            return Err("refused: this thread's title was chosen for it; keep it".into());
        }
        if self.runs_native_subagents_itself(&caller.thread_id) {
            return Err(
                "refused: a subagent of this thread is running; only its main agent titles it"
                    .into(),
            );
        }
        let title = crate::app::events::truncate_title(&params.title);
        if title.is_empty() {
            return Err("a title cannot be empty".into());
        }
        if title != meta.title {
            self.validate_command_target(&Command::RenameSession {
                session_id: caller.thread_id.clone(),
                title: title.clone(),
            })
            .map_err(|error| error.message)?;
            self.mutate_meta(&caller.thread_id, false, false, cx, |meta| {
                meta.title = title.clone();
                meta.title_origin = Some(TitleOrigin::Automatic);
                true
            });
        }
        Ok(serde_json::json!({ "title": title }))
    }

    pub(in crate::app) fn self_settle_turn_started(&mut self, id: &str, cx: &mut HostCx) {
        self.update_unarchived_meta(id, cx, |meta| {
            let before = (meta.self_settle.is_some(), meta.finished.is_some());
            meta.withdraw_turn_settle();
            before != (meta.self_settle.is_some(), meta.finished.is_some())
        });
    }

    pub(in crate::app) fn self_settle_turn_ended(
        &mut self,
        id: &str,
        completed: bool,
        cx: &mut HostCx,
    ) {
        self.change_meta(id, cx, |meta| {
            if !completed {
                meta.withdraw_turn_settle();
            }
            if let Some(grant) = &mut meta.self_settle {
                grant.turn_ended = true;
            }
            if let Some(work) = &mut meta.finished {
                work.turn_ended = true;
            }
        });
        self.settle_self_if_due(id, cx);
    }

    pub(in crate::app) fn settle_self_if_due(&mut self, id: &str, cx: &mut HostCx) {
        let Some(meta) = self.find_meta(id) else {
            return;
        };
        if meta.archived_at.is_some() || meta.is_settled() {
            return;
        }
        let asked = meta.self_settle.as_ref().is_some_and(|grant| {
            let due = match &grant.when {
                SelfSettleWhen::EndOfTurn => grant.turn_ended,
                SelfSettleWhen::PrMerged { url } => {
                    pull_request_state(&meta, url) == Some(Some(PullRequestState::Merged))
                }
                SelfSettleWhen::PrClosed { url } => {
                    pull_request_state(&meta, url) == Some(Some(PullRequestState::Closed))
                }
            };
            due && !self.settle_thread_busy(id)
        });
        if !(asked || self.finished_work_due(&meta)) || self.has_running_native_subagents(id) {
            return;
        }
        let mut cx = agent_cx(cx);
        if self.settle_session(id, &mut cx).is_none() {
            return;
        }
        let caller = self.caller_of(&meta);
        self.audit(
            &caller,
            id,
            action::SETTLED_ITSELF,
            meta.self_settle
                .filter(|_| asked)
                .map(|grant| grant.consent_quote),
            &mut cx,
        );
    }

    fn finished_work_due(&self, meta: &SessionMeta) -> bool {
        meta.finished_work().is_some_and(|work| !work.suggested)
            && self.settles_finished(meta)
            && self
                .settings
                .last_visited
                .get(&meta.id)
                .is_some_and(|&visited| visited >= meta.updated_at)
            && !self.subscriptions.contains(&Topic::SessionEvents {
                session_id: meta.id.clone(),
            })
            && !self
                .settlement_blockers(meta, &ActivityProjection::new(self))
                .any()
    }

    pub fn set_follow_up(
        &mut self,
        session_id: &str,
        on: bool,
        note: Option<String>,
        cx: &mut HostCx,
    ) {
        let now = cx.clock().unix_secs();
        self.change_meta(session_id, cx, |meta| {
            meta.follow_up = on.then(|| FollowUp {
                since: meta.follow_up.as_ref().map_or(now, |kept| kept.since),
                note,
            });
        });
    }

    pub fn set_parked(&mut self, session_id: &str, parked: bool, cx: &mut HostCx) {
        let now = cx.clock().unix_secs();
        self.change_meta(session_id, cx, |meta| {
            if parked != meta.parked_at.is_some() {
                meta.parked_at = parked.then_some(now);
            }
        });
    }

    pub fn dismiss_settle_suggestion(&mut self, session_id: &str, cx: &mut HostCx) {
        self.change_meta(session_id, cx, |meta| meta.finished = None);
    }

    pub fn revoke_self_settle(&mut self, session_id: &str, cx: &mut HostCx) {
        self.change_meta(session_id, cx, |meta| {
            meta.self_settle = None;
            meta.finished = None;
        });
    }

    pub(in crate::app) fn change_meta(
        &mut self,
        session_id: &str,
        cx: &mut HostCx,
        change: impl FnOnce(&mut SessionMeta),
    ) {
        self.mutate_meta(session_id, false, true, cx, |meta| {
            let before = meta.clone();
            change(meta);
            *meta != before
        });
    }
}

fn agent_cx(cx: &HostCx) -> HostCx {
    let mut cx = cx.clone();
    cx.principal = Principal::Full;
    cx.origin = Some(MessageOrigin::Agent);
    cx.author = None;
    cx
}

fn thread_state(meta: &SessionMeta) -> &'static str {
    if meta.archived_at.is_some() {
        "archived"
    } else if meta.is_settled() {
        "settled"
    } else {
        "active"
    }
}

fn thread_op_name(op: &ThreadOp) -> &'static str {
    match op {
        ThreadOp::Settle => action::SETTLE,
        ThreadOp::Unsettle => action::UNSETTLE,
        ThreadOp::Archive => action::ARCHIVE,
        ThreadOp::Unarchive => action::UNARCHIVE,
        ThreadOp::Pin => action::PIN,
        ThreadOp::Unpin => action::UNPIN,
        ThreadOp::Rename { .. } => action::RENAME,
        ThreadOp::MarkRead => action::MARK_READ,
        ThreadOp::MarkUnread => action::MARK_UNREAD,
        ThreadOp::FollowUp { on: true, .. } => action::FOLLOW_UP,
        ThreadOp::FollowUp { on: false, .. } => action::FOLLOW_UP_OFF,
        ThreadOp::Park { on: true } => action::PARK,
        ThreadOp::Park { on: false } => action::PARK_OFF,
        ThreadOp::Keep { on: true } => action::KEEP,
        ThreadOp::Keep { on: false } => action::KEEP_OFF,
    }
}

fn describe_when(when: &SelfSettleWhen) -> String {
    match when {
        SelfSettleWhen::EndOfTurn => "end of turn".into(),
        SelfSettleWhen::PrMerged { url } => format!("when {url} merges"),
        SelfSettleWhen::PrClosed { url } => format!("when {url} closes"),
    }
}

fn describe_settle(effects: SettleEffects) -> Vec<String> {
    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut described = Vec::new();
    if effects.provider_detached {
        described.push("provider detached".into());
    }
    if effects.pull_request_watches_ended > 0 {
        described.push(format!(
            "{} ended",
            count(effects.pull_request_watches_ended, "PR watch", "PR watches")
        ));
    }
    if effects.terminals_checked > 0 {
        described.push(format!(
            "{} checked; those at an idle shell closed",
            count(effects.terminals_checked, "terminal", "terminals")
        ));
    }
    if effects.unpinned {
        described.push("unpinned".into());
    }
    if effects.input_closed {
        described.push("pending non-blocking input closed unanswered".into());
    }
    described
}

fn pull_request_state(meta: &SessionMeta, url: &str) -> Option<Option<PullRequestState>> {
    let same = |other: &str| other.trim_end_matches('/') == url.trim_end_matches('/');
    meta.pull_requests
        .iter()
        .filter(|link| link.visible())
        .find(|link| same(&link.url))
        .map(|link| link.snapshot.as_ref().map(|snapshot| snapshot.state))
}

#[cfg(test)]
#[path = "organize_tests.rs"]
mod tests;
