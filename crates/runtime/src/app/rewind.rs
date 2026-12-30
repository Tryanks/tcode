use agent::{DualRelay, DualRole, RewindFailure, RewindFailureReason, RewindPreviewResult};
use tcode_core::session::EntryContent;
use tcode_protocol::{PendingRewind, RewindBlocked, RewindStatus};

use super::*;

pub(super) struct RewindRequest {
    pub(super) checkpoint_id: String,
    pub(super) mode: RewindMode,
    pub(super) last_message: Option<String>,
    pub(super) undo_token: Option<String>,
    pub(super) client_id: Option<String>,
    pub(super) waiters: Vec<smol::channel::Sender<AgentEvent>>,
    pub(super) came_from: Option<Box<Backend>>,
    pub(super) forgets: Vec<DualRole>,
}

pub(super) struct Backend {
    provider: ProviderKind,
    acp_agent_id: Option<String>,
    profile_id: Option<String>,
    model: Option<String>,
    option_selections: Vec<OptionSelection>,
    resume_cursor: Option<agent::ResumeCursor>,
    scheduled_wakes: Vec<agent::ScheduledWake>,
    pending_fork: Option<agent::ForkPoint>,
    session_transfer_from: Option<String>,
    pending_relay: Option<PendingRelay>,
    provider_commands: Vec<ProviderCommand>,
}

impl Backend {
    fn replace(self, active: &mut ActiveSession) -> Self {
        active.shutdown_to_idle();
        active.provider_options.clear();
        active.confirmed_option_selections.clear();
        let meta = &mut active.meta;
        Self {
            provider: std::mem::replace(&mut meta.provider, self.provider),
            acp_agent_id: std::mem::replace(&mut meta.acp_agent_id, self.acp_agent_id),
            profile_id: std::mem::replace(&mut meta.profile_id, self.profile_id),
            model: std::mem::replace(&mut meta.model, self.model),
            option_selections: std::mem::replace(
                &mut meta.option_selections,
                self.option_selections,
            ),
            resume_cursor: std::mem::replace(&mut meta.resume_cursor, self.resume_cursor),
            scheduled_wakes: std::mem::replace(&mut meta.scheduled_wakes, self.scheduled_wakes),
            pending_fork: std::mem::replace(&mut meta.pending_fork, self.pending_fork),
            session_transfer_from: std::mem::replace(
                &mut meta.session_transfer_from,
                self.session_transfer_from,
            ),
            pending_relay: std::mem::replace(&mut meta.pending_relay, self.pending_relay),
            provider_commands: std::mem::replace(
                &mut active.provider_commands,
                self.provider_commands,
            ),
        }
    }
}

struct ReturnTo {
    provider: ProviderKind,
    model: Option<String>,
    session: agent::LeftSession,
    harness_rewinds: bool,
}

impl RewindRequest {
    fn command(&self) -> SessionCommand {
        match &self.undo_token {
            Some(undo_token) => SessionCommand::UndoRewind {
                checkpoint_id: self.checkpoint_id.clone(),
                undo_token: undo_token.clone(),
            },
            None => SessionCommand::Rewind {
                checkpoint_id: self.checkpoint_id.clone(),
                mode: self.mode,
                last_message: self.last_message.clone(),
            },
        }
    }

    fn failure(&self, failure: RewindFailure) -> AgentEvent {
        if self.undo_token.is_some() {
            AgentEvent::RewindUndoFailed {
                checkpoint_id: self.checkpoint_id.clone(),
                failure,
            }
        } else {
            AgentEvent::RewindFailed {
                checkpoint_id: self.checkpoint_id.clone(),
                mode: self.mode,
                failure,
            }
        }
    }
}

pub struct RewindAt<'a> {
    pub turn: usize,
    pub steer: Option<&'a str>,
    pub checkpoint: Option<&'a str>,
}

pub(super) struct PreviewRequest {
    checkpoint_id: String,
    mode: RewindMode,
    reply: smol::channel::Sender<RewindPreviewResult>,
}

