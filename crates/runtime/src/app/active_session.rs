use super::*;
use tcode_core::notice::{CallbackClass, callback_class};
use tcode_protocol::QueuedPending;

#[derive(Debug, Clone, PartialEq)]
pub struct QueuedMessage {
    pub id: u64,
    pub(super) delivery_key: Option<String>,
    pub author: Option<Author>,
    pub(super) space: Option<String>,
    pub(super) reach: Option<Reach>,
    pub(super) space_held: bool,
    pub origin: MessageOrigin,
    pub text: String,
    pub(super) relay_transcript: Option<String>,
    pub(super) missed_work: Option<super::dual::MissedWork>,
    pub attachments: Vec<Attachment>,
    pub not_before: Option<SystemTime>,
    pub(super) options: TurnOptions,
    pub(super) context_window_changed: Option<u64>,
    pub(super) kept_settings: bool,
    pub(super) reports: Vec<ReportHandover>,
    pub(super) kind: QueuedMessageKind,
    pub(super) envelope: Envelope,
    pub(super) behind_turn: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Envelope {
    pub(super) sender: Option<ThreadRef>,
    pub(super) sent_at: Option<u64>,
    pub(super) message_id: Option<String>,
    pub(super) due: Option<u64>,
    pub(super) steer_when_running: bool,
}

impl Envelope {
    pub(super) fn delivery(&self, how: DeliveryHow) -> MessageDelivery {
        MessageDelivery {
            how,
            sent_at: self.sent_at,
            due: self.due,
            message_id: self.message_id.clone(),
        }
    }

    pub(super) fn from_host(cx: &HostCx) -> Self {
        Self {
            sent_at: Some(cx.clock().unix_millis()),
            steer_when_running: true,
            ..Self::default()
        }
    }

