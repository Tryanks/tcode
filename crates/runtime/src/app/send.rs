use super::active_session::{Envelope, QueuedMessageKind, unix_secs};
use super::*;
use tcode_core::control::action;
use tcode_protocol::TurnDue;

impl AppState {
    pub fn send_turn(
        &mut self,
        target_id: &str,
        text: String,
        attachment_paths: Vec<PathBuf>,
        cx: &mut HostCx,
    ) {
        let Some((text, attachments)) =
            self.assemble_user_message(target_id, text, attachment_paths, cx)
        else {
            return;
        };
        self.send_turn_assembled(target_id, text, attachments, cx);
        self.clear_consumed_draft_context(target_id, cx);
    }

    pub fn schedule_turn(
        &mut self,
        target_id: &str,
        text: String,
        attachment_paths: Vec<PathBuf>,
        due: TurnDue,
        cx: &mut HostCx,
    ) {
        let not_before = match due {
            TurnDue::AfterSecs(secs) => cx.clock().wall() + Duration::from_secs(secs),
            TurnDue::AtUnixSecs(secs) => UNIX_EPOCH + Duration::from_secs(secs),
        };
        let Some((text, attachments)) =
            self.assemble_user_message(target_id, text, attachment_paths, cx)
        else {
            return;
        };

        let commit_draft = self.resident(target_id).is_some_and(|active| {
            active.draft && !matches!(active.draft_workspace, WorkspaceMode::NewWorktree { .. })
        });
        if commit_draft {
            self.commit_draft(target_id, cx);
        }

        let default_window = self.default_context_window(target_id);
        let Some(active) = self.resident_mut(target_id) else {
            return;
        };
        active.push_scheduled(text, attachments, not_before);
        active.stamp_queued(default_window, cx);
        let should_start = matches!(active.runtime, Runtime::Idle)
            && !(active.draft
                && matches!(active.draft_workspace, WorkspaceMode::NewWorktree { .. }));
        self.reactivate_session(target_id, cx);
        if should_start {
            self.ensure_started(target_id, cx);
        }
        self.clear_consumed_draft_context(target_id, cx);
        self.reschedule_scheduled_wake(cx);
    }