impl AppState {
    pub(super) fn rewind_status(&self, active: &ActiveSession) -> Option<RewindStatus> {
        if Self::conversation_read_only(&active.meta) {
            return None;
        }
        let last = active.owner_of(active.timeline.turns.len().saturating_sub(1));
        let fresh = Self::begins_afresh(active, last);
        let conversation = fresh || active.meta.dual.is_some();
        let control = active
            .seat(last)
            .provider
            .caps()
            .rewind
            .filter(|_| !fresh && active.timeline.rewind_unavailable.is_none())
            .or_else(|| {
                (conversation || active.timeline.has_relays()).then_some(agent::RewindControl {
                    modes: if conversation {
                        &[RewindMode::Conversation]
                    } else {
                        &[]
                    },
                    first_turn_conversation: conversation,
                    steer_targets: false,
                    later_history: agent::LaterHistory::Truncated,
                    preview: agent::RewindPreviewKind::None,
                    restores_command_edits: false,
                })
            })?;
        let pending = self.rewind_requests.get(&active.meta.id);
        let blocked = if pending.is_some() {
            Some(RewindBlocked::InProgress)
        } else if active.delivery_in_flight.is_some() {
            Some(RewindBlocked::Delivering)
        } else {
            None
        };
        Some(RewindStatus {
            modes: control.modes.to_vec(),
            first_turn_conversation: control.first_turn_conversation,
            steer_targets: control.steer_targets,
            later_history: control.later_history,
            preview: control.preview,
            restores_command_edits: control.restores_command_edits,
            last_hand_over: active
                .timeline
                .hand_overs()
                .next_back()
                .map(|(turn, _)| turn),
            blocked,
            pending: pending.map(|request| PendingRewind {
                checkpoint_id: request.checkpoint_id.clone(),
                mode: request.mode,
                undo: request.undo_token.is_some(),
            }),
        })
    }

    fn begins_afresh(active: &ActiveSession, role: DualRole) -> bool {
        let seat = active.seat(role);
        seat.resume_cursor.is_none()
            && (seat.handoff_due || active.meta.moved_from.is_some())
            && !seat.provider.caps().relayed_history
    }

    pub(super) fn rewind_checkpoint(
        &self,
        active: &ActiveSession,
        at: &RewindAt<'_>,
        mode: RewindMode,
    ) -> Option<String> {
        let status = self.rewind_status(active)?;
        let elsewhere = match at.steer {
            None => active.timeline.rewind_return(at.turn, at.turn),
            Some(_) => active.timeline.left_session(at.turn).map(|_| None),
        };
        let offered = match elsewhere {
            Some(returns) => returns.is_some() && mode == tcode_core::session::RewindReturn::MODE,
            None => status.offers(mode, at.turn, at.steer.is_some()),
        };
        let handed_over = at.steer.is_none()
            && message_in(&active.timeline, at.turn, None)
                .is_some_and(|(text, _)| tcode_core::dual::opens_hand_over(&text));
        if status.blocked.is_some() || !offered || handed_over {
            return None;
        }
        let turn = active.timeline.turns.get(at.turn)?;
        let left = elsewhere
            .flatten()
            .filter(|returns| !returns.harness_rewinds)
            .map(|returns| returns.session.id.clone());
        match at.steer {
            None => left.or_else(|| turn.provider_checkpoint_id.clone()),
            Some(steer) => turn
                .steer_checkpoints
                .iter()
                .find(|(id, _)| id == steer)
                .map(|(_, checkpoint)| checkpoint.clone()),
        }
        .filter(|checkpoint| at.checkpoint.is_none_or(|seen| seen == checkpoint))
    }

    pub(super) fn rewind_undo_token(
        &self,
        active: &ActiveSession,
        checkpoint_id: &str,
    ) -> Option<String> {
        if self.rewind_status(active)?.blocked.is_some() {
            return None;
        }
        active
            .timeline
            .entries
            .iter()
            .rev()
            .find_map(|entry| match &entry.content {
                EntryContent::Rewound(rewound) => Some(rewound),
                _ => None,
            })
            .filter(|rewound| rewound.checkpoint_id == checkpoint_id)
            .and_then(|rewound| rewound.undo_token.clone())
    }