    pub(super) fn local_sender(&self) -> Option<(&str, &str)> {
        let sender = self
            .sender
            .as_ref()
            .filter(|sender| sender.machine.is_none())?;
        Some((&sender.thread_id, self.message_id.as_deref()?))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReportHandover {
    pub(super) child: String,
    pub(super) text: String,
    pub(super) remote: Option<(String, String)>,
}

pub(super) use tcode_core::session::QueuedMessageKind;

impl QueuedMessage {
    pub(super) fn wire_text(&self, active: &ActiveSession) -> String {
        let text = if let Some(missed) = &self.missed_work {
            missed.prompt(&self.text)
        } else if let Some(transcript) = &self.relay_transcript {
            assemble_relay_prompt(transcript, &self.text)
        } else {
            self.text.clone()
        };
        active
            .meta
            .provider
            .native_skill_invocation(text, &active.provider_commands)
    }
}

pub(super) fn unix_secs(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|since| since.as_secs())
}

pub(super) fn attachment_paths(attachments: &[Attachment]) -> Vec<String> {
    attachments
        .iter()
        .filter_map(|attachment| attachment.source_path.clone())
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SendRouting {
    Send,
    Queue,
    Steer,
    QueueUnsupported,
}

#[derive(Default)]
pub(super) enum Runtime {
    #[default]
    Idle,
    Starting {
        generation: u64,
    },
    Live(ProviderCommands),
}

pub struct ActiveSession {
    pub meta: SessionMeta,
    pub timeline: Timeline,
    pub git_branch: Option<String>,
    pub branches: Vec<String>,
    pub draft: bool,
    pub(super) draft_device_id: Option<String>,
    pub(super) runtime: Runtime,
    pub(super) provider_processes: agent::SessionProcesses,
    pub(super) hand_over: Option<String>,
    pub(super) executor_at_work: bool,
    pub(super) open_requests: HashMap<String, String>,
    pub(super) queue_held: bool,
    pub(super) queue_mark: super::cut_off::QueueMark,
    pub(super) continuing: bool,
    pub(super) live_model: Option<String>,
    pub(super) live_cwd: PathBuf,
    pub(super) live_profile_id: Option<String>,
    pub(super) live_option_selections: Vec<OptionSelection>,
    pub(super) collaboration_brief: Option<String>,
    pub(super) live_collaboration_brief: Option<String>,
    pub(super) confirmed_option_selections: Vec<OptionSelection>,
    pub(super) confirmed_model: Option<Option<String>>,
    pub(super) settings_apply_in_flight: Option<LiveSettings>,
    pub(super) settings_refused: Option<LiveSettings>,
    pub draft_workspace: WorkspaceMode,
    pub(super) preparing_worktree: bool,
    pub(super) queue: Vec<QueuedMessage>,
    pub(super) next_queue_id: u64,
    pub(super) delivery_in_flight: Option<u64>,
    pub(super) pending_steers: Vec<PendingSteer>,
    pub(super) turn_space: Option<String>,
    pub(super) turn_reach: Option<Reach>,
    pub(super) turn_policy: Option<tcode_protocol::SpacePolicy>,
    pub(super) turn_in_flight: bool,
    pub(super) turn_woken_by_control: bool,
    pub(super) models_waited: u32,
    pub(super) models_lost: Option<bool>,
    pub(super) continued_after_models_lost: bool,
    pub(super) interrupt_requested: bool,
    pub(super) interrupt_requested_at: Option<u64>,
    pub(super) requested_command: Option<SessionCommand>,
    pub(super) side_questions: Vec<SessionCommand>,
    pub(super) background_task_count: usize,
    pub(super) background: super::background::BackgroundWork,
    pub(super) subagent_progress: HashMap<String, agent::SubagentProgress>,
    pub(super) mcp_servers_attached: bool,
    pub(super) idle_since: Option<Instant>,
    pub(super) provider_commands: Vec<ProviderCommand>,
    pub(super) prompt_suggestion: Option<String>,
    pub(super) provider_options: Vec<OptionDescriptor>,
    pub terminal_workspace: TerminalWorkspace,
    pub(super) standby: Option<Box<super::dual::StandbySeat>>,
    pub(super) _pump: Option<HostTask<()>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct PendingSteer {
    pub(super) request_id: String,
    pub(super) text: String,
    pub(super) attachments: Vec<Attachment>,
    pub(super) author: Option<Author>,
    pub(super) space: Option<String>,
    pub(super) reach: Option<Reach>,
    pub(super) origin: Option<MessageOrigin>,
    pub(super) reports: Vec<ReportHandover>,
    pub(super) kind: QueuedMessageKind,
    pub(super) delivery_key: Option<String>,
    pub(super) envelope: Envelope,
}

impl PendingSteer {
    pub(super) fn of(request_id: String, message: QueuedMessage) -> Self {
        Self {
            request_id,
            text: message.text,
            attachments: message.attachments,
            author: message.author,
            space: message.space,
            reach: message.reach,
            origin: Some(message.origin),
            reports: message.reports,
            kind: message.kind,
            delivery_key: message.delivery_key,
            envelope: message.envelope,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct LiveSettings {
    pub(super) model: Option<String>,
    pub(super) option_selections: Vec<OptionSelection>,
}

impl ActiveSession {
    pub(super) fn new(
        meta: SessionMeta,
        draft: bool,
        provider_commands: Vec<ProviderCommand>,
    ) -> Self {
        let live_cwd = meta.cwd.clone();
        let live_profile_id = meta.profile_id.clone();
        macro_rules! active_session {
            ([$($f:ident : $v:expr;)*] [$($z:ident)*]) => {
                Self { $($f: $v,)* $($z: Default::default(),)* }
            };
        }
        active_session! {
            [
                meta: meta;
                draft: draft;
                runtime: Runtime::Idle;
                live_cwd: live_cwd;
                live_profile_id: live_profile_id;
                draft_workspace: WorkspaceMode::LocalCheckout;
                mcp_servers_attached: true;
                provider_commands: provider_commands;
            ]
            [
                timeline git_branch branches draft_device_id provider_processes
                queue_held queue_mark continuing hand_over executor_at_work open_requests live_model live_option_selections collaboration_brief
                live_collaboration_brief confirmed_option_selections confirmed_model
                settings_apply_in_flight settings_refused preparing_worktree queue next_queue_id
                delivery_in_flight pending_steers turn_space turn_reach turn_policy turn_in_flight
                turn_woken_by_control models_waited models_lost continued_after_models_lost interrupt_requested interrupt_requested_at requested_command side_questions
                background_task_count background subagent_progress idle_since prompt_suggestion provider_options terminal_workspace standby _pump
            ]
        }
    }

    pub(super) fn pending_relay_source(&self) -> PendingRelay {
        self.meta
            .pending_relay
            .clone()
            .unwrap_or_else(|| PendingRelay {
                from_provider: self.meta.provider,
                from_model: self.meta.model.clone(),
                from_profile: self.meta.profile_id.clone(),
                from_acp_agent: self.meta.acp_agent_id.clone(),
                from_options: self.meta.option_selections.clone(),
            })
    }

    pub(super) fn resume_cursor_for_fresh_provider(&mut self) {
        self.shutdown_to_idle();
        self.meta.resume_cursor = None;
        self.meta.pending_fork = None;
        self.meta.session_transfer_from = None;
        self.meta.pending_relay = None;
    }

    pub(super) fn model_changed_while_live(&self) -> bool {
        matches!(self.runtime, Runtime::Live(_)) && self.meta.model != self.live_model
    }

    pub(super) fn permission_descriptor(&self) -> Option<OptionDescriptor> {
        let Some(descriptor) = permission_control(self.meta.provider) else {
            return self
                .provider_options
                .iter()
                .find(|option| option.role() == agent::OptionRole::Permission)
                .cloned();
        };
        let id = descriptor.id();
        self.provider_options
            .iter()
            .find(|option| option.id() == id)
            .cloned()
            .or(Some(descriptor))
    }

    pub(super) fn option_value(
        descriptor: &OptionDescriptor,
        selections: &[OptionSelection],
    ) -> Option<serde_json::Value> {
        selections
            .iter()
            .find(|selection| selection.id == descriptor.id())
            .map(|selection| selection.value.clone())
            .or_else(|| descriptor.default_value())
    }

    pub(super) fn permission_restart_id(&self, incoming: &[OptionSelection]) -> Option<String> {
        let descriptor = self.permission_descriptor()?;
        let selected = Self::option_value(&descriptor, &self.meta.option_selections);
        let incoming = Self::option_value(&descriptor, incoming);
        (descriptor.value_requires_restart(selected.as_ref())
            || descriptor.value_requires_restart(incoming.as_ref()))
        .then(|| descriptor.id().to_owned())
    }

    /// The permission selection changed in a way only a restart applies.
    pub(super) fn permission_restart_pending(&self) -> bool {
        matches!(self.runtime, Runtime::Live(_))
            && self.permission_descriptor().is_some_and(|descriptor| {
                descriptor.requires_restart(
                    Self::option_value(&descriptor, &self.live_option_selections).as_ref(),
                    Self::option_value(&descriptor, &self.meta.option_selections).as_ref(),
                )
            })
    }

    fn send_option(&self, id: &str) -> Option<&OptionSelection> {
        let Runtime::Live(commands) = &self.runtime else {
            return None;
        };
        let selection = self
            .meta
            .option_selections
            .iter()
            .find(|selection| selection.id == id)?;
        let _ = commands.try_send(SessionCommand::SetOption {
            id: selection.id.clone(),
            value: selection.value.clone(),
        });
        Some(selection)
    }

    pub(super) fn send_permission(&self) {
        if let Some(descriptor) = self.permission_descriptor()
            && self
                .permission_restart_id(&self.live_option_selections)
                .is_none()
        {
            self.send_option(descriptor.id());
        }
    }

    pub(super) fn permission_changed_while_starting(&self) -> bool {
        self.permission_descriptor().is_some_and(|descriptor| {
            let chosen = |selections: &[OptionSelection]| {
                selections
                    .iter()
                    .find(|selection| selection.id == descriptor.id())
                    .cloned()
            };
            chosen(&self.meta.option_selections) != chosen(&self.live_option_selections)
        })
    }

    pub(super) fn push_live_option(&mut self, id: &str) {
        if self.meta.provider.caps().live_option_push.supports(id)
            && let Some(sent) = self.send_option(id).cloned()
        {
            self.live_option_selections
                .retain(|selection| selection.id != id);
            self.live_option_selections.push(sent);
        }
    }

    pub(super) fn adopt_provider_options(
        &mut self,
        descriptors: &[OptionDescriptor],
        selections: &[OptionSelection],
    ) {
        let wire = matches!(
            self.meta.provider.caps().option_descriptors,
            OptionDescriptors::Wire
        );
        if wire {
            let current_ids: HashSet<_> = descriptors.iter().map(OptionDescriptor::id).collect();
            let retired_ids: HashSet<_> = self
                .provider_options
                .iter()
                .map(OptionDescriptor::id)
                .filter(|id| !current_ids.contains(id))
                .map(str::to_owned)
                .collect();
            for list in [
                &mut self.meta.option_selections,
                &mut self.live_option_selections,
                &mut self.confirmed_option_selections,
            ] {
                list.retain(|s| !retired_ids.contains(&s.id));
            }
            self.provider_options = descriptors.to_vec();
        } else {
            for descriptor in descriptors {
                let id = descriptor.id();
                self.provider_options.retain(|e| e.id() != id);
                self.provider_options.push(descriptor.clone());
            }
        }
        let launch_permission_id = self
            .permission_restart_pending()
            .then(|| self.permission_descriptor())
            .flatten()
            .map(|descriptor| descriptor.id().to_owned());
        let upsert = |list: &mut Vec<OptionSelection>, selection: &OptionSelection| {
            list.retain(|value| value.id != selection.id);
            list.push(selection.clone());
        };
        for selection in selections {
            upsert(&mut self.confirmed_option_selections, selection);
            if !wire || selection.value.is_null() {
                continue;
            }
            upsert(&mut self.live_option_selections, selection);
            if launch_permission_id.as_deref() != Some(selection.id.as_str()) {
                upsert(&mut self.meta.option_selections, selection);
            }
        }
    }

    pub(super) fn options_changed_while_live(&self) -> bool {
        if !matches!(self.runtime, Runtime::Live(_)) {
            return false;
        }
        let permission_restart = self.permission_restart_pending();
        if self.meta.provider.caps().options_apply_live {
            return permission_restart;
        }
        let permission = self.permission_descriptor();
        let permission_id = permission.as_ref().map(OptionDescriptor::id);
        let ignore_effort = self.meta.provider.caps().per_turn_effort;
        let model_selections = |selections: &[OptionSelection]| {
            let selections: Vec<_> = selections
                .iter()
                .filter(|selection| Some(selection.id.as_str()) != permission_id)
                .cloned()
                .collect();
            normalized_selections(&selections, ignore_effort)
        };
        permission_restart
            || model_selections(&self.meta.option_selections)
                != model_selections(&self.live_option_selections)
    }

    pub(super) fn fully_idle(&self) -> bool {
        !self.turn_in_flight
            && self.delivery_in_flight.is_none()
            && !self.continuing
            && (self.queue.is_empty()
                || (self.queue_held
                    && self
                        .queue
                        .iter()
                        .all(|message| message.not_before.is_none())))
            && self.background_work() == 0
            && !(self.runs() && self.meta.awaits_wake(true))
    }

    pub(super) fn launch_settings_changed_while_live(&self) -> bool {
        matches!(&self.runtime, Runtime::Live(commands) if commands.configuration_changed())
            || self.model_changed_while_live()
            || self.options_changed_while_live()
            || self.cwd_changed_while_live()
            || self.profile_changed_while_live()
            || self.collaboration_changed_while_live()
    }

    fn collaboration_changed_while_live(&self) -> bool {
        matches!(self.runtime, Runtime::Live(_))
            && self.collaboration_brief != self.live_collaboration_brief
    }

    fn selected_settings(&self) -> LiveSettings {
        LiveSettings {
            model: self.meta.model.clone(),
            option_selections: self.meta.option_selections.clone(),
        }
    }

    fn settings_apply_due(&self) -> bool {
        self.meta.provider.caps().live_settings
            && (self.model_changed_while_live() || self.options_changed_while_live())
            && !self.cwd_changed_while_live()
            && !self.profile_changed_while_live()
            && !self.collaboration_changed_while_live()
            && !self.permission_restart_pending()
            && !matches!(&self.runtime, Runtime::Live(commands) if commands.configuration_changed())
            && self.settings_refused.as_ref() != Some(&self.selected_settings())
    }

    pub(super) fn restart_required(&self) -> bool {
        self.launch_settings_changed_while_live() && !self.settings_apply_due()
    }

    pub(super) fn settle_settings_apply(&mut self, applied: bool) {
        let Some(settings) = self.settings_apply_in_flight.take() else {
            return;
        };
        if applied {
            self.live_model = settings.model;
            self.live_option_selections = settings.option_selections;
        } else {
            self.settings_refused = Some(settings);
        }
    }

    pub(super) fn fail_session_transfer(&mut self) {
        self.meta.resume_cursor = None;
        self.meta.pending_fork = None;
    }

    pub(super) fn needs_history_handoff(&self) -> bool {
        self.meta.moved_from.is_some()
            || (self.meta.session_transfer_from.is_some() && self.meta.resume_cursor.is_none())
            || self.meta.handoff_due
    }

    pub(super) fn profile_changed_while_live(&self) -> bool {
        matches!(self.runtime, Runtime::Live(_))
            && self.meta.pending_relay.is_none()
            && self.live_profile_id != self.meta.profile_id
    }

    pub(super) fn cwd_changed_while_live(&self) -> bool {
        matches!(self.runtime, Runtime::Live(_))
            && self.live_cwd != self.meta.cwd
            && !self.native_move_due()
    }

    fn native_move_due(&self) -> bool {
        matches!(self.runtime, Runtime::Live(_))
            && self.live_cwd != self.meta.cwd
            && self.meta.provider.caps().session_move
            && self.meta.moved_from.is_none()
    }

    pub(super) fn settings_restart_deferred(&self) -> bool {
        self.restart_required()
            && (self.turn_in_flight
                || self.background_task_count > 0
                || self.delivery_in_flight.is_some())
    }

    pub(super) fn between_turns(&self) -> bool {
        !(self.queue_held
            || self.continuing
            || self.turn_in_flight
            || self.delivery_in_flight.is_some()
            || self.settings_apply_in_flight.is_some()
            || matches!(self.runtime, Runtime::Starting { .. })
            || self.standby_ends_turn()
            || self.meta.pending_relay.is_some())
    }

    pub(super) fn next_due(&self, now: SystemTime) -> Option<&QueuedMessage> {
        self.queue.iter().find(|message| {
            !message.space_held && message.not_before.is_none_or(|time| time <= now)
        })
    }

    pub(super) fn next_dispatchable(&self, now: SystemTime) -> Option<&QueuedMessage> {
        if self.queue_held
            || self.continuing
            || self.turn_in_flight
            || self.delivery_in_flight.is_some()
            || self.settings_apply_in_flight.is_some()
            || self.standby_ends_turn()
            || !matches!(self.runtime, Runtime::Live(_))
        {
            return None;
        }
        self.next_due(now)
    }

    pub(super) fn can_ask_side_question(&self) -> bool {
        self.meta.provider.caps().side_questions
            && !self.timeline.turns.is_empty()
            && self.meta.pending_relay.is_none()
            && !self.profile_changed_while_live()
            && !self.needs_history_handoff()
            && !self
                .queue
                .iter()
                .any(|message| message.relay_transcript.is_some())
    }

    pub(super) fn handoff_message(&self, now: SystemTime) -> Option<(u64, String)> {
        if !self.needs_history_handoff()
            || self.cwd_changed_while_live()
            || self.profile_changed_while_live()
        {
            return None;
        }
        self.next_dispatchable(now)
            .map(|message| (message.id, message.text.clone()))
    }

    pub(super) fn turn_options(&self) -> TurnOptions {
        let effort = if self.meta.provider.caps().per_turn_effort {
            effort_selection(&self.meta.option_selections)
        } else {
            None
        };
        TurnOptions {
            effort,
            continues_cut_off: false,
        }
    }

    pub(super) fn restart_to_idle(&mut self) {
        let pending = self.requested_command.take();
        let standby = self.standby.take();
        self.shutdown_to_idle();
        self.standby = standby;
        self.requested_command = pending;
    }

    pub(super) fn shutdown_to_idle(&mut self) {
        self.stop_provider();
        self.mark_dead();
        self.standby = None;
        self.idle_since = None;
    }

    pub(super) fn preparing_turn(&self) -> bool {
        !self.turn_in_flight
            && !self.timeline.turn_running
            && (matches!(self.runtime, Runtime::Starting { .. })
                || self.settings_apply_in_flight.is_some()
                || self.delivery_in_flight.is_some())
    }

    pub(super) fn stop_provider(&self) {
        if let Runtime::Live(commands) = &self.runtime {
            let _ = commands.try_send(SessionCommand::Shutdown);
        }
        self.provider_processes.stop();
        if let Some(standby) = &self.standby {
            standby.stop();
        }
    }

    pub(super) fn stop_continuing(&mut self) {
        if std::mem::take(&mut self.continuing) {
            self.queue_held = !self.queue.is_empty();
        }
    }

    pub(super) fn mark_dead(&mut self) {
        self.stop_continuing();
        self.runtime = Runtime::Idle;
        self.models_waited = 0;
        self.models_lost = None;
        self.delivery_in_flight = None;
        self.settings_apply_in_flight = None;
        self.turn_in_flight = false;
        self.interrupt_requested = false;
        self.interrupt_requested_at = None;
        self.requested_command = None;
        self.side_questions.clear();
        self.background_task_count = 0;
        self.background.clear();
        self.subagent_progress.clear();
        self.open_requests.clear();
        self._pump = None;
    }

    pub(crate) fn can_steer(&self) -> bool {
        matches!(self.runtime, Runtime::Live(_)) && self.meta.provider.caps().supports_steering
    }

    pub(super) fn has_work(&self) -> bool {
        self.turn_in_flight
            || self.delivery_in_flight.is_some()
            || !self.queue.is_empty()
            || self.background_work() > 0
    }

    pub(super) fn queue_stranded(&self) -> bool {
        !self.draft && matches!(self.runtime, Runtime::Idle) && !self.queue.is_empty()
    }

    pub(super) fn is_unfinished(&self) -> bool {
        self.has_work() || matches!(self.runtime, Runtime::Starting { .. })
    }

    pub(super) fn route(&self, steer: bool) -> SendRouting {
        if !self.turn_in_flight {
            SendRouting::Send
        } else if !steer {
            SendRouting::Queue
        } else if self.can_steer() && self.timeline.turn_retry.is_none() {
            SendRouting::Steer
        } else {
            SendRouting::QueueUnsupported
        }
    }

    pub(super) fn steers_now(&self) -> bool {
        self.route(true) == SendRouting::Steer
            && matches!(&self.runtime, Runtime::Live(commands) if commands.input_allowed().is_ok())
    }

    pub(super) fn promotable(&self, message: &QueuedMessage) -> bool {
        message.envelope.steer_when_running
            && self.delivery_in_flight.is_none()
            && message.not_before.is_none()
    }

    pub(super) fn pending_of(&self, message: &QueuedMessage) -> Option<QueuedPending> {
        if message.not_before.is_some() || self.delivery_in_flight == Some(message.id) {
            return None;
        }
        let behind = self.turn_in_flight
            || self
                .queue
                .iter()
                .take_while(|other| other.id != message.id)
                .any(|other| other.not_before.is_none());
        let flagged = message.envelope.steer_when_running;
        let preparing = self.preparing_turn();
        if !behind {
            None
        } else if flagged
            && (preparing || self.turn_in_flight)
            && !self.meta.provider.caps().supports_steering
        {
            Some(QueuedPending::Unsupported)
        } else if flagged && preparing {
            Some(QueuedPending::Joining)
        } else {
            Some(QueuedPending::AfterTurn)
        }
    }

    pub(super) fn take_unsent(&mut self) -> Vec<QueuedMessage> {
        let (unsent, kept) = std::mem::take(&mut self.queue)
            .into_iter()
            .partition(|message| {
                self.delivery_in_flight != Some(message.id)
                    && message.kind == QueuedMessageKind::User
                    && message.origin == MessageOrigin::Human
                    && message.not_before.is_none()
            });
        self.queue = kept;
        unsent
    }

    pub(super) fn take_queued(&mut self, id: u64) -> Option<QueuedMessage> {
        if self.delivery_in_flight == Some(id) {
            return None;
        }
        let index = self.queue.iter().position(|m| m.id == id)?;
        Some(self.queue.remove(index))
    }

    pub(super) fn move_queued(&mut self, id: u64, before: Option<u64>) {
        if before == Some(id) {
            return;
        }
        let Some(from) = self.queue.iter().position(|m| m.id == id) else {
            return;
        };
        let message = self.queue.remove(from);
        let to = before
            .and_then(|before| self.queue.iter().position(|m| m.id == before))
            .unwrap_or(self.queue.len());
        self.queue.insert(to, message);
    }

    pub(super) fn steer_now(
        &mut self,
        request_id: String,
        text: String,
        attachments: Vec<Attachment>,
    ) -> Result<(), ()> {
        let Runtime::Live(commands) = &self.runtime else {
            return Err(());
        };
        if callback_class(&text) != CallbackClass::Watch {
            self.turn_woken_by_control = false;
        }
        commands
            .try_send(SessionCommand::Steer {
                request_id,
                text,
                attachments,
            })
            .map_err(|_| ())
    }

    pub(super) fn push_queued(&mut self, text: String, attachments: Vec<Attachment>) -> u64 {
        self.push_queued_raw(
            MessageOrigin::Human,
            text,
            attachments,
            QueuedMessageKind::User,
        )
    }

    pub(super) fn requeue_steer(&mut self, steer: PendingSteer) {
        let mut message = self.new_message(
            steer.origin.unwrap_or(MessageOrigin::Human),
            steer.text,
            steer.attachments,
            steer.kind,
        );
        message.author = steer.author;
        message.space = steer.space;
        message.reach = steer.reach;
        message.reports = steer.reports;
        message.delivery_key = steer.delivery_key;
        message.envelope = steer.envelope;
        self.enqueue(message);
    }

    pub(super) fn push_scheduled(
        &mut self,
        text: String,
        attachments: Vec<Attachment>,
        not_before: SystemTime,
    ) -> u64 {
        let id = self.push_queued(text, attachments);
        self.queue.last_mut().unwrap().not_before = Some(not_before);
        id
    }

    pub(super) fn has_in_flight_work(&self) -> bool {
        self.preparing_worktree
            || self.continuing
            || matches!(self.runtime, Runtime::Starting { .. })
            || self.turn_in_flight
            || self.delivery_in_flight.is_some()
            || (!self.queue_held && self.hand_over_waits())
            || self.waits_for_standby()
    }

    pub(super) fn has_live_run(&self) -> bool {
        self.has_in_flight_work() || self.timeline.turn_running
    }

    pub(super) fn park_pending_relay(&mut self, source: PendingRelay) -> bool {
        if has_meaningful_history(&self.timeline) {
            self.meta.pending_relay = Some(source);
            self.meta.cut_off = None;
            false
        } else {
            self.resume_cursor_for_fresh_provider();
            true
        }
    }

    fn window_change(&self, default_window: Option<u64>) -> Option<u64> {
        let win =
            |s: &[OptionSelection]| agent::context_window::selected(&[], s).or(default_window);
        matches!(self.runtime, Runtime::Live(_))
            .then(|| win(&self.meta.option_selections))
            .filter(|s| *s != win(&self.live_option_selections))
            .flatten()
    }

    fn stamp_last(&mut self, default_window: Option<u64>) -> Option<&mut QueuedMessage> {
        let selected = self.window_change(default_window);
        let m = self.queue.last_mut()?;
        if selected.is_some() {
            m.context_window_changed = selected;
        }
        Some(m)
    }

    pub(super) fn came_due(
        &mut self,
        message: QueuedMessage,
        default_window: Option<u64>,
    ) -> QueuedMessage {
        let due = message.not_before.and_then(unix_secs);
        QueuedMessage {
            not_before: None,
            options: self.turn_options(),
            context_window_changed: self.window_change(default_window),
            kept_settings: false,
            relay_transcript: None,
            missed_work: None,
            behind_turn: self.turn_in_flight,
            envelope: Envelope {
                due,
                ..message.envelope
            },
            ..message
        }
    }

    pub(super) fn seal_last(&mut self, envelope: Envelope) {
        if let Some(message) = self.queue.last_mut() {
            message.envelope = envelope;
        }
    }

    pub(super) fn host_message(
        &mut self,
        origin: MessageOrigin,
        text: String,
        kind: QueuedMessageKind,
        cx: &HostCx,
    ) -> QueuedMessage {
        let mut message = self.new_message(origin, text, Vec::new(), kind);
        message.author = cx.author.clone();
        message.space = cx.space.clone();
        message.reach = cx.reach.clone();
        message.delivery_key = cx.delivery_key.clone();
        message.envelope = Envelope::from_host(cx);
        message
    }

    pub(super) fn enqueue(&mut self, message: QueuedMessage) {
        self.idle_since = None;
        self.queue.push(message);
    }

    pub(super) fn stamped(
        &mut self,
        text: String,
        attachments: Vec<Attachment>,
        default_window: Option<u64>,
        cx: &HostCx,
    ) -> QueuedMessage {
        let origin = cx.origin.unwrap_or(MessageOrigin::Human);
        let mut message = self.new_message(origin, text, attachments, QueuedMessageKind::User);
        message.context_window_changed = self.window_change(default_window);
        message.delivery_key = cx.delivery_key.clone();
        message.author = cx.author.clone();
        message.space = cx.space.clone();
        message.reach = cx.reach.clone();
        message
    }

    pub(super) fn stamp_queued(&mut self, default_window: Option<u64>, cx: &HostCx) {
        if let Some(m) = self.stamp_last(default_window) {
            m.delivery_key = cx.delivery_key.clone();
            m.author = cx.author.clone();
            m.space = cx.space.clone();
            m.reach = cx.reach.clone();
            m.origin = cx.origin.unwrap_or(m.origin);
        }
    }

    pub(super) fn stamp_origin(
        &mut self,
        default_window: Option<u64>,
        origin: MessageOrigin,
        cx: &HostCx,
    ) {
        if let Some(m) = self.stamp_last(default_window) {
            m.origin = origin;
            if cx.space.is_some() {
                m.space = cx.space.clone();
            }
            if cx.reach.is_some() {
                m.reach = cx.reach.clone();
            }
        }
    }

    pub(super) fn push_or_merge_orchestrate_callback(
        &mut self,
        text: String,
        space: Option<&str>,
        reach: Option<&Reach>,
    ) -> u64 {
        self.idle_since = None;
        let delivery_in_flight = self.delivery_in_flight;
        let class = callback_class(&text);
        if let Some(pending) = self.queue.iter_mut().find(|message| {
            message.kind == QueuedMessageKind::OrchestrateCallback
                && Some(message.id) != delivery_in_flight
                && callback_class(&message.text) == class
                && (class != CallbackClass::Terminal || message.space.as_deref() == space)
                && message.reach.as_ref() == reach
        }) {
            pending.text.push_str("\n\n");
            pending.text.push_str(&text);
            return pending.id;
        }
        self.push_queued_raw(
            MessageOrigin::Agent,
            text,
            Vec::new(),
            QueuedMessageKind::OrchestrateCallback,
        )
    }

    pub(super) fn push_server_message(&mut self, text: String, kind: QueuedMessageKind) -> u64 {
        self.push_queued_raw(MessageOrigin::Server, text, Vec::new(), kind)
    }

    fn push_queued_raw(
        &mut self,
        origin: MessageOrigin,
        text: String,
        attachments: Vec<Attachment>,
        kind: QueuedMessageKind,
    ) -> u64 {
        let message = self.new_message(origin, text, attachments, kind);
        let id = message.id;
        self.queue.push(message);
        id
    }

    pub(super) fn new_message(
        &mut self,
        origin: MessageOrigin,
        text: String,
        attachments: Vec<Attachment>,
        kind: QueuedMessageKind,
    ) -> QueuedMessage {
        self.idle_since = None;
        let id = self.next_queue_id;
        self.next_queue_id += 1;
        QueuedMessage {
            delivery_key: None,
            author: None,
            space: None,
            reach: None,
            space_held: false,
            origin,
            id,
            text,
            relay_transcript: None,
            missed_work: None,
            attachments,
            not_before: None,
            options: self.turn_options(),
            context_window_changed: None,
            kept_settings: false,
            reports: Vec::new(),
            kind,
            envelope: Envelope::default(),
            behind_turn: self.turn_in_flight,
        }
    }

    pub(super) fn takes_on_work(&mut self) {
        self.hand_over = None;
        self.executor_at_work = self.role() == agent::DualRole::Executor;
    }

    pub(super) fn turn_began(&mut self) {
        self.turn_in_flight = true;
        self.prompt_suggestion = None;
        if std::mem::take(&mut self.continuing) {
            self.takes_on_work();
        }
        self.idle_since = None;
        let delivering = self.delivery_in_flight;
        for message in &mut self.queue {
            if Some(message.id) != delivering {
                message.behind_turn = true;
            }
        }
    }

    pub(super) fn dispatch_next_pending(&mut self, now: SystemTime) -> Result<bool, ()> {
        let Some(send) = self.next_dispatchable(now).cloned() else {
            return Ok(false);
        };
        let Runtime::Live(commands) = &self.runtime else {
            return Ok(false);
        };
        if self.settings_apply_due() {
            let settings = self.selected_settings();
            commands
                .try_send(SessionCommand::ApplySettings {
                    model: settings.model.clone(),
                    option_selections: settings.option_selections.clone(),
                })
                .map_err(|_| ())?;
            self.settings_apply_in_flight = Some(settings);
            return Ok(false);
        }
        if self.native_move_due() {
            commands
                .try_send(SessionCommand::MoveTo {
                    cwd: self.meta.cwd.clone(),
                })
                .map_err(|_| ())?;
            self.live_cwd = self.meta.cwd.clone();
        }
        let text = send.wire_text(self);
        commands
            .try_send(SessionCommand::SendTurn {
                delivery_id: send.id,
                text,
                options: Some(send.options),
                attachments: send.attachments,
            })
            .map_err(|_| ())?;
        let kept_settings = self.restart_required();
        if let Some(message) = self.queue.iter_mut().find(|message| message.id == send.id) {
            message.kept_settings = kept_settings;
        }
        self.idle_since = None;
        self.delivery_in_flight = Some(send.id);
        self.turn_space = match send.origin {
            MessageOrigin::Human => send.space,
            MessageOrigin::Agent | MessageOrigin::Server => send.space.or(self.turn_space.take()),
        };
        self.enter_reach(send.reach);
        Ok(true)
    }

    pub(super) fn accept_turn_delivery(&mut self, delivery_id: u64) -> Option<QueuedMessage> {
        if self.delivery_in_flight != Some(delivery_id) {
            return None;
        }
        let position = self
            .queue
            .iter()
            .position(|message| message.id == delivery_id)?;
        self.delivery_in_flight = None;
        let message = self.queue.remove(position);
        self.turn_began();
        self.takes_on_work();
        self.turn_woken_by_control = message.kind == QueuedMessageKind::OrchestrateCallback
            && callback_class(&message.text) == CallbackClass::Watch;
        Some(message)
    }

    pub(super) fn holds_draft_text(&self) -> bool {
        self.draft
            && self
                .meta
                .draft_text
                .as_ref()
                .is_some_and(|text| !text.is_empty())
    }

    pub(super) fn is_starting_generation(&self, generation: u64) -> bool {
        matches!(
            self.runtime,
            Runtime::Starting {
                generation: current
            } if current == generation
        )
    }
}

pub(super) fn conversation_destination(active: &ActiveSession) -> ConversationDestination {
    if active.draft
        && let Some(project_id) = active.meta.project_id.clone()
    {
        ConversationDestination::ProjectDraft(project_id)
    } else {
        ConversationDestination::Thread(active.meta.id.clone())
    }
}
