use super::*;
use tcode_core::settings::SettingsPatch;
use tcode_core::thread_sort::ThreadSection;

impl AppState {
    pub(super) fn checkout_blocked(active: &ActiveSession) -> bool {
        active.turn_in_flight
    }

    pub(super) fn conversation_read_only(meta: &SessionMeta) -> bool {
        meta.native_subagent.is_some()
    }

    pub(super) fn queued_message_editable(active: &ActiveSession, id: u64) -> bool {
        active.delivery_in_flight != Some(id)
            && !active.queue.iter().any(|message| {
                message.id == id
                    && matches!(
                        message.kind,
                        super::active_session::QueuedMessageKind::PullRequestWake { .. }
                    )
            })
    }

    pub(crate) fn load_message_target(
        &mut self,
        command: &tcode_protocol::Command,
        cx: &mut HostCx,
    ) {
        if !command.carries_message() || self.store_failed || self.suspending() {
            return;
        }
        if let Some(id) = command.session_id()
            && self.resident(id).is_none()
            && let Some(meta) = self.find_meta(id)
        {
            self.load_background_session(meta, cx);
        }
    }

    pub(crate) fn validate_command_target(
        &self,
        command: &tcode_protocol::Command,
    ) -> Result<(), tcode_protocol::ProtocolError> {
        use tcode_protocol::Command;
        let error = |code: &str, message: &str| tcode_protocol::ProtocolError::new(code, message);
        let unknown_session = || {
            error(
                tcode_protocol::ProtocolError::UNKNOWN_SESSION,
                "This thread is no longer available on the host.",
            )
        };
        let unknown_project = || error("unknown_project", "This project is no longer available.");
        let unknown_profile = || {
            error(
                "unknown_profile",
                "This provider profile is no longer available.",
            )
        };
        let unknown_terminal =
            || error("unknown_terminal", "This terminal is no longer available.");
        macro_rules! bail_if {
            ($cond:expr, $err:expr) => {
                if $cond {
                    return Err($err);
                }
            };
            ($cond:expr, $code:expr, $msg:expr) => {
                if $cond {
                    return Err(error($code, $msg));
                }
            };
        }
        macro_rules! meta_only {
            ($cmd:expr; $($v:ident)*) => {
                matches!($cmd, $(Command::$v { .. })|*)
            };
        }
        if let Some(refused) = self.move_refusal(command) {
            return Err(refused);
        }
        bail_if!(
            matches!(command, Command::ScheduleTurn {
                due: tcode_protocol::TurnDue::AtUnixSecs(secs),
                ..
            } if UNIX_EPOCH.checked_add(Duration::from_secs(*secs)).is_none()),
            "invalid_due",
            "This time is later than this machine can hold."
        );
        self.validate_plugin_command(command)?;
        if let Command::RegenerateSessionTitle { session_id } = command
            && let Some(thread) = self.sessions.iter().find(|meta| &meta.id == session_id)
        {
            let title = self.title_session_meta(thread, None);
            provider_execution::resolve_selection(
                &self.settings,
                title.provider,
                title.profile_id.as_deref(),
                title.acp_agent_id.as_deref(),
            )?;
        }
        if let Command::PatchSettings { patch } = command {
            if let SettingsPatch::ProjectSettlement { project_id, .. }
            | SettingsPatch::ProjectMergeMethod { project_id, .. } = patch
            {
                bail_if!(
                    !self.projects.iter().any(|p| &p.id == project_id),
                    unknown_project()
                );
            }
            self.settings
                .clone()
                .apply(patch.clone())
                .map_err(|message| error("invalid_settings", message))?;
        }
        let host_kind = match command {
            Command::SetHostToken { host, .. } | Command::VerifyHostToken { host, .. } => {
                let kind = self.settings.source_control.kind(host).ok_or_else(|| {
                    error(
                        "unknown_host_kind",
                        "Choose what kind of host this is before giving it a token.",
                    )
                })?;
                Some((host, kind))
            }
            Command::PatchSettings {
                patch: SettingsPatch::SourceControlHost { host, kind, .. },
            } => Some((host, *kind)),
            _ => None,
        };
        if let Some((host, kind)) = host_kind
            && kind.authority(host).ok() != Some(host.trim().to_ascii_lowercase())
        {
            return Err(error("invalid_host", &kind.rule()));
        }
        macro_rules! guard_rules {
            ($cmd:expr; $($pat:pat $(if $cond:expr)? => $err:expr;)*) => {
                $(if matches!($cmd, $pat $(if $cond)?) { return Err($err); })*
            };
        }
        guard_rules! {
            command;
            Command::DeleteProfile { profile_id } if Settings::is_builtin_profile_id(profile_id) =>
                error("builtin_profile", "Built-in provider profiles cannot be deleted.");
            Command::CreateAccountProfile { provider, .. } if !provider.caps().account_login =>
                error("no_account_login", "This provider has no account to sign in to.");
            Command::CreateAccountProfile { provider, .. } if provider.harness().config_dir_env.is_none() =>
                error("one_account", "This provider keeps one account for every profile.");
            Command::TerminalInput { terminal_id, .. } | Command::ClearTerminal { terminal_id } | Command::ResizeTerminal { terminal_id, .. }
                if self.terminal_handle(*terminal_id).is_none() => unknown_terminal();
            Command::CancelAgent { session_id } if !self.sessions.iter().any(|m| &m.id == session_id && m.is_dispatched()) =>
                error("not_an_agent", "This thread is not an agent dispatched by another thread.");
            Command::ControlRemoteChild { session_id, machine, thread_id, .. }
                if !self.find_meta(session_id).is_some_and(|m| m.remote_children.iter().any(|c| &c.machine == machine && &c.thread_id == thread_id)) =>
                error("not_a_remote_child", "This thread did not start that thread on that machine.");
            Command::ToggleProjectCollapsed { project_id } | Command::MoveSession { project_id, .. }
                | Command::SetProjectIcon { project_id, .. } | Command::SetProjectRoot { project_id, .. }
                | Command::DeleteProject { project_id } if !self.projects.iter().any(|p| &p.id == project_id) => unknown_project();
            Command::CreateThirdPartyProfile { provider, .. } if !provider.harness().endpoint.is_some_and(|e| e.profiles) =>
                error("no_endpoint_profiles", "This provider has no endpoint profiles.");
            Command::SetProfileSecret { profile_id, .. } if !self.settings.owns_secrets(profile_id) => unknown_profile();
            Command::UpdateProfileSettings { profile_id, .. } | Command::DeleteProfile { profile_id }
                | Command::StartProviderLogin { profile_id } | Command::SubmitProviderLoginCode { profile_id, .. }
                | Command::CancelProviderLogin { profile_id } | Command::LogoutProvider { profile_id }
                | Command::RedeemUsageReset { profile_id }
                if self.settings.resolved_profile(profile_id).is_none() => unknown_profile();
            Command::RedeemUsageReset { profile_id } if self.providers.usage_checking.contains(profile_id) =>
                error("usage_busy", "This account's usage is being read or a reset is being redeemed.");
            Command::InstallAcpAgent { id } if self.acp_installing.contains_key(id) =>
                error("acp_installing", "This agent is already being installed.");
            Command::InstallAcpAgent { id } if !self.acp_marketplace().iter().any(|agent| &agent.id == id) =>
                error("unknown_acp_agent", "This agent is not in the registry.");
            Command::UpdateAcpAgent { id, .. } | Command::RefreshAcpCatalog { id } | Command::SetActiveAcpAgent { id, .. }
                if !self.settings.acp_agents.contains_key(id) => error("unknown_acp_agent", "This agent is not installed.");
            Command::SetActiveAcpAgent { session_id, id, .. }
                if self.settings.acp_agents.get(id).is_some_and(|a| !a.offered_for_new_sessions())
                    && self.resident(session_id).is_none_or(|s| s.meta.acp_agent_id.as_deref() != Some(id.as_str())) =>
                error("native_acp_agent", "This agent duplicates a native provider; use that provider for new sessions.");
            Command::SetActiveCollaboration { collaboration_id, .. } if self.settings.collaboration(collaboration_id).is_none() =>
                error("unknown_collaboration", "That collaboration is no longer there.");
        }
        if let Command::MergeWorktree { session_id } = command {
            return match self.find_meta(session_id) {
                None => Err(unknown_session()),
                Some(meta) if meta.worktree.is_none() => Err(error(
                    "no_worktree",
                    "This thread has no worktree to merge.",
                )),
                Some(_) => Ok(()),
            };
        }
        let Some(session_id) = command.session_id() else {
            return Ok(());
        };
        bail_if!(
            matches!(
                command,
                Command::SettleSession { .. }
                    | Command::UnsettleSession { .. }
                    | Command::PinSession { .. }
                    | Command::UnpinSession { .. }
                    | Command::ReorderPinned { .. }
            ) && self
                .find_meta(session_id)
                .is_some_and(|m| m.archived_at.is_some()),
            "archived_session",
            "Unarchive this thread before changing its lifecycle."
        );
        if let Command::PinSession {
            order_key: Some(order_key),
            ..
        }
        | Command::ReorderPinned { order_key, .. } = command
        {
            bail_if!(
                order_key.is_empty(),
                "invalid_order_key",
                "An order key cannot be empty."
            );
        }
        bail_if!(
            matches!(command, Command::ReorderPinned { .. })
                && self.find_meta(session_id).is_some_and(|m| {
                    tcode_core::thread_sort::thread_section(&m) != ThreadSection::Pinned
                }),
            "not_pinned",
            "This thread is not pinned."
        );
        bail_if!(
            matches!(command, Command::SettleSession { .. }) && self.settle_thread_busy(session_id),
            "thread_busy",
            "Wait for this thread to finish before settling."
        );
        bail_if!(
            matches!(command, Command::ArchiveSession { .. }) && self.turn_running_for(session_id),
            "thread_busy",
            "Wait for this thread to finish before archiving."
        );
        if meta_only! {
            command;
            SettleChildren SettleSession CancelAgent ControlRemoteChild UnsettleSession
            SetAutoSettle PinSession UnpinSession ReorderPinned ArchiveSession UnarchiveSession
            RenameSession RegenerateSessionTitle CancelTitleGeneration DeleteSession
            MarkSessionUnread MarkSessionRead ForkThread MoveSession WatchPullRequest
            SetPullRequestWatchesPaused RunPullRequestAction StopStackRebase
            EditPullRequestReviewDraft SetFollowUp SetParked DismissSettleSuggestion
            RevokeSelfSettle StopWatchingThreads
        } {
            return if self.sessions.iter().any(|m| m.id == session_id)
                || self.resident(session_id).is_some()
            {
                Ok(())
            } else {
                Err(unknown_session())
            };
        }
        let active = self.resident(session_id).ok_or_else(unknown_session)?;
        if matches!(
            command,
            Command::SendTurn { .. }
                | Command::ScheduleTurn { .. }
                | Command::ConfirmRelayAndSend { .. }
                | Command::Steer { .. }
                | Command::SteerQueued { .. }
                | Command::RetryTurn { .. }
                | Command::CompactContext { .. }
                | Command::AskSideQuestion { .. }
        ) || matches!(command, Command::SetGoal { objective, status, .. }
            if objective.is_some() || *status == Some(agent::GoalStatus::Active))
        {
            let (provider, profile_id, acp_agent_id) = match command {
                Command::SendTurn { .. }
                | Command::ScheduleTurn { .. }
                | Command::ConfirmRelayAndSend { .. } => self.answering_account(active),
                _ => (
                    active.meta.provider,
                    active.meta.profile_id.clone(),
                    active.meta.acp_agent_id.clone(),
                ),
            };
            provider_execution::resolve_selection(
                &self.settings,
                provider,
                profile_id.as_deref(),
                acp_agent_id.as_deref(),
            )?;
            if matches!(command, Command::RetryTurn { .. })
                && let Runtime::Live(commands) = &active.runtime
            {
                commands.input_allowed()?;
            }
        }
        guard_rules! {
            command;
            Command::SetDraftWorkspace { .. } if !active.draft => error("not_a_draft", "Only a draft can change workspace.");
            Command::CheckoutBranch { .. } if Self::checkout_blocked(active) => error("turn_running", "Wait for the running turn before changing branches.");
            Command::CaptureTerminalSelection { selection: None, .. } => error("no_selection", "Select terminal text first.");
            Command::NewTerminal { .. } | Command::SplitTerminal { .. } if self.terminal_limit_reached(session_id) =>
                error("terminal_limit", "This thread has reached its terminal limit.");
            Command::SplitTerminal { .. } if !self.terminal_split_available(session_id) =>
                error("terminal_split_unavailable", "There is no terminal available to split.");
            Command::RewindTurn { turn, steer, checkpoint_id, mode, .. }
                | Command::PreviewRewind { turn, steer, checkpoint_id, mode, .. }
                if self.rewind_checkpoint(active, &super::rewind::RewindAt { turn: *turn, steer: steer.as_deref(), checkpoint: checkpoint_id.as_deref() }, *mode).is_none() =>
                error("rewind_unavailable", "This message cannot be rewound to now.");
            Command::UndoRewind { checkpoint_id, .. } if self.rewind_undo_token(active, checkpoint_id).is_none() =>
                error("rewind_unavailable", "This rewind cannot be undone now.");
            Command::OpenRewoundBranch { turn, checkpoint_id, .. } if Self::rewound_branch(active, *turn, checkpoint_id).is_none() =>
                error("rewind_unavailable", "This rewind left no branch to open now.");
            Command::ActivateTerminal { terminal_id, .. } | Command::CloseTerminal { terminal_id, .. } | Command::CaptureTerminalSelection { terminal_id, .. }
                if self.terminals_of(session_id).is_none_or(|workspace| workspace.terminal(*terminal_id).is_none()) => unknown_terminal();
            Command::RemoveTerminalContext { context_id, .. } if !self.holds_terminal_context(session_id, *context_id) =>
                error("unknown_terminal_context", "This terminal selection is no longer available.");
            Command::RemoveReviewComment { index, .. } if *index >= self.review_comments(session_id).len() =>
                error("unknown_review_comment", "This review comment is no longer available.");
            Command::RunGitAction { .. } if self.git_busy.contains(session_id) =>
                error("git_busy", "A Git operation is already running.");
            Command::RespondUserInput { request_id, .. }
                if active.timeline.pending_user_input.as_ref().is_none_or(|pending| pending.request_id != *request_id) =>
                error("unknown_user_input", "This question is no longer pending.");
            Command::SteerQueued { id, .. } | Command::DropQueued { id, .. } | Command::MoveQueued { id, .. }
                if !active.queue.iter().any(|message| message.id == *id)
                    || !Self::queued_message_editable(active, *id)
                    || matches!(command, Command::MoveQueued { before: Some(before), .. } if !active.queue.iter().any(|message| message.id == *before)) =>
                error("unknown_queued_message", "This message is no longer editable in the queue.");
        }
        if let Command::RespondApproval {
            request_id,
            decision,
            ..
        } = command
        {
            let request = self
                .approval_requests(session_id)
                .iter()
                .find(|request| &request.id == request_id)
                .ok_or_else(|| error("unknown_approval", "This approval is no longer pending."))?;
            if let ApprovalDecision::Option(option) = decision
                && !request.options.iter().any(|offered| &offered.id == option)
            {
                return Err(error(
                    "unknown_approval_option",
                    "This approval does not offer that choice.",
                ));
            }
        }
        bail_if!(
            matches!(command, Command::Interrupt { .. })
                && !active.turn_in_flight
                && !active.preparing_turn()
                && !active.timeline.turn_running
                && !active.hand_over_waits()
                && !active.waits_for_standby()
                && active.background_work() == 0,
            "no_running_turn",
            "There is no running turn to interrupt."
        );
        if matches!(
            command,
            Command::Interrupt { .. }
                | Command::RespondApproval { .. }
                | Command::RespondUserInput { .. }
        ) {
            let answers = match command {
                Command::RespondApproval { request_id, .. }
                | Command::RespondUserInput { request_id, .. } => active
                    .asker(request_id)
                    .is_some_and(|(commands, _)| !commands.is_closed()),
                _ => match &active.runtime {
                    Runtime::Live(commands) => !commands.is_closed(),
                    runtime => matches!(runtime, Runtime::Starting { .. }),
                },
            };
            bail_if!(
                !answers,
                "no_running_turn",
                "The provider is no longer running."
            );
        }
        if matches!(
            command,
            Command::SendTurn { .. }
                | Command::ScheduleTurn { .. }
                | Command::ConfirmRelayAndSend { .. }
                | Command::Steer { .. }
        ) {
            bail_if!(
                Self::conversation_read_only(&active.meta),
                "read_only_session",
                "This thread is a read-only mirror."
            );
            bail_if!(
                !matches!(command, Command::ConfirmRelayAndSend { .. })
                    && self.relay_confirmation(session_id).is_some(),
                "relay_confirmation_required",
                "Confirm the provider change before sending."
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{TestAppContext, TestStore};
    use tcode_protocol::{ClientMessage, ClientPayload, Command, HostMessage};

    #[test]
    fn a_host_is_refused_by_its_kinds_rule() {
        use tcode_core::pull_request::HostKind;
        let store = TestStore::new("host-validation");
        let state = AppState::new((*store).clone()).unwrap();
        let add = |host: &str, kind| Command::PatchSettings {
            patch: SettingsPatch::SourceControlHost {
                host: host.into(),
                kind,
                enabled: Some(true),
                account: None,
            },
        };
        assert!(
            state
                .validate_command_target(&add("git.acme.test:3000/forge", HostKind::Forgejo))
                .is_ok()
        );
        let github = state
            .validate_command_target(&add("git.acme.test:3000", HostKind::Github))
            .unwrap_err();
        assert_eq!(github.code, "invalid_host");
        assert_eq!(
            github.message,
            "Use a GitHub hostname without a URL or path."
        );
        let gitea = state
            .validate_command_target(&add("https://git.acme.test", HostKind::Gitea))
            .unwrap_err();
        assert_eq!(gitea.code, "invalid_host");
        assert!(
            gitea.message.starts_with("Use a Gitea host name"),
            "{}",
            gitea.message
        );
    }

    #[test]
    fn checkout_is_admitted_after_provider_death_with_an_unclosed_timeline_turn() {
        use crate::app::test_support::TestClientState;
        let store = TestStore::new("checkout-after-death");
        let mut context = TestAppContext::default();
        let state = context.new_entity(TestClientState::new((*store).clone()));
        let id = state.update(&mut context, |state, _| {
            let meta = SessionMeta::new(ProviderKind::Codex, store.root().to_path_buf(), None);
            let id = meta.id.clone();
            let mut active = ActiveSession::new(meta, false, Vec::new());
            active.timeline.apply_at(
                None,
                &AgentEvent::TurnStarted {
                    turn_id: "unclosed".into(),
                },
            );
            active.turn_in_flight = true;
            active.mark_dead();
            assert!(active.timeline.turn_running);
            state.install_selected(active);
            assert!(!state.session_status_snapshot(&id).unwrap().checkout_blocked);
            id
        });
        state.dispatch_command(
            &mut context,
            43,
            Command::CheckoutBranch {
                session_id: id,
                branch: "main".into(),
            },
        );
        assert!(context.drain_outgoing().iter().any(|message| matches!(
            message,
            HostMessage::Ack {
                id: 43,
                result: Ok(_)
            }
        )));
        context.run_next();
        assert!(context.drain_outgoing().iter().any(|message| matches!(
            message,
            HostMessage::Event(EventEnvelope {
                event: ServerEvent::Runtime(RuntimeEvent::Error(RuntimeError::External(_))),
                ..
            })
        )));
    }

    #[test]
    fn provider_channel_rejection_is_not_acknowledged_as_success() {
        let store = TestStore::new("provider-write-rejection");
        let mut state = AppState::new((*store).clone()).unwrap();
        let mut context = TestAppContext::default();
        let mut cx = context.host_cx();
        let id = state
            .start_draft("fixture".into(), std::env::temp_dir(), &mut cx)
            .unwrap();
        let (commands, _receiver) = smol::channel::bounded(1);
        commands.try_send(SessionCommand::Interrupt).unwrap();
        let meta = state.resident(&id).unwrap().meta.clone();
        let commands = state
            .executions
            .prepare(&state.settings, &meta)
            .unwrap()
            .connect(commands);
        let active = state.resident_mut(&id).unwrap();
        active.runtime = Runtime::Live(commands);
        active.turn_in_flight = true;
        active.timeline.pending_user_input = Some(tcode_core::session::PendingUserInput {
            request_id: "question".into(),
            parent_item_id: None,
            questions: Vec::new(),
            delivery: agent::UserInputDelivery::Blocking,
        });
        state.record_approval_event(
            &id,
            &AgentEvent::ApprovalRequested(agent::ApprovalRequest {
                id: "approval".into(),
                parent_item_id: None,
                turn_id: None,
                reason: None,
                blocked_path: None,
                options: vec![agent::ApprovalOption {
                    id: "accept".into(),
                    label: "Allow".into(),
                    kind: agent::ApprovalOptionKind::AllowOnce,
                }],
                kind: agent::ApprovalKind::ExecCommand {
                    command: "echo fixture".into(),
                    cwd: None,
                    description: None,
                },
            }),
        );
        for (index, command) in [
            Command::Interrupt {
                session_id: id.clone(),
            },
            Command::RespondApproval {
                session_id: id.clone(),
                request_id: "approval".into(),
                decision: ApprovalDecision::Option("accept".into()),
            },
            Command::RespondUserInput {
                session_id: id.clone(),
                request_id: "question".into(),
                answers: Default::default(),
            },
        ]
        .into_iter()
        .enumerate()
        {
            crate::pipe::handle_client_message(
                &mut state,
                &mut cx,
                ClientMessage {
                    principal: None,
                    id: 42,
                    key: Some(format!("blocked-{index}")),
                    payload: ClientPayload::Command(command),
                    group: None,
                    reach: None,
                },
                tcode_client::attachment::AttachmentPolicy::LOCAL,
            );
            assert!(context.drain_outgoing().iter().any(|message| matches!(message,
                HostMessage::Ack { id: 42, result: Err(error) } if error.code == "provider_unavailable"
            )));
        }
        assert!(
            !state.approval_requests(&id).is_empty(),
            "failed delivery must leave the approval pending"
        );
    }

    #[test]
    fn an_approval_answer_outside_the_offered_options_is_refused() {
        let store = TestStore::new("approval-option-validation");
        let mut state = AppState::new((*store).clone()).unwrap();
        let mut context = TestAppContext::default();
        let mut cx = context.host_cx();
        let id = state
            .start_draft("fixture".into(), std::env::temp_dir(), &mut cx)
            .unwrap();
        let (commands, receiver) = smol::channel::unbounded();
        let meta = state.resident(&id).unwrap().meta.clone();
        let commands = state
            .executions
            .prepare(&state.settings, &meta)
            .unwrap()
            .connect(commands);
        state.resident_mut(&id).unwrap().runtime = Runtime::Live(commands);
        state.record_approval_event(
            &id,
            &AgentEvent::ApprovalRequested(agent::ApprovalRequest {
                id: "approval".into(),
                parent_item_id: None,
                turn_id: None,
                reason: None,
                blocked_path: None,
                options: vec![agent::ApprovalOption {
                    id: "allow-once".into(),
                    label: "Allow".into(),
                    kind: agent::ApprovalOptionKind::AllowOnce,
                }],
                kind: agent::ApprovalKind::ExecCommand {
                    command: "echo fixture".into(),
                    cwd: None,
                    description: None,
                },
            }),
        );
        crate::pipe::handle_client_message(
            &mut state,
            &mut cx,
            ClientMessage {
                principal: None,
                id: 42,
                key: Some("answer".into()),
                payload: ClientPayload::Command(Command::RespondApproval {
                    session_id: id.clone(),
                    request_id: "approval".into(),
                    decision: ApprovalDecision::Option("allow-always".into()),
                }),
                group: None,
                reach: None,
            },
            tcode_client::attachment::AttachmentPolicy::LOCAL,
        );
        assert!(context.drain_outgoing().iter().any(|message| matches!(message,
            HostMessage::Ack { id: 42, result: Err(error) } if error.code == "unknown_approval_option"
        )));
        assert!(receiver.try_recv().is_err(), "nothing reaches the provider");
        assert_eq!(state.approval_requests(&id).len(), 1);
    }
}