    pub fn rewind_turn(
        &mut self,
        target_id: &str,
        at: RewindAt<'_>,
        mode: RewindMode,
        client_id: Option<String>,
        cx: &mut HostCx,
    ) -> Option<smol::channel::Receiver<AgentEvent>> {
        let active = self.resident(target_id)?;
        let checkpoint_id = self.rewind_checkpoint(active, &at, mode)?;
        let returns = at
            .steer
            .is_none()
            .then(|| active.timeline.rewind_return(at.turn, at.turn))
            .flatten()
            .flatten()
            .map(|to| ReturnTo {
                provider: to.provider,
                model: to.model.map(str::to_owned),
                session: to.session.clone(),
                harness_rewinds: to.harness_rewinds,
            });
        let mut request = RewindRequest {
            checkpoint_id,
            mode,
            last_message: active
                .timeline
                .last_message(
                    at.turn,
                    active.meta.dual.as_ref().map(|dual| dual.id.as_str()),
                )
                .map(str::to_owned),
            undo_token: None,
            client_id,
            waiters: Vec::new(),
            came_from: None,
            forgets: Vec::new(),
        };
        let undone = Self::hand_overs_undone(active, at.turn, at.steer.is_some());
        let one_session = active.meta.dual.is_none()
            && (undone.is_empty() || returns.as_ref().is_some_and(|to| !to.harness_rewinds));
        if !one_session {
            return self.begin_dual_rewind(target_id, request, &at, returns.is_some(), undone, cx);
        }
        match returns {
            Some(to) => self.begin_return(target_id, request, to, cx),
            None if active.meta.provider.caps().relayed_history
                || Self::begins_afresh(active, DualRole::Lead) =>
            {
                request.forgets = vec![DualRole::Lead];
                self.begin_own_rewind(target_id, request, at.turn, cx)
            }
            None => self.begin_rewind_request(target_id, request, cx),
        }
    }

    fn hand_overs_undone(active: &ActiveSession, turn: usize, steer: bool) -> Vec<DualRelay> {
        active
            .timeline
            .hand_overs()
            .filter(|(opened, _)| *opened > turn || (*opened == turn && !steer))
            .map(|(_, relay)| relay.clone())
            .collect()
    }

    fn begin_dual_rewind(
        &mut self,
        target_id: &str,
        mut request: RewindRequest,
        at: &RewindAt<'_>,
        elsewhere: bool,
        undone: Vec<DualRelay>,
        cx: &mut HostCx,
    ) -> Option<smol::channel::Receiver<AgentEvent>> {
        let active = self.resident(target_id)?;
        let pair = active.meta.dual.as_ref();
        let owner = active.owner_of(at.turn);
        let seat = active.seat(owner);
        let native =
            !elsewhere
                && active.timeline.rewind_unavailable.is_none()
                && !seat.provider.caps().relayed_history
                && seat.resume_cursor.is_some()
                && !seat.handoff_due
                && seat.provider.caps().rewind.is_some_and(|control| {
                    control.offers(request.mode, at.turn, at.steer.is_some())
                })
                && undone.iter().all(|relay| {
                    pair.is_some_and(|pair| pair.id == relay.pair)
                        && !(relay.whole && relay.to == owner)
                });
        request.forgets = [DualRole::Lead, DualRole::Executor]
            .into_iter()
            .filter(|role| {
                if *role == owner {
                    !native
                } else {
                    undone.iter().any(|relay| relay.to == *role)
                }
            })
            .collect();
        let restores_files = native || seat.provider.caps().relayed_history;
        if request.mode.includes_files() && !restores_files {
            return None;
        }
        if active.turn_in_flight || active.timeline.turn_running {
            self.resident_mut(target_id)?.queue_held = true;
            self.force_terminate(target_id, cx).ok()?;
            let active = self.resident_mut(target_id)?;
            active.queue_held = !active.queue.is_empty();
        }
        if !native {
            return self.begin_own_rewind(target_id, request, at.turn, cx);
        }
        if self.resident(target_id)?.role() != owner {
            self.change_seat(target_id, cx);
        }
        self.begin_rewind_request(target_id, request, cx)
    }

    pub(super) fn write_journal_dir(&self, session_id: &str) -> PathBuf {
        tcode_services::user_files::write_journal_dir(self.store.root(), session_id)
    }

    fn restore_points_from(active: &ActiveSession, turn: usize) -> Vec<String> {
        active
            .timeline
            .turns
            .iter()
            .skip(turn)
            .filter_map(|turn| turn.provider_checkpoint_id.clone())
            .collect()
    }

