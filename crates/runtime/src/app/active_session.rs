use super::*;

#[derive(Debug, Clone, PartialEq)]
pub struct QueuedMessage {
    pub id: u64,
    pub(super) delivery_key: Option<String>,
    pub author: Option<Author>,
    pub(super) space: Option<String>,
    pub(super) space_held: bool,
    pub origin: MessageOrigin,
    pub text: String,
    pub(super) relay_transcript: Option<String>,
    pub attachments: Vec<Attachment>,
    pub not_before: Option<SystemTime>,
    pub(super) options: TurnOptions,
    pub(super) context_window_changed: Option<u64>,
    pub(super) kept_settings: bool,
    pub(super) reports: Vec<ReportHandover>,
    pub(super) kind: QueuedMessageKind,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReportHandover {
    pub(super) child: String,
    pub(super) text: String,
    pub(super) remote: Option<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum QueuedMessageKind {
    User,
    OrchestrateCallback,
    PullRequestWake {
        key: tcode_core::pull_request::PullRequestKey,
        id: String,
    },
}

impl QueuedMessage {
    pub(super) fn wire_text(&self, provider_commands: &[ProviderCommand]) -> String {
        let text = if let Some(transcript) = &self.relay_transcript {
            assemble_relay_prompt(transcript, &self.text)
        } else {
            self.text.clone()
        };
        native_skill_invocation(text, provider_commands)
    }
}

pub(super) fn native_skill_invocation(
    text: String,
    provider_commands: &[ProviderCommand],
) -> String {
    let Some(rest) = text.strip_prefix('$') else {
        return text;
    };
    let name_len = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let name = &rest[..name_len];
    let listed = |kind: ProviderCommandKind| {
        provider_commands
            .iter()
            .any(|command| command.kind == kind && command.name == name)
    };
    if name.is_empty()
        || !listed(ProviderCommandKind::Skill)
        || !listed(ProviderCommandKind::Command)
    {
        return text;
    }
    format!("/{rest}")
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

pub(super) enum Runtime {
    Idle,
    Starting { generation: u64 },
    Live(ProviderCommands),
}

pub struct ActiveSession {
    pub meta: SessionMeta,
    pub timeline: Timeline,
    pub git_branch: Option<String>,
    pub branches: Vec<String>,
    pub draft: bool,
    pub(super) draft_device_id: Option<String>,
    pub(super) pending_relay: Option<PendingRelay>,
    pub(super) runtime: Runtime,
    pub(super) provider_processes: agent::SessionProcesses,
    pub(super) queue_held: bool,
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
    pub(super) turn_policy: Option<tcode_protocol::SpacePolicy>,
    pub(super) turn_in_flight: bool,
    pub(super) turn_woken_by_control: bool,
    pub(super) interrupt_requested: bool,
    pub(super) interrupt_requested_at: Option<u64>,
    pub(super) requested_command: Option<SessionCommand>,
    pub(super) background_task_count: usize,
    pub(super) background: super::background::BackgroundWork,
    pub(super) mcp_servers_attached: bool,
    pub(super) idle_since: Option<Instant>,
    pub(super) provider_commands: Vec<ProviderCommand>,
    pub(super) provider_options: Vec<OptionDescriptor>,
    pub terminal_workspace: TerminalWorkspace,
    pub(super) _pump: Option<HostTask<()>>,
}

fn is_control_callback(text: &str) -> bool {
    text.starts_with(tcode_core::notice::CONTROL_CALLBACK_PREFIX)
}

#[derive(Debug, Clone)]
pub(super) struct PendingSteer {
    pub(super) request_id: String,
    pub(super) text: String,
    pub(super) attachments: Vec<Attachment>,
    pub(super) author: Option<Author>,
    pub(super) space: Option<String>,
    pub(super) origin: Option<MessageOrigin>,
    pub(super) reports: Vec<ReportHandover>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct LiveSettings {
    pub(super) model: Option<String>,
    pub(super) option_selections: Vec<OptionSelection>,
}

#[derive(Debug, Clone)]
pub(super) struct PendingRelay {
    pub(super) from_provider: ProviderKind,
    pub(super) from_model: Option<String>,
    pub(super) from_profile: Option<String>,
    pub(super) from_acp_agent: Option<String>,
    pub(super) from_options: Vec<OptionSelection>,
}

impl ActiveSession {
    pub(super) fn new(
        meta: SessionMeta,
        draft: bool,
        provider_commands: Vec<ProviderCommand>,
    ) -> Self {
        let live_cwd = meta.cwd.clone();
        let live_profile_id = meta.profile_id.clone();
        Self {
            meta,
            timeline: Timeline::default(),
            git_branch: None,
            branches: Vec::new(),
            draft,
            draft_device_id: None,
            pending_relay: None,
            runtime: Runtime::Idle,
            provider_processes: agent::SessionProcesses::default(),
            queue_held: false,
            live_model: None,
            live_cwd,
            live_profile_id,
            live_option_selections: Vec::new(),
            collaboration_brief: None,
            live_collaboration_brief: None,
            confirmed_option_selections: Vec::new(),
            confirmed_model: None,
            settings_apply_in_flight: None,
            settings_refused: None,
            draft_workspace: WorkspaceMode::LocalCheckout,
            preparing_worktree: false,
            queue: Vec::new(),
            next_queue_id: 0,
            delivery_in_flight: None,
            pending_steers: Vec::new(),
            turn_space: None,
            turn_policy: None,
            turn_in_flight: false,
            turn_woken_by_control: false,
            interrupt_requested: false,
            interrupt_requested_at: None,
            requested_command: None,
            background_task_count: 0,
            background: Default::default(),
            mcp_servers_attached: true,
            idle_since: None,
            provider_commands,
            provider_options: Vec::new(),
            terminal_workspace: TerminalWorkspace::default(),
            _pump: None,
        }
    }

    pub(super) fn resume_cursor_for_fresh_provider(&mut self) {
        self.shutdown_to_idle();
        self.meta.resume_cursor = None;
        self.meta.pending_fork = None;
        self.meta.session_transfer_from = None;
        self.pending_relay = None;
    }

    pub(super) fn model_changed_while_live(&self) -> bool {
        matches!(self.runtime, Runtime::Live(_)) && self.meta.model != self.live_model
    }

    pub(super) fn permission_descriptor(&self) -> Option<OptionDescriptor> {
        let Some(descriptor) = permission_control(self.meta.provider) else {
            return self
                .provider_options
                .iter()
                .find(|option| {
                    matches!(
                        option,
                        OptionDescriptor::Select {
                            role: agent::OptionRole::Permission,
                            ..
                        } | OptionDescriptor::Boolean {
                            role: agent::OptionRole::Permission,
                            ..
                        }
                    )
                })
                .cloned();
        };
        let id = match &descriptor {
            OptionDescriptor::Select { id, .. } | OptionDescriptor::Boolean { id, .. } => id,
        };
        self.provider_options
            .iter()
            .find(|option| match option {
                OptionDescriptor::Select { id: option_id, .. }
                | OptionDescriptor::Boolean { id: option_id, .. } => option_id == id,
            })
            .cloned()
            .or(Some(descriptor))
    }

    fn permission_restart_pending(&self) -> bool {
        if !matches!(self.runtime, Runtime::Live(_)) {
            return false;
        }
        let permission = self.permission_descriptor();
        let permission_id = permission.as_ref().map(|descriptor| match descriptor {
            OptionDescriptor::Select { id, .. } | OptionDescriptor::Boolean { id, .. } => {
                id.as_str()
            }
        });
        permission.as_ref().is_some_and(|descriptor| {
            let default = descriptor.default_value();
            let value = |selections: &[OptionSelection]| {
                selections
                    .iter()
                    .find(|selection| Some(selection.id.as_str()) == permission_id)
                    .map(|selection| selection.value.clone())
                    .or_else(|| default.clone())
            };
            descriptor.requires_restart(
                value(&self.live_option_selections).as_ref(),
                value(&self.meta.option_selections).as_ref(),
            )
        })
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
        let permission_id = permission.as_ref().map(|descriptor| match descriptor {
            OptionDescriptor::Select { id, .. } | OptionDescriptor::Boolean { id, .. } => {
                id.as_str()
            }
        });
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
            && (self.queue.is_empty() || self.queue_held)
            && self.background_task_count == 0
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

    pub(super) fn session_transfer_failed(&self) -> bool {
        self.meta.session_transfer_from.is_some() && self.meta.resume_cursor.is_none()
    }

    fn profile_changed_while_live(&self) -> bool {
        matches!(self.runtime, Runtime::Live(_))
            && self.pending_relay.is_none()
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

    fn next_dispatchable(&self, now: SystemTime) -> Option<&QueuedMessage> {
        if self.queue_held
            || self.turn_in_flight
            || self.delivery_in_flight.is_some()
            || self.settings_apply_in_flight.is_some()
            || !matches!(self.runtime, Runtime::Live(_))
        {
            return None;
        }
        self.queue.iter().find(|message| {
            !message.space_held && message.not_before.is_none_or(|time| time <= now)
        })
    }

    pub(super) fn handoff_message(&self, now: SystemTime) -> Option<(u64, String)> {
        if (self.meta.moved_from.is_none()
            && !self.session_transfer_failed()
            && !self.meta.handoff_due)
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
        TurnOptions { effort }
    }

    pub(super) fn restart_to_idle(&mut self) {
        let pending = self.requested_command.take();
        self.shutdown_to_idle();
        self.requested_command = pending;
    }

    pub(super) fn shutdown_to_idle(&mut self) {
        self.stop_provider();
        self.runtime = Runtime::Idle;
        self.delivery_in_flight = None;
        self.settings_apply_in_flight = None;
        self.turn_in_flight = false;
        self.interrupt_requested = false;
        self.interrupt_requested_at = None;
        self.requested_command = None;
        self.background_task_count = 0;
        self.background.clear();
        self.idle_since = None;
        self._pump = None;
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
    }

    pub(super) fn mark_dead(&mut self) {
        self.runtime = Runtime::Idle;
        self.delivery_in_flight = None;
        self.settings_apply_in_flight = None;
        self.turn_in_flight = false;
        self.interrupt_requested = false;
        self.interrupt_requested_at = None;
        self.requested_command = None;
        self.background_task_count = 0;
        self.background.clear();
        self._pump = None;
    }

    pub(crate) fn can_steer(&self) -> bool {
        matches!(self.runtime, Runtime::Live(_)) && self.meta.provider.caps().supports_steering
    }

    pub(super) fn has_work(&self) -> bool {
        self.turn_in_flight
            || self.delivery_in_flight.is_some()
            || !self.queue.is_empty()
            || self.background_task_count > 0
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
        if !is_control_callback(&text) {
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
        self.idle_since = None;
        let id = self.next_queue_id;
        self.next_queue_id += 1;
        let options = self.turn_options();
        self.queue.push(QueuedMessage {
            delivery_key: None,
            author: None,
            space: None,
            space_held: false,
            origin: MessageOrigin::Human,
            id,
            text,
            relay_transcript: None,
            attachments,
            not_before: None,
            options,
            context_window_changed: None,
            kept_settings: false,
            reports: Vec::new(),
            kind: QueuedMessageKind::User,
        });
        id
    }

    pub(super) fn requeue_steer(&mut self, steer: PendingSteer) {
        self.push_queued(steer.text, steer.attachments);
        if let Some(message) = self.queue.last_mut() {
            message.author = steer.author;
            message.space = steer.space;
            message.origin = steer.origin.unwrap_or(MessageOrigin::Human);
            message.reports = steer.reports;
        }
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

    pub(super) fn push_or_merge_orchestrate_callback(&mut self, text: String) -> u64 {
        self.idle_since = None;
        let delivery_in_flight = self.delivery_in_flight;
        let control = is_control_callback;
        if let Some(pending) = self.queue.iter_mut().find(|message| {
            message.kind == QueuedMessageKind::OrchestrateCallback
                && Some(message.id) != delivery_in_flight
                && control(&message.text) == control(&text)
        }) {
            pending.text.push_str("\n\n");
            pending.text.push_str(&text);
            return pending.id;
        }
        let id = self.next_queue_id;
        self.next_queue_id += 1;
        let options = self.turn_options();
        self.queue.push(QueuedMessage {
            delivery_key: None,
            author: None,
            space: None,
            space_held: false,
            origin: MessageOrigin::Agent,
            id,
            text,
            relay_transcript: None,
            attachments: Vec::new(),
            not_before: None,
            options,
            context_window_changed: None,
            kept_settings: false,
            reports: Vec::new(),
            kind: QueuedMessageKind::OrchestrateCallback,
        });
        id
    }

    pub(super) fn push_server_message(&mut self, text: String, kind: QueuedMessageKind) -> u64 {
        self.idle_since = None;
        let id = self.next_queue_id;
        self.next_queue_id += 1;
        let options = self.turn_options();
        self.queue.push(QueuedMessage {
            delivery_key: None,
            author: None,
            space: None,
            space_held: false,
            origin: MessageOrigin::Server,
            id,
            text,
            relay_transcript: None,
            attachments: Vec::new(),
            not_before: None,
            options,
            context_window_changed: None,
            kept_settings: false,
            reports: Vec::new(),
            kind,
        });
        id
    }

    pub(super) fn stamp_context_window_change(&mut self, default_window: Option<u64>) {
        if !matches!(self.runtime, Runtime::Live(_)) {
            return;
        }
        let window = |selections: &[OptionSelection]| {
            agent::context_window::selected(&[], selections).or(default_window)
        };
        let selected = window(&self.meta.option_selections);
        if selected != window(&self.live_option_selections)
            && let Some(message) = self.queue.last_mut()
        {
            message.context_window_changed = selected;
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
        let text = send.wire_text(&self.provider_commands);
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
        self.turn_in_flight = true;
        self.idle_since = None;
        let message = self.queue.remove(position);
        self.turn_woken_by_control = message.kind == QueuedMessageKind::OrchestrateCallback
            && is_control_callback(&message.text);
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