    pub(super) fn reschedule_scheduled_wake(&mut self, cx: &mut HostCx) {
        self.scheduler_generation = self.scheduler_generation.wrapping_add(1);
        let generation = self.scheduler_generation;
        let earliest = self
            .residents
            .live
            .values()
            .chain(self.residents.parked.values())
            .flat_map(|session| {
                session
                    .queue
                    .iter()
                    .filter_map(|message| message.not_before)
            })
            .min();
        let Some(fire_at) = earliest else {
            return;
        };
        let delay = fire_at
            .duration_since(cx.clock().wall())
            .unwrap_or(Duration::ZERO);
        let fire = cx.clock().timer(delay);
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            fire.await;
            host_cx.enqueue(move |state, cx| {
                if state.scheduler_generation != generation {
                    return;
                }
                state.fire_due_scheduled(cx);
            });
        });
    }

    pub(super) fn fire_due_scheduled(&mut self, cx: &mut HostCx) {
        let now = cx.clock().wall();
        let due: Vec<_> = self
            .residents
            .live
            .iter()
            .flat_map(|(session_id, session)| {
                session
                    .queue
                    .iter()
                    .filter(|m| m.not_before.is_some_and(|t| t <= now))
                    .map(|m| (session_id.clone(), m.id))
            })
            .collect();
        for (session_id, id) in due {
            if let Some(held) = self
                .resident_mut(&session_id)
                .filter(|session| session.queue_held)
            {
                for message in held.queue.iter_mut().filter(|message| message.id == id) {
                    message.envelope.due = message.not_before.take().and_then(unix_secs);
                }
                continue;
            }
            let default_window = self.default_context_window(&session_id);
            let Some(message) = self.resident_mut(&session_id).and_then(|session| {
                let message = session.take_queued(id)?;
                Some(session.came_due(message, default_window))
            }) else {
                continue;
            };
            self.send_queued_message(&session_id, message, cx);
        }

        let parked_ids: Vec<String> = self.residents.parked.keys().cloned().collect();
        for session_id in parked_ids {
            let mut had_due = false;
            if let Some(parked) = self.residents.parked.get_mut(&session_id) {
                for message in &mut parked.queue {
                    if message.not_before.is_some_and(|time| time <= now) {
                        message.envelope.due = message.not_before.take().and_then(unix_secs);
                        had_due = true;
                    }
                }
            }
            if !had_due
                || self
                    .resident(&session_id)
                    .is_some_and(|parked| parked.queue_held)
            {
                continue;
            }

            self.take_seat(&session_id, cx);
            let native_subagents_running = self.has_running_native_subagents(&session_id);
            let (restart, is_live, has_queue) = self
                .residents
                .parked
                .get(&session_id)
                .map(|parked| {
                    (
                        parked.restart_required()
                            && parked.background_task_count == 0
                            && !native_subagents_running,
                        matches!(parked.runtime, Runtime::Live(_)),
                        !parked.queue.is_empty(),
                    )
                })
                .unwrap_or((false, false, false));
            if restart {
                if let Some(parked) = self.residents.parked.get_mut(&session_id) {
                    parked.restart_to_idle();
                }
                self.ensure_session_started(&session_id, cx);
            } else if is_live {
                if self.dispatch_next_queued(&session_id, cx).is_err() {
                    log::warn!(
                        "parked session {session_id}: scheduled dispatch failed (process gone)"
                    );
                }
            } else if has_queue {
                self.ensure_session_started(&session_id, cx);
            }
        }
        self.reschedule_scheduled_wake(cx);
    }

    pub(super) fn send_turn_assembled(
        &mut self,
        target_id: &str,
        text: String,
        attachments: Vec<Attachment>,
        cx: &mut HostCx,
    ) {
        if let Some(base) = self.worktree_draft_base(target_id) {
            self.begin_worktree_prep(target_id, text, attachments, base, cx);
            return;
        }
        self.enqueue_and_send(target_id, cx, |active, default_window, cx| {
            active.push_queued(text, attachments);
            active.stamp_queued(default_window, cx);
        });
    }

    pub(super) fn send_queued_message(
        &mut self,
        target_id: &str,
        message: QueuedMessage,
        cx: &mut HostCx,
    ) {
        if let Some(base) = self.worktree_draft_base(target_id) {
            let author = std::mem::replace(&mut cx.author, message.author);
            let space = std::mem::replace(&mut cx.space, message.space);
            let reach = std::mem::replace(&mut cx.reach, message.reach);
            let origin = cx.origin.replace(message.origin);
            let key = std::mem::replace(&mut cx.delivery_key, message.delivery_key);
            self.begin_worktree_prep(target_id, message.text, message.attachments, base, cx);
            cx.author = author;
            cx.space = space;
            cx.reach = reach;
            cx.origin = origin;
            cx.delivery_key = key;
            return;
        }
        self.enqueue_and_send(target_id, cx, |active, _, _| active.enqueue(message));
    }

    fn worktree_draft_base(&self, target_id: &str) -> Option<String> {
        let active = self.resident(target_id)?;
        match &active.draft_workspace {
            WorkspaceMode::NewWorktree { base } if active.draft && !active.preparing_worktree => {
                Some(base.clone())
            }
            _ => None,
        }
    }

    fn enqueue_and_send(
        &mut self,
        target_id: &str,
        cx: &mut HostCx,
        enqueue: impl FnOnce(&mut ActiveSession, Option<u64>, &HostCx),
    ) {
        let relay_pending = self.relay_confirmation(target_id).is_some();
        self.commit_draft(target_id, cx);
        self.reactivate_session(target_id, cx);
        self.resume_pull_request_watches(target_id, cx);

        let default_window = self.default_context_window(target_id);
        let rewinding = self
            .resident(target_id)
            .is_some_and(|active| self.rewind_requests.contains_key(&active.meta.id));
        let native_subagents_running = self.has_running_native_subagents(target_id);
        let Some(active) = self.resident_mut(target_id) else {
            return;
        };

        enqueue(active, default_window, cx);
        if relay_pending {
            return;
        }
        if std::mem::take(&mut active.queue_held)
            && let Some(message) = active.queue.pop()
        {
            active.call_off_hand_over();
            active.queue.insert(0, message);
        }
        self.take_seat(target_id, cx);
        let Some(active) = self.resident_mut(target_id) else {
            return;
        };

        let model_changed = active.model_changed_while_live();
        let restart_deferred =
            active.settings_restart_deferred() || native_subagents_running || rewinding;
        if active.restart_required() {
            if restart_deferred {
                log::info!(
                    "deferring provider settings restart (background tasks: {}, delivery pending: {})",
                    active.background_task_count,
                    active.delivery_in_flight.is_some()
                );
            } else {
                if model_changed {
                    log::info!(
                        "model changed to {:?} while live; restarting provider before next turn",
                        active.meta.model
                    );
                } else {
                    log::info!(
                        "launch-time setting changed while live; restarting provider before next turn"
                    );
                }
                active.restart_to_idle();
            }
        }
        let should_start = matches!(active.runtime, Runtime::Idle);
        let dispatch_failed = self.dispatch_next_queued(target_id, cx).is_err();
        if should_start {
            self.ensure_started(target_id, cx);
        }
        if dispatch_failed {
            self.report_error(RuntimeError::ProcessGone, cx);
        }
    }

    pub(super) fn queue_automatic_turn(
        &mut self,
        id: &str,
        push: impl FnOnce(&mut ActiveSession),
        cx: &mut HostCx,
    ) {
        let waits_for_restore = self
            .find_meta(id)
            .filter(|meta| meta.cut_off.is_some())
            .filter(|_| {
                self.resident(id).is_none_or(|session| {
                    matches!(session.runtime, Runtime::Idle)
                        && !session.continuing
                        && (session.queue.is_empty() || session.queue_held)
                })
            });
        let Some(meta) = waits_for_restore else {
            self.queue_turn(id, push, cx);
            return;
        };
        if self.resident(id).is_none() {
            self.load_background_session(meta, cx);
        }
        if let Some(session) = self.resident_mut(id) {
            push(session);
            session.queue_held = !session.queue.is_empty();
        }
    }

    pub(super) fn queue_turn(
        &mut self,
        id: &str,
        push: impl FnOnce(&mut ActiveSession),
        cx: &mut HostCx,
    ) {
        if self.residents.live.contains_key(id) {
            let session = self.resident_mut(id).unwrap();
            push(session);
            self.take_seat(id, cx);
            let session = self.resident_mut(id).unwrap();

            if session.restart_required() && !session.settings_restart_deferred() {
                session.restart_to_idle();
            }
            let should_start = matches!(session.runtime, Runtime::Idle);
            if self.dispatch_next_queued(id, cx).is_err() {
                self.report_error(RuntimeError::ProcessGone, cx);
            }
            if should_start {
                self.ensure_started(id, cx);
            }
            return;
        }

        if !self.residents.parked.contains_key(id)
            && let Some(meta) = self.sessions.iter().find(|meta| meta.id == id).cloned()
        {
            self.load_background_session(meta, cx);
        }
        if let Some(session) = self.resident_mut(id) {
            push(session);
        }
        self.take_seat(id, cx);
        if let Some(session) = self.resident_mut(id) {
            let idle_runtime = matches!(session.runtime, Runtime::Idle);
            let can_dispatch =
                !session.turn_in_flight && matches!(session.runtime, Runtime::Live(_));
            if can_dispatch {
                self.on_background_turn_completed(id, cx);
            }
            if idle_runtime {
                self.ensure_session_started(id, cx);
            }
        }
    }

    pub(super) fn provider_label(&self, provider: ProviderKind, profile: Option<&str>) -> String {
        match profile {
            Some(id) => self.settings.profile_display_name(id),
            None => provider.display_name().to_string(),
        }
    }

    pub(super) fn thread_harness_name(&self, session_id: &str) -> String {
        let Some(meta) = self.find_meta(session_id) else {
            return "Harness".to_string();
        };
        meta.acp_agent_id
            .as_deref()
            .and_then(|id| self.settings.acp_agent(id))
            .map(|agent| agent.name.clone())
            .unwrap_or_else(|| {
                self.settings
                    .profile_display_name(meta.effective_profile_id())
            })
    }

    pub(super) fn close_abandoned_turn(&mut self, session_id: &str, cx: &mut HostCx) {
        let Some(turn_id) = self.conversation(session_id).and_then(|conversation| {
            conversation
                .turns
                .last()
                .filter(|turn| turn.status.is_none() && turn.end_ts.is_none())
                .map(|turn| turn.provider_turn_id.clone().unwrap_or_default())
        }) else {
            return;
        };
        self.on_event(
            session_id,
            AgentEvent::TurnCompleted {
                turn_id,
                status: TurnStatus::Interrupted,
                usage: None,
            },
            cx,
        );
    }

    pub(super) fn relay_confirmation(&self, target_id: &str) -> Option<(String, String)> {
        let active = self.resident(target_id)?;
        let pending = active.meta.pending_relay.as_ref()?;
        Some((
            self.provider_label(pending.from_provider, pending.from_profile.as_deref()),
            self.provider_label(active.meta.provider, active.meta.profile_id.as_deref()),
        ))
    }

    pub fn confirm_relay_and_send(
        &mut self,
        target_id: &str,
        text: String,
        attachment_paths: Vec<PathBuf>,
        cx: &mut HostCx,
    ) {
        let Some((text, attachments)) =
            self.assemble_user_message(target_id, text, attachment_paths, cx)
        else {
            return;
        };
        self.confirm_relay_and_send_assembled(target_id, text, attachments, cx);
        self.clear_consumed_draft_context(target_id, cx);
    }

    pub(super) fn confirm_relay_and_send_assembled(
        &mut self,
        target_id: &str,
        text: String,
        attachments: Vec<Attachment>,
        cx: &mut HostCx,
    ) {
        let Some(active) = self.resident_mut(target_id) else {
            return;
        };
        let Some(pending) = active.meta.pending_relay.take() else {
            self.send_turn_assembled(target_id, text, attachments, cx);
            return;
        };
        active.shutdown_to_idle();
        let home = match &active.meta.session_transfer_from {
            Some(home) => (!Settings::is_builtin_profile_id(home)).then(|| home.clone()),
            None => pending.from_profile.clone(),
        };
        let left = active
            .meta
            .resume_cursor
            .take()
            .filter(|_| active.meta.pending_fork.is_none())
            .map(|resume| agent::LeftSession {
                id: uuid::Uuid::new_v4().to_string(),
                profile: home,
                acp_agent: pending.from_acp_agent.clone(),
                options: pending.from_options.clone(),
                resume,
            });
        active.meta.pending_fork = None;
        let Some(transcript) = self.record_relay(target_id, pending, left, &text, cx) else {
            return;
        };
        self.reactivate_session(target_id, cx);
        self.resume_pull_request_watches(target_id, cx);

        let default_window = self.default_context_window(target_id);
        let Some(active) = self.resident_mut(target_id) else {
            return;
        };
        active.queue_held = false;
        active.push_queued(text, attachments);
        active.stamp_queued(default_window, cx);
        if let Some(mut message) = active.queue.pop() {
            message.relay_transcript = Some(transcript);
            active.queue.insert(0, message);
        }
        let dispatch_failed = self.dispatch_next_queued(target_id, cx).is_err();
        self.ensure_started(target_id, cx);
        if dispatch_failed {
            self.report_error(RuntimeError::ProcessGone, cx);
        }
    }

    fn record_relay(
        &mut self,
        target_id: &str,
        from: PendingRelay,
        left: Option<agent::LeftSession>,
        text: &str,
        cx: &mut HostCx,
    ) -> Option<String> {
        let active = self.resident(target_id)?;
        let conversation = self.conversation(target_id)?;
        let mut transcript = if active.meta.dual.is_some() {
            let room = self.transcript_room(active, None, text.len());
            tcode_core::dual::transcript(conversation, 0, room)
        } else {
            render_relay_transcript(
                conversation,
                active
                    .meta
                    .moved_from
                    .as_deref()
                    .unwrap_or(&active.meta.cwd),
                from.from_provider,
                from.from_model.as_deref(),
                RELAY_TRANSCRIPT_MAX_CHARS,
            )
        };
        let active = self.resident_mut(target_id)?;
        let moved_from = active.meta.moved_from.take();
        active.meta.session_transfer_from = None;
        active.meta.handoff_due = false;
        if let Some(from_dir) = &moved_from {
            transcript.push_str(&super::dual::moved_notice(from_dir, &active.meta.cwd));
        }
        let event = AgentEvent::ProviderRelay {
            from_provider: from.from_provider,
            from_model: from.from_model,
            to_provider: active.meta.provider,
            to_model: active.meta.model.clone(),
            prompt: Some(assemble_relay_prompt(&transcript, text)),
            moved_from,
            left,
            dual: None,
        };
        active.meta.updated_at = cx.clock().unix_secs();
        let meta = active.meta.clone();
        self.persist_meta(&meta, cx);
        self.close_abandoned_turn(&meta.id, cx);
        self.record_event(&meta.id, &event, cx);
        Some(transcript)
    }

    pub(super) fn conversation(&self, id: &str) -> Option<&Timeline> {
        self.event_records
            .get(id)
            .map(SessionLog::fold)
            .or_else(|| self.resident(id).map(|active| &active.timeline))
    }

    fn hand_off_conversation(&mut self, target_id: &str, cx: &mut HostCx) -> bool {
        if self
            .resident(target_id)
            .is_some_and(|active| active.meta.dual.is_some())
        {
            return self.hand_off_missed_work(target_id, cx);
        }
        if self
            .resident(target_id)
            .and_then(|active| active.handoff_message(cx.clock().wall()))
            .is_none()
        {
            return true;
        }
        if !self.event_records.contains_key(target_id) {
            self.hydrate_log(target_id, None, cx);
            return false;
        }
        self.close_abandoned_turn(target_id, cx);
        let Some(active) = self.resident(target_id) else {
            return true;
        };
        let Some((message_id, text)) = active.handoff_message(cx.clock().wall()) else {
            return true;
        };
        if !self
            .conversation(target_id)
            .is_some_and(has_meaningful_history)
        {
            self.mutate_resident_meta(target_id, false, cx, |meta| {
                meta.moved_from = None;
                meta.session_transfer_from = None;
                meta.handoff_due = false;
            });
            return true;
        }
        let from_profile = match &active.meta.session_transfer_from {
            Some(home) if active.meta.moved_from.is_none() => {
                (!Settings::is_builtin_profile_id(home)).then(|| home.clone())
            }
            _ => active.meta.profile_id.clone(),
        };
        let from = PendingRelay {
            from_provider: active.meta.provider,
            from_model: active.meta.model.clone(),
            from_profile,
            from_acp_agent: active.meta.acp_agent_id.clone(),
            from_options: active.meta.option_selections.clone(),
        };
        let transcript = self.record_relay(target_id, from, None, &text, cx);
        if let Some(message) = self
            .resident_mut(target_id)
            .and_then(|active| active.queue.iter_mut().find(|m| m.id == message_id))
        {
            message.relay_transcript = transcript;
        }
        true
    }

    pub(super) fn resume_provider_queues(&mut self, cx: &mut HostCx) {
        let queued: Vec<String> = self
            .residents
            .live
            .iter()
            .chain(self.residents.parked.iter())
            .filter(|(_, session)| !session.queue.is_empty() || session.requested_command.is_some())
            .map(|(id, _)| id.clone())
            .collect();
        for id in queued {
            self.resume_provider_queue(&id, cx);
        }
    }

    pub(super) fn resume_provider_queue(&mut self, id: &str, cx: &mut HostCx) {
        if self.rewind_requests.contains_key(id) {
            return;
        }
        self.take_seat(id, cx);
        let Some(active) = self.resident(id) else {
            return;
        };
        if (active.queue.is_empty() || active.queue_held) && active.requested_command.is_none() {
            return;
        }
        if provider_execution::resolve_selection(
            &self.settings,
            active.meta.provider,
            active.meta.profile_id.as_deref(),
            active.meta.acp_agent_id.as_deref(),
        )
        .is_err()
        {
            return;
        }
        if active.restart_required() && !active.settings_restart_deferred() {
            self.resident_mut(id).unwrap().restart_to_idle();
        }
        self.ensure_session_started(id, cx);
        if let Some(active) = self.resident_mut(id)
            && let Runtime::Live(commands) = &active.runtime
            && commands.input_allowed().is_ok()
            && let Some(command) = active.requested_command.take()
        {
            if let Err(error) = commands.try_send(command) {
                self.report_error(RuntimeError::External(error.message), cx);
            }
            return;
        }
        if self.dispatch_next_queued(id, cx).is_err() {
            self.report_error(RuntimeError::ProcessGone, cx);
        }
    }

    pub(super) fn dispatch_next_queued(
        &mut self,
        target_id: &str,
        cx: &mut HostCx,
    ) -> Result<bool, ()> {
        if self.suspending() {
            return Ok(false);
        }
        if let Some(active) = self.resident_mut(target_id).filter(|active| {
            active.interrupt_requested
                && !active.turn_in_flight
                && active.delivery_in_flight.is_none()
                && active.settings_apply_in_flight.is_none()
                && matches!(active.runtime, Runtime::Live(_))
        }) {
            active.interrupt_requested = false;
            active.interrupt_requested_at = None;
        }
        self.take_seat(target_id, cx);
        self.refresh_policy_holds(target_id);
        let Some(active) = self.resident(target_id) else {
            return Ok(false);
        };
        if let Runtime::Live(commands) = &active.runtime
            && commands.input_allowed().is_err()
        {
            return Ok(false);
        }
        if active.turn_in_flight
            || !matches!(active.runtime, Runtime::Live(_))
            || self.rewind_requests.contains_key(&active.meta.id)
        {
            return Ok(false);
        }
        if !self.hand_off_conversation(target_id, cx) {
            return Ok(false);
        }
        let sent = self
            .resident_mut(target_id)
            .ok_or(())?
            .dispatch_next_pending(cx.clock().wall())?;
        if sent {
            let space = self.turn_space_of(target_id);
            self.enter_turn_space(target_id, space);
        }
        Ok(sent)
    }

    pub(super) fn on_turn_accepted(&mut self, session_id: &str, delivery_id: u64, cx: &mut HostCx) {
        let accepted = self
            .resident_mut(session_id)
            .and_then(|resident| resident.accept_turn_delivery(delivery_id));
        let Some(message) = accepted else {
            log::debug!(
                "ignoring stale or duplicate turn acceptance {delivery_id} for {session_id}"
            );
            return;
        };
        let how = if message.envelope.due.is_some() {
            DeliveryHow::Scheduled
        } else if message.behind_turn {
            DeliveryHow::AfterTurn
        } else {
            DeliveryHow::Started
        };
        let author = std::mem::replace(&mut cx.author, message.author.clone());
        let origin = cx.origin.replace(message.origin);
        let sender = std::mem::replace(&mut cx.sender, message.envelope.sender.clone());
        let delivery = cx.delivery.replace(message.envelope.delivery(how));
        if let Some(missed) = &message.missed_work {
            self.record_missed_work(session_id, missed, &message.text, cx);
        }
        self.record_user_message(
            session_id,
            &message.text,
            &message.attachments,
            message.delivery_key.as_deref(),
            &message.reports,
            cx,
        );
        cx.author = author;
        cx.origin = origin;
        cx.sender = sender;
        cx.delivery = delivery;
        self.write_receipt(
            session_id,
            &message.envelope,
            action::MESSAGE_DELIVERED,
            Some(how),
            cx,
        );
        self.mutate_resident_meta(session_id, true, cx, |_| {});
        if let QueuedMessageKind::PullRequestWake { key, id } = &message.kind {
            self.acknowledge_pull_request_wake(session_id, key, id, &message.text, cx);
        }
        if message.kept_settings {
            self.record_event(session_id, &AgentEvent::SettingsKept, cx);
        } else if let Some(window) = message.context_window_changed {
            self.record_event(session_id, &AgentEvent::ContextWindowChanged { window }, cx);
        }
        self.maybe_generate_title(session_id, &message.text, &message.attachments, cx);
        if self
            .resident(session_id)
            .is_some_and(|resident| resident.timeline.turn_running)
        {
            self.promote_queued_steers(session_id, cx);
        }
    }

    pub(super) fn on_background_turn_completed(&mut self, session_id: &str, cx: &mut HostCx) {
        let native_subagents_running = self.has_running_native_subagents(session_id);
        let Some(parked) = self.residents.parked.get_mut(session_id) else {
            return;
        };
        parked.turn_in_flight = false;
        if self.suspension.is_some() {
            return;
        }
        self.take_seat(session_id, cx);
        let Some(parked) = self.residents.parked.get_mut(session_id) else {
            return;
        };
        let waiting = !parked.queue.is_empty() && !parked.queue_held;
        if waiting
            && parked.restart_required()
            && parked.background_task_count == 0
            && !native_subagents_running
        {
            parked.restart_to_idle();
            self.ensure_session_started(session_id, cx);
            return;
        }
        if !waiting {
            let moved = parked.cwd_changed_while_live()
                && parked.background_task_count == 0
                && !native_subagents_running;
            if moved {
                parked.restart_to_idle();
            }
            let background_work = parked.background_work();
            if moved {
                self.keep_wakes(session_id, cx);
            }
            if background_work > 0 || native_subagents_running {
                log::info!(
                    "retaining parked session {session_id} for {background_work} background task(s) / running native subagents"
                );
                return;
            }
            self.mark_resident_idle(session_id, cx);
            return;
        }
        match self.dispatch_next_queued(session_id, cx) {
            Ok(true) => {}
            Ok(false) => {}
            Err(()) => {
                log::warn!("parked session {session_id}: dispatch failed (process gone)");
            }
        }
    }

    pub(super) fn record_user_message(
        &mut self,
        session_id: &str,
        text: &str,
        attachments: &[Attachment],
        delivery_key: Option<&str>,
        reports: &[ReportHandover],
        cx: &mut HostCx,
    ) {
        let user_event = AgentEvent::ItemCompleted(ThreadItem {
            id: format!(
                "local-user-{}",
                delivery_key
                    .map(str::to_owned)
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
            ),
            parent_item_id: None,
            content: ItemContent::UserMessage {
                text: text.to_owned(),
                attachments: attachment_paths(attachments),
            },
        });
        self.record_handover(session_id, &user_event, reports, cx);
    }

    pub(super) fn record_steer_request(
        &mut self,
        session_id: &str,
        text: &str,
        attachments: &[Attachment],
        cx: &mut HostCx,
    ) -> String {
        self.reactivate_session(session_id, cx);
        let request_id = format!(
            "local-steer-{}",
            cx.delivery_key
                .clone()
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
        );
        self.record_event(
            session_id,
            &AgentEvent::SteerRequested {
                request_id: request_id.clone(),
                text: text.to_owned(),
                attachments: attachment_paths(attachments),
            },
            cx,
        );
        request_id
    }

    pub(super) fn write_receipt(
        &mut self,
        target_id: &str,
        envelope: &Envelope,
        key: &str,
        how: Option<DeliveryHow>,
        cx: &mut HostCx,
    ) {
        let Some((sender, message_id)) = envelope.local_sender() else {
            return;
        };
        if sender == target_id || self.find_meta(sender).is_none() {
            return;
        }
        let receipt = agent::ControlAction {
            actor_thread_id: target_id.to_owned(),
            actor_title: self
                .find_meta(target_id)
                .map(|meta| meta.title)
                .unwrap_or_default(),
            actor_machine: None,
            action: key.to_owned(),
            detail: None,
            message_id: Some(message_id.to_owned()),
            due: None,
            delivery: how,
            terminal: None,
            text: None,
            command: None,
            cut: None,
        };
        let sender = sender.to_owned();
        self.record_event(&sender, &AgentEvent::ControlAction(receipt), cx);
    }

    pub fn steer(
        &mut self,
        target_id: &str,
        text: String,
        attachment_paths: Vec<PathBuf>,
        cx: &mut HostCx,
    ) {
        let Some((text, attachments)) =
            self.assemble_user_message(target_id, text, attachment_paths, cx)
        else {
            return;
        };
        self.steer_assembled(target_id, text, attachments, cx);
        self.clear_consumed_draft_context(target_id, cx);
    }

    pub(super) fn steer_assembled(
        &mut self,
        target_id: &str,
        text: String,
        attachments: Vec<Attachment>,
        cx: &mut HostCx,
    ) {
        let Some(active) = self.resident(target_id) else {
            return;
        };
        if let Runtime::Live(commands) = &active.runtime
            && commands.input_allowed().is_err()
        {
            self.send_turn_assembled(target_id, text, attachments, cx);
            return;
        }
        match active.route(true) {
            SendRouting::Send | SendRouting::Queue => {
                self.send_turn_assembled(target_id, text, attachments, cx)
            }
            SendRouting::QueueUnsupported => {
                let agent = active.meta.provider.display_name();
                self.send_turn_assembled(target_id, text, attachments, cx);
                self.report_error(
                    RuntimeError::SteerUnsupported {
                        agent: agent.to_string(),
                    },
                    cx,
                );
            }
            SendRouting::Steer => {
                let default_window = self.default_context_window(target_id);
                let Some(active) = self.resident_mut(target_id) else {
                    return;
                };
                let message = active.stamped(text, attachments, default_window, cx);
                self.steer_now_or_send(target_id, message, cx);
            }
        }
    }

    pub(super) fn steer_now_or_send(
        &mut self,
        target_id: &str,
        message: QueuedMessage,
        cx: &mut HostCx,
    ) {
        match self.steer_message(target_id, message, cx) {
            Ok(()) => {
                if self.settings.background_commands_on_steer {
                    self.background_awaited_calls(target_id);
                }
            }
            Err(message) => {
                self.report_error(RuntimeError::ProcessGone, cx);
                self.send_queued_message(target_id, *message, cx);
            }
        }
    }

    pub(super) fn steer_message(
        &mut self,
        target_id: &str,
        message: QueuedMessage,
        cx: &mut HostCx,
    ) -> Result<(), Box<QueuedMessage>> {
        let Some(active) = self.resident(target_id) else {
            return Err(Box::new(message));
        };
        let session_id = active.meta.id.clone();
        let wire_text = message.wire_text(active);
        let key = std::mem::replace(&mut cx.delivery_key, message.delivery_key.clone());
        let author = std::mem::replace(&mut cx.author, message.author.clone());
        let origin = cx.origin.replace(message.origin);
        let sender = std::mem::replace(&mut cx.sender, message.envelope.sender.clone());
        let delivery = cx
            .delivery
            .replace(message.envelope.delivery(DeliveryHow::Steered));
        let request_id =
            self.record_steer_request(&session_id, &message.text, &message.attachments, cx);
        cx.delivery_key = key;
        cx.author = author;
        cx.origin = origin;
        cx.sender = sender;
        cx.delivery = delivery;
        let steer = PendingSteer::of(request_id, message.clone());
        if !self.hand_over_steer(target_id, steer, wire_text, cx) {
            return Err(Box::new(message));
        }
        if let QueuedMessageKind::PullRequestWake { key, id } = &message.kind {
            self.acknowledge_pull_request_wake(target_id, key, id, &message.text, cx);
        }
        Ok(())
    }

    fn next_promotable(&self, session_id: &str) -> Option<u64> {
        let active = self
            .resident(session_id)
            .filter(|active| active.steers_now())?;
        active
            .queue
            .iter()
            .find(|message| active.promotable(message) && !self.queued_held(active, message))
            .map(|message| message.id)
    }

    pub(super) fn promote_queued_steers(&mut self, session_id: &str, cx: &mut HostCx) {
        while let Some((index, message)) = self.next_promotable(session_id).and_then(|id| {
            let active = self.resident_mut(session_id)?;
            let index = active.queue.iter().position(|message| message.id == id)?;
            Some((index, active.queue.remove(index)))
        }) {
            if let Err(message) = self.steer_message(session_id, message, cx) {
                if let Some(active) = self.resident_mut(session_id) {
                    active.queue.insert(index.min(active.queue.len()), *message);
                }
                return;
            }
        }
    }

    pub(super) fn hand_over_steer(
        &mut self,
        target_id: &str,
        steer: PendingSteer,
        wire_text: String,
        cx: &mut HostCx,
    ) -> bool {
        let Some(active) = self.resident_mut(target_id) else {
            return false;
        };
        let request_id = steer.request_id.clone();
        let attachments = steer.attachments.clone();
        let (space, reach) = (steer.space.clone(), steer.reach.clone());
        active.pending_steers.push(steer);
        if active
            .steer_now(request_id.clone(), wire_text, attachments)
            .is_ok()
        {
            active.enter_reach(reach);
            if space.is_some() {
                self.enter_turn_space(target_id, space);
            }
            return true;
        }
        active.pending_steers.pop();
        self.record_event(target_id, &AgentEvent::SteerRejected { request_id }, cx);
        false
    }

    pub(super) fn requeue_unconfirmed_steers(&mut self, session_id: &str, cx: &mut HostCx) {
        let steers = self
            .resident_mut(session_id)
            .map(|resident| std::mem::take(&mut resident.pending_steers))
            .unwrap_or_default();
        for steer in steers {
            self.record_event(
                session_id,
                &AgentEvent::SteerRejected {
                    request_id: steer.request_id.clone(),
                },
                cx,
            );
            if let Some(resident) = self.resident_mut(session_id) {
                resident.requeue_steer(steer);
            }
        }
    }

    pub fn steer_queued(&mut self, target_id: &str, id: u64, cx: &mut HostCx) {
        if self.resident(target_id).is_some_and(|active| {
            active
                .queue
                .iter()
                .any(|message| message.id == id && self.queued_held(active, message))
        }) {
            return;
        }
        let Some(active) = self.resident_mut(target_id) else {
            return;
        };
        let steers = active.steers_now();
        let unsupported = active.route(true) == SendRouting::QueueUnsupported
            && !matches!(&active.runtime, Runtime::Live(commands) if commands.input_allowed().is_err());
        let agent = active.meta.provider.display_name();
        let Some(mut message) = active.take_queued(id) else {
            return;
        };
        message.not_before = None;
        if steers {
            self.steer_now_or_send(target_id, message, cx);
        } else {
            self.send_queued_message(target_id, message, cx);
            if unsupported {
                self.report_error(
                    RuntimeError::SteerUnsupported {
                        agent: agent.to_string(),
                    },
                    cx,
                );
            }
        }
        self.reschedule_scheduled_wake(cx);
    }

    pub fn drop_queued(&mut self, target_id: &str, id: u64, cx: &mut HostCx) {
        if let Some(message) = self
            .resident_mut(target_id)
            .and_then(|active| active.take_queued(id))
        {
            self.reports_dropped(&message.reports, cx);
            self.write_receipt(
                target_id,
                &message.envelope,
                action::MESSAGE_DROPPED,
                None,
                cx,
            );
        }
        self.reschedule_scheduled_wake(cx);
        self.evaluate_thread_settlement(target_id, cx);
    }

    pub fn move_queued(&mut self, target_id: &str, id: u64, before: Option<u64>) {
        if let Some(active) = self.resident_mut(target_id) {
            active.move_queued(id, before);
        }
    }

    pub fn retry_turn(
        &mut self,
        target_id: &str,
        turn_id: String,
        cx: &mut HostCx,
    ) -> Result<(), tcode_protocol::ProtocolError> {
        let active = self
            .resident_mut(target_id)
            .ok_or_else(|| provider_command_error("The thread is no longer available."))?;
        if active.timeline.turn_running
            || !active
                .timeline
                .turn_retry
                .as_ref()
                .is_some_and(|retry| retry.turn_id == turn_id)
        {
            return Err(provider_command_error(
                "This turn can no longer be retried.",
            ));
        }
        let Runtime::Live(commands) = &active.runtime else {
            return Err(provider_command_error("The provider is no longer running."));
        };
        commands.try_send(SessionCommand::RetryTurn { turn_id })?;
        active.takes_on_work();
        active.turn_began();
        active.enter_reach(cx.reach.clone());
        self.enter_member_turn(target_id, cx);
        Ok(())
    }

    fn enter_member_turn(&mut self, target_id: &str, cx: &HostCx) {
        if cx.space.is_some() {
            self.enter_turn_space(target_id, cx.space.clone());
        }
    }

    pub fn interrupt(
        &mut self,
        target_id: &str,
        hand_back: bool,
        cx: &mut HostCx,
    ) -> Result<Vec<tcode_protocol::UnsentMessage>, tcode_protocol::ProtocolError> {
        self.pause_pull_request_watches(target_id, cx);
        let now = cx.clock().unix_millis();
        if self
            .resident(target_id)
            .is_some_and(|active| active.hand_over_waits() || active.waits_for_standby())
        {
            self.stop_hand_over(target_id, cx);
            self.resume_provider_queue(target_id, cx);
            self.evaluate_thread_settlement(target_id, cx);
        }
        if let Some(active) = self
            .resident_mut(target_id)
            .filter(|active| active.continuing)
        {
            active.shutdown_to_idle();
            return Ok(Vec::new());
        }
        if let Some(active) = self
            .resident_mut(target_id)
            .filter(|active| active.preparing_turn() && active.delivery_in_flight.is_none())
        {
            let unsent = if hand_back {
                active.take_unsent()
            } else {
                Vec::new()
            };
            let unsent = unsent
                .into_iter()
                .map(|message| tcode_protocol::UnsentMessage {
                    text: message.text,
                    attachments: message.attachments,
                })
                .collect();
            if active.models_waited > 0 {
                active.restart_to_idle();
                active.queue_held = !active.queue.is_empty();
            } else {
                active.interrupt_requested = true;
                active.interrupt_requested_at.get_or_insert(now);
            }
            self.evaluate_thread_settlement(target_id, cx);
            return Ok(unsent);
        }
        let Some(active) = self.resident(target_id).filter(|active| {
            active.turn_in_flight
                || active.delivery_in_flight.is_some()
                || active.timeline.turn_running
        }) else {
            return Ok(Vec::new());
        };
        let Runtime::Live(commands) = &active.runtime else {
            return Err(provider_command_error("The provider is no longer running."));
        };
        commands.try_send(SessionCommand::Interrupt)?;
        if let Some(active) = self.resident_mut(target_id) {
            active.interrupt_requested = true;
            active
                .interrupt_requested_at
                .get_or_insert(cx.clock().unix_millis());
        }
        self.cancel_computer_use_feedback(target_id);
        self.cancel_previews_of(target_id);
        Ok(Vec::new())
    }

    pub fn force_terminate(
        &mut self,
        target_id: &str,
        cx: &mut HostCx,
    ) -> Result<(), tcode_protocol::ProtocolError> {
        let Some(active) = self.resident_mut(target_id) else {
            return Err(provider_command_error("The thread is not open."));
        };
        let session_id = active.meta.id.clone();
        active.call_off_hand_over();
        if !active.runs() {
            return Ok(());
        }
        active.shutdown_to_idle();
        self.interrupt_native_subagent_work(&session_id, cx);
        self.mcp.computer_use.revoke(&session_id);
        self.requeue_unconfirmed_steers(&session_id, cx);
        self.clear_approvals(&session_id);
        let hold = |state: &mut Self, held: bool| {
            state
                .resident_mut(&session_id)
                .filter(|active| active.meta.dual.is_some())
                .map(|active| std::mem::replace(&mut active.queue_held, held))
        };
        let held = hold(self, true);
        self.close_abandoned_turn(&session_id, cx);
        if let Some(held) = held {
            hold(self, held);
        }
        Ok(())
    }

    pub(super) fn background_call_under_steer(&mut self, session_id: &str, item: &ThreadItem) {
        let steer_unread = self
            .resident(session_id)
            .is_some_and(|active| !active.pending_steers.is_empty());
        if steer_unread
            && self.settings.background_commands_on_steer
            && item.parent_item_id.is_none()
            && holds_back_a_steer(&item.content)
        {
            self.background_calls(session_id, vec![item.id.clone()]);
        }
    }

    fn background_awaited_calls(&mut self, session_id: &str) {
        let Some(records) = self.event_records.get(session_id) else {
            return;
        };
        let timeline = records.fold();
        let running = timeline.turns.len().saturating_sub(1);
        let awaited = timeline
            .entries
            .iter()
            .filter(|entry| {
                entry.turn == running
                    && !entry.background
                    && matches!(&entry.content, EntryContent::Item(content) if holds_back_a_steer(content))
            })
            .map(|entry| entry.id.clone())
            .collect();
        self.background_calls(session_id, awaited);
    }

    fn background_calls(&mut self, session_id: &str, item_ids: Vec<String>) {
        let movable = self.resident(session_id).is_some_and(|active| {
            active
                .meta
                .provider
                .caps()
                .background
                .is_some_and(|control| control.move_running)
        });
        if !movable {
            return;
        }
        for item_id in item_ids {
            if let Err(error) = self.move_to_background(session_id, item_id) {
                log::warn!("steer: could not move a running call to the background: {error:?}");
            }
        }
    }

    pub fn move_to_background(
        &mut self,
        target_id: &str,
        item_id: String,
    ) -> Result<(), tcode_protocol::ProtocolError> {
        let active = self
            .resident(target_id)
            .ok_or_else(|| provider_command_error("The thread is not open."))?;
        if !active
            .meta
            .provider
            .caps()
            .background
            .is_some_and(|control| control.move_running)
        {
            return Err(provider_command_error(
                "This provider cannot move a call into the background.",
            ));
        }
        let Runtime::Live(commands) = &active.runtime else {
            return Err(provider_command_error("The provider is no longer running."));
        };
        commands.try_send(SessionCommand::MoveToBackground { item_id })
    }

    pub fn stop_background_task(
        &mut self,
        target_id: &str,
        task_id: Option<String>,
        cx: &HostCx,
    ) -> Result<(), tcode_protocol::ProtocolError> {
        let held_stopped = self.resident(target_id).is_some()
            && super::tcode_plugins::terminal::stop_runs(self, target_id, task_id.as_deref(), cx);
        if held_stopped && task_id.is_some() {
            return Ok(());
        }
        let active = self
            .resident_mut(target_id)
            .ok_or_else(|| provider_command_error("The thread is not open."))?;
        for role in active.seats_running(task_id.as_deref()) {
            active.in_seat(role, |active| {
                let stops = active
                    .meta
                    .provider
                    .caps()
                    .background
                    .is_some_and(|control| control.stop.stops());
                if held_stopped && !(stops && active.background_task_count > 0) {
                    return Ok(());
                }
                if !stops {
                    return Err(provider_command_error(
                        "This provider cannot stop background work.",
                    ));
                }
                let Runtime::Live(commands) = &active.runtime else {
                    return Err(provider_command_error("The provider is no longer running."));
                };
                commands.try_send(SessionCommand::StopBackgroundTask {
                    task_id: task_id.clone(),
                })?;
                active
                    .background
                    .stopping(task_id.as_deref(), cx.clock().unix_millis());
                Ok(())
            })?;
        }
        Ok(())
    }

    pub fn read_background_output(
        &mut self,
        target_id: &str,
        task_id: String,
    ) -> Result<
        smol::channel::Receiver<Result<agent::BackgroundOutput, String>>,
        tcode_protocol::ProtocolError,
    > {
        let active = self
            .resident_mut(target_id)
            .ok_or_else(|| provider_command_error("The thread is not open."))?;
        let (reply, output) = smol::channel::bounded(1);
        for role in active.seats_running(Some(&task_id)) {
            let command = SessionCommand::ReadBackgroundOutput {
                task_id: task_id.clone(),
                reply: reply.clone(),
            };
            active.in_seat(role, |active| match &active.runtime {
                Runtime::Live(commands) => commands.try_send(command),
                _ => Err(provider_command_error("The provider is no longer running.")),
            })?;
        }
        Ok(output)
    }

    pub fn compact_context(
        &mut self,
        target_id: &str,
        cx: &mut HostCx,
    ) -> Result<(), tcode_protocol::ProtocolError> {
        let Some(active) = self.resident_mut(target_id) else {
            return Err(provider_command_error("The thread is not open."));
        };
        if active.turn_in_flight
            || active.delivery_in_flight.is_some()
            || active.timeline.turn_running
        {
            return Err(provider_command_error("A turn is still running."));
        }
        self.send_provider_operation(target_id, SessionCommand::Compact, cx)?;
        self.enter_member_turn(target_id, cx);
        Ok(())
    }

    pub fn change_goal(
        &mut self,
        target_id: &str,
        command: SessionCommand,
        cx: &mut HostCx,
    ) -> Result<(), tcode_protocol::ProtocolError> {
        let Some(active) = self.resident_mut(target_id) else {
            return Err(provider_command_error("The thread is not open."));
        };
        let Some(control) = active.meta.provider.caps().goals else {
            return Err(provider_command_error("This provider has no goal."));
        };
        if !control.live
            && (active.turn_in_flight
                || active.delivery_in_flight.is_some()
                || active.timeline.turn_running)
        {
            return Err(provider_command_error("A turn is still running."));
        }
        let turn = !control.live;
        self.send_provider_operation(target_id, command, cx)?;
        if turn {
            self.enter_member_turn(target_id, cx);
        }
        Ok(())
    }

    pub fn ask_side_question(
        &mut self,
        target_id: &str,
        question: String,
        cx: &mut HostCx,
    ) -> Result<smol::channel::Receiver<Result<agent::SideAnswer, String>>, ProtocolError> {
        let active = self
            .resident_mut(target_id)
            .ok_or_else(|| provider_command_error("The thread is not open."))?;
        if !active.meta.provider.caps().side_questions {
            return Err(provider_command_error(
                "This thread cannot take a side question.",
            ));
        }
        let (reply, answer) = smol::channel::bounded(1);
        let command = SessionCommand::AskSideQuestion { question, reply };
        if let Runtime::Live(commands) = &active.runtime {
            commands.try_send(command)?;
            return Ok(answer);
        }
        active.side_questions.push(command);
        self.ensure_session_started(target_id, cx);
        Ok(answer)
    }

    fn send_provider_operation(
        &mut self,
        id: &str,
        command: SessionCommand,
        cx: &mut HostCx,
    ) -> Result<(), ProtocolError> {
        let active = self
            .resident_mut(id)
            .ok_or_else(|| provider_command_error("The thread is not open."))?;
        if let Runtime::Live(commands) = &active.runtime
            && (!provider_execution::command_uses_model(&command)
                || !commands.configuration_changed())
        {
            return commands.try_send(command);
        }
        active.requested_command = Some(command);
        self.resume_provider_queue(id, cx);
        Ok(())
    }

    pub fn respond_approval(
        &mut self,
        target_id: &str,
        request_id: String,
        decision: ApprovalDecision,
        cx: &mut HostCx,
    ) -> Result<(), tcode_protocol::ProtocolError> {
        let answer = self.approval_answer(target_id, &request_id, &decision);
        self.respond_session_approval(target_id, request_id.clone(), decision)
            .map_err(provider_command_error)?;
        self.record_child_request_settled(target_id, &request_id, answer, cx);
        self.decision_authors
            .remove(&(target_id.to_string(), request_id.clone()));
        if let Some(author) = &cx.author {
            self.decision_authors
                .insert((target_id.to_string(), request_id), author.clone());
        }
        Ok(())
    }

    pub fn respond_user_input(
        &mut self,
        target_id: &str,
        request_id: String,
        answers: serde_json::Map<String, serde_json::Value>,
        cx: &mut HostCx,
    ) -> Result<(), tcode_protocol::ProtocolError> {
        let Some((commands, asked_as)) = self
            .resident(target_id)
            .and_then(|active| active.asker(&request_id))
        else {
            return Err(provider_command_error("The provider is no longer running."));
        };
        commands.try_send(SessionCommand::RespondUserInput {
            request_id: asked_as,
            answers,
        })?;
        self.decision_authors
            .remove(&(target_id.to_string(), request_id.clone()));
        if let Some(author) = &cx.author {
            self.decision_authors
                .insert((target_id.to_string(), request_id), author.clone());
        }
        Ok(())
    }
}

fn provider_command_error(error: impl std::fmt::Display) -> tcode_protocol::ProtocolError {
    tcode_protocol::ProtocolError::new("provider_unavailable", error.to_string())
}

fn holds_back_a_steer(content: &ItemContent) -> bool {
    matches!(
        content,
        ItemContent::CommandExecution { .. } | ItemContent::Subagent { .. }
    ) && content.status() == Some(agent::ItemStatus::InProgress)
}