    fn begin_own_rewind(
        &mut self,
        target_id: &str,
        mut request: RewindRequest,
        turn: usize,
        cx: &mut HostCx,
    ) -> Option<smol::channel::Receiver<AgentEvent>> {
        let active = self.resident_mut(target_id)?;
        let session_id = active.meta.id.clone();
        let (waiter, answer) = smol::channel::bounded(1);
        request.waiters.push(waiter);
        let (checkpoint_id, mode) = (request.checkpoint_id.clone(), request.mode);
        let running = active.turn_in_flight || active.timeline.turn_running;
        if !running && !active.queue.is_empty() {
            active.queue_held = true;
        }
        active.idle_since = None;
        let checkpoints = Self::restore_points_from(active, turn);
        self.rewind_requests.insert(session_id.clone(), request);
        if running {
            let refused = AgentEvent::RewindFailed {
                checkpoint_id,
                mode,
                failure: RewindFailure::new(RewindFailureReason::TurnRunning, None),
            };
            self.on_rewind_outcome(&session_id, refused, cx);
            return Some(answer);
        }
        let dir = self.write_journal_dir(&session_id);
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let files = if mode.includes_files() {
                let restored = host_cx
                    .unblock(move || {
                        agent::write_journal::WriteJournal::restore(&dir, &checkpoints)
                    })
                    .await;
                Some(restored.map_err(|error| error.to_string()))
            } else {
                None
            };
            host_cx.enqueue(move |state, cx| {
                state.finish_own_rewind(&session_id, checkpoint_id, mode, files, cx)
            });
        });
        Some(answer)
    }

    fn finish_own_rewind(
        &mut self,
        session_id: &str,
        checkpoint_id: String,
        mode: RewindMode,
        files: Option<Result<agent::RewindFiles, String>>,
        cx: &mut HostCx,
    ) {
        if !self.rewind_requests.contains_key(session_id) {
            return;
        }
        let files = match files.transpose() {
            Ok(files) => files,
            Err(error) => {
                let failed = AgentEvent::RewindFailed {
                    checkpoint_id,
                    mode,
                    failure: RewindFailure::new(RewindFailureReason::Other, error),
                };
                self.on_rewind_outcome(session_id, failed, cx);
                return;
            }
        };
        let opened_by_relay = self
            .resident(session_id)
            .is_some_and(|active| handoff_prompt(&active.timeline, &checkpoint_id).is_some());
        let made = if opened_by_relay {
            AgentEvent::RelayUndone {
                relay: checkpoint_id,
            }
        } else {
            AgentEvent::RewindCompleted {
                checkpoint_id,
                mode,
                prefill: None,
                prefill_attachments: Vec::new(),
                later_history: agent::LaterHistory::Truncated,
                files,
                incomplete: None,
                undo_token: None,
            }
        };
        self.on_rewind_outcome(session_id, made, cx);
    }

    fn begin_return(
        &mut self,
        target_id: &str,
        mut request: RewindRequest,
        to: ReturnTo,
        cx: &mut HostCx,
    ) -> Option<smol::channel::Receiver<AgentEvent>> {
        let profile_id = to.session.profile.clone();
        let backend = Backend {
            provider: to.provider,
            provider_commands: self.cached_provider_commands(
                to.provider,
                profile_id.as_deref(),
                to.session.acp_agent.as_deref(),
            ),
            acp_agent_id: to.session.acp_agent,
            profile_id,
            model: to.model,
            option_selections: to.session.options,
            resume_cursor: Some(to.session.resume),
            scheduled_wakes: Vec::new(),
            pending_fork: None,
            session_transfer_from: None,
            pending_relay: None,
        };
        let active = self.resident_mut(target_id)?;
        let session_id = active.meta.id.clone();
        if !active.queue.is_empty() {
            active.queue_held = true;
        }
        let came_from = backend.replace(active);
        request.came_from = to.harness_rewinds.then(|| Box::new(came_from));
        let (waiter, answer) = smol::channel::bounded(1);
        request.waiters.push(waiter);
        let undone = AgentEvent::RelayUndone {
            relay: request.checkpoint_id.clone(),
        };
        self.rewind_requests.insert(session_id.clone(), request);
        self.close_abandoned_turn(&session_id, cx);
        if to.harness_rewinds {
            self.ensure_started(target_id, cx);
        } else {
            self.on_rewind_outcome(&session_id, undone, cx);
        }
        Some(answer)
    }

    pub fn undo_rewind(
        &mut self,
        target_id: &str,
        checkpoint_id: &str,
        cx: &mut HostCx,
    ) -> Option<smol::channel::Receiver<AgentEvent>> {
        let active = self.resident(target_id)?;
        let undo_token = self.rewind_undo_token(active, checkpoint_id)?;
        let mode = active
            .timeline
            .entries
            .iter()
            .rev()
            .find_map(|entry| match &entry.content {
                EntryContent::Rewound(rewound) => Some(rewound.mode),
                _ => None,
            })?;
        self.begin_rewind_request(
            target_id,
            RewindRequest {
                checkpoint_id: checkpoint_id.to_owned(),
                mode,
                last_message: None,
                undo_token: Some(undo_token),
                client_id: None,
                waiters: Vec::new(),
                came_from: None,
                forgets: Vec::new(),
            },
            cx,
        )
    }

    fn begin_rewind_request(
        &mut self,
        target_id: &str,
        mut request: RewindRequest,
        cx: &mut HostCx,
    ) -> Option<smol::channel::Receiver<AgentEvent>> {
        let active = self.resident_mut(target_id)?;
        let session_id = active.meta.id.clone();
        if request.undo_token.is_none() && !active.queue.is_empty() {
            active.queue_held = true;
        }
        let live = match &active.runtime {
            Runtime::Live(commands) => Some(commands.clone()),
            Runtime::Idle | Runtime::Starting { .. } => None,
        };
        active.idle_since = None;
        let (waiter, answer) = smol::channel::bounded(1);
        request.waiters.push(waiter);
        let command = request.command();
        self.rewind_requests.insert(session_id.clone(), request);
        match live {
            Some(commands) => {
                if commands.try_send(command).is_err() {
                    self.settle_rewind_unanswered(
                        &session_id,
                        RewindFailureReason::ProcessGone,
                        cx,
                    );
                }
            }
            None => self.ensure_started(target_id, cx),
        }
        Some(answer)
    }

    pub fn preview_rewind(
        &mut self,
        target_id: &str,
        at: RewindAt<'_>,
        mode: RewindMode,
        cx: &mut HostCx,
    ) -> smol::channel::Receiver<RewindPreviewResult> {
        let (reply, answer) = smol::channel::bounded(1);
        let refused = |reason| RewindPreviewResult::Refused(RewindFailure::new(reason, None));
        let Some(active) = self.resident(target_id) else {
            let _ = reply.try_send(refused(RewindFailureReason::ProcessGone));
            return answer;
        };
        let previews = active
            .meta
            .provider
            .caps()
            .rewind
            .is_some_and(|control| control.preview != agent::RewindPreviewKind::None);
        let elsewhere =
            (at.steer.is_none() && active.timeline.rewind_return(at.turn, at.turn).is_some())
                || !Self::hand_overs_undone(active, at.turn, at.steer.is_some()).is_empty()
                || active.meta.dual.as_ref().is_some_and(|dual| {
                    active.timeline.dual_role_at(&dual.id, at.turn) != dual.role
                });
        let Some(checkpoint_id) = self
            .rewind_checkpoint(active, &at, mode)
            .filter(|_| previews && !elsewhere)
        else {
            let _ = reply.try_send(refused(RewindFailureReason::Unsupported));
            return answer;
        };
        let session_id = active.meta.id.clone();
        if active.meta.provider.caps().relayed_history {
            let checkpoints = if mode.includes_files() {
                Self::restore_points_from(active, at.turn)
            } else {
                Vec::new()
            };
            let dir = self.write_journal_dir(&session_id);
            let host_cx = cx.clone();
            HostCx::spawn_detached(cx, async move {
                let preview = host_cx
                    .unblock(move || {
                        agent::write_journal::WriteJournal::preview(&dir, &checkpoints)
                    })
                    .await;
                let _ = reply.try_send(RewindPreviewResult::Ready(preview));
            });
            return answer;
        }
        let live = match &active.runtime {
            Runtime::Live(commands) => Some(commands.clone()),
            Runtime::Idle | Runtime::Starting { .. } => None,
        };
        let command = SessionCommand::PreviewRewind {
            checkpoint_id: checkpoint_id.clone(),
            mode,
        };
        self.rewind_previews
            .entry(session_id.clone())
            .or_default()
            .push(PreviewRequest {
                checkpoint_id,
                mode,
                reply,
            });
        match live {
            Some(commands) => {
                if commands.try_send(command).is_err() {
                    self.settle_previews(&session_id, RewindFailureReason::ProcessGone);
                }
            }
            None => self.ensure_started(target_id, cx),
        }
        answer
    }

    pub(super) fn send_waiting_rewinds(
        &mut self,
        session_id: &str,
        commands: &ProviderCommands,
        cx: &mut HostCx,
    ) -> bool {
        for preview in self.rewind_previews.get(session_id).into_iter().flatten() {
            let _ = commands.try_send(SessionCommand::PreviewRewind {
                checkpoint_id: preview.checkpoint_id.clone(),
                mode: preview.mode,
            });
        }
        let Some(command) = self
            .rewind_requests
            .get(session_id)
            .map(RewindRequest::command)
        else {
            return false;
        };
        if commands.try_send(command).is_err() {
            self.settle_rewind_unanswered(session_id, RewindFailureReason::ProcessGone, cx);
        }
        true
    }

    pub(super) fn settle_rewind_unanswered(
        &mut self,
        session_id: &str,
        reason: RewindFailureReason,
        cx: &mut HostCx,
    ) {
        self.settle_previews(session_id, reason);
        if let Some(request) = self.rewind_requests.get(session_id) {
            let event = request.failure(RewindFailure::new(reason, None));
            self.on_rewind_outcome(session_id, event, cx);
        }
    }

    fn settle_previews(&mut self, session_id: &str, reason: RewindFailureReason) {
        for preview in self
            .rewind_previews
            .remove(session_id)
            .into_iter()
            .flatten()
        {
            let _ = preview
                .reply
                .try_send(RewindPreviewResult::Refused(RewindFailure::new(
                    reason, None,
                )));
        }
    }

    pub(super) fn drop_rewind_requests(&mut self, session_id: &str) {
        if let Some(came_from) = self
            .rewind_requests
            .remove(session_id)
            .and_then(|request| request.came_from)
            && let Some(active) = self.resident_mut(session_id)
        {
            came_from.replace(active);
        }
        self.settle_previews(session_id, RewindFailureReason::ProcessGone);
    }

    pub(super) fn on_rewind_outcome(
        &mut self,
        session_id: &str,
        event: AgentEvent,
        cx: &mut HostCx,
    ) {
        if let AgentEvent::RewindPreviewed {
            checkpoint_id,
            mode,
            result,
        } = event
        {
            let previews = self
                .rewind_previews
                .entry(session_id.to_owned())
                .or_default();
            previews.retain(|preview| {
                let answered = preview.checkpoint_id == checkpoint_id && preview.mode == mode;
                if answered {
                    let _ = preview.reply.try_send(result.clone());
                }
                !answered
            });
            if previews.is_empty() {
                self.rewind_previews.remove(session_id);
            }
            return;
        }
        let mut request = self.rewind_requests.remove(session_id);
        let mut event = event;
        let handoff_prompt = match &event {
            AgentEvent::RelayUndone { relay } => self
                .resident(session_id)
                .and_then(|active| handoff_prompt(&active.timeline, relay)),
            _ => None,
        };
        if let Some(came_from) = request
            .as_mut()
            .and_then(|request| request.came_from.take())
        {
            match &mut event {
                AgentEvent::RewindCompleted { undo_token, .. } => *undo_token = None,
                _ => {
                    if let Some(active) = self.resident_mut(session_id) {
                        came_from.replace(active);
                    }
                }
            }
        }
        let conversation_cut = match &event {
            AgentEvent::RewindCompleted { mode, .. } => mode.includes_conversation(),
            AgentEvent::RelayUndone { .. } => true,
            _ => false,
        };
        let forgets = request
            .as_mut()
            .map(|request| std::mem::take(&mut request.forgets))
            .filter(|_| conversation_cut)
            .unwrap_or_default();
        self.forget_sessions(session_id, forgets, cx);
        if conversation_cut && let Some(active) = self.resident_mut(session_id) {
            active.drop_held_hand_over();
            active.prompt_suggestion = None;
        }
        if let AgentEvent::RewindCompleted {
            checkpoint_id,
            mode,
            prefill,
            prefill_attachments,
            ..
        } = &mut event
            && mode.includes_conversation()
            && let Some((text, attachments)) = self
                .resident(session_id)
                .and_then(|active| stored_prompt(&active.timeline, checkpoint_id))
        {
            *prefill = Some(text);
            if prefill_attachments.is_empty() {
                *prefill_attachments = attachments;
            }
        }
        if let AgentEvent::RewindFailed { failure, .. }
        | AgentEvent::RewindUndoFailed { failure, .. } = &event
        {
            log::warn!(
                "rewind in {session_id} failed: {:?} {}",
                failure.reason,
                failure.detail.as_deref().unwrap_or_default()
            );
        }
        self.record_event(session_id, &event, cx);
        if let AgentEvent::RewindCompleted {
            prefill,
            prefill_attachments,
            mode,
            ..
        } = &event
            && mode.includes_conversation()
            && let Some(client_id) = request
                .as_ref()
                .and_then(|request| request.client_id.clone())
            && let Some(text) = prefill
        {
            self.emit_domain(
                Topic::SessionStatus {
                    session_id: session_id.to_owned(),
                },
                ServerEvent::RewindPrefill {
                    session_id: session_id.to_owned(),
                    client_id,
                    text: text.clone(),
                    attachments: prefill_attachments.clone(),
                },
                cx,
            );
        }
        if let Some((text, attachments)) = handoff_prompt
            && let Some(client_id) = request
                .as_ref()
                .and_then(|request| request.client_id.clone())
        {
            self.emit_domain(
                Topic::SessionStatus {
                    session_id: session_id.to_owned(),
                },
                ServerEvent::RewindPrefill {
                    session_id: session_id.to_owned(),
                    client_id,
                    text,
                    attachments,
                },
                cx,
            );
        }
        self.mutate_resident_meta(session_id, true, cx, |_| {});
        for waiter in request.into_iter().flat_map(|request| request.waiters) {
            let _ = waiter.try_send(event.clone());
        }
        if matches!(event, AgentEvent::RewindFailed { .. })
            && let Some(resident) = self.resident_mut(session_id)
        {
            resident.queue_held = false;
        }
        if !self.residents.live.contains_key(session_id) {
            self.on_background_turn_completed(session_id, cx);
            return;
        }
        self.resume_provider_queue(session_id, cx);
        self.mark_resident_idle(session_id, cx);
    }
}

fn stored_prompt(
    timeline: &tcode_core::session::Timeline,
    checkpoint_id: &str,
) -> Option<(String, Vec<String>)> {
    let (turn, steer) = timeline
        .turns
        .iter()
        .enumerate()
        .find_map(|(index, turn)| {
            if turn.provider_checkpoint_id.as_deref() == Some(checkpoint_id) {
                return Some((index, None));
            }
            turn.steer_checkpoints
                .iter()
                .find(|(_, checkpoint)| checkpoint == checkpoint_id)
                .map(|(steer, _)| (index, Some(steer.as_str())))
        })?;
    message_in(timeline, turn, steer)
}

fn handoff_prompt(
    timeline: &tcode_core::session::Timeline,
    relay: &str,
) -> Option<(String, Vec<String>)> {
    let turn = timeline
        .entries
        .iter()
        .find_map(|entry| match &entry.content {
            EntryContent::ProviderRelay {
                left: Some(left), ..
            } if left.id == relay => Some(entry.turn),
            _ => None,
        })?;
    message_in(timeline, turn, None)
}

fn message_in(
    timeline: &tcode_core::session::Timeline,
    turn: usize,
    steer: Option<&str>,
) -> Option<(String, Vec<String>)> {
    timeline.entries.iter().find_map(|entry| {
        if entry.turn != turn || steer.is_some_and(|steer| entry.id != steer) {
            return None;
        }
        match &entry.content {
            EntryContent::Item(agent::ItemContent::UserMessage { text, attachments })
            | EntryContent::Steer {
                text, attachments, ..
            } => Some((text.clone(), attachments.clone())),
            _ => None,
        }
    })
}

#[cfg(test)]
#[path = "rewind_tests.rs"]
mod tests;
