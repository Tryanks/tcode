use std::path::PathBuf;

use agent::{ApprovalDecision, PluginAction, ProviderKind, RewindMode};
use gpui::{App, Context, Task};
use tcode_client::ConnectionState;
use tcode_core::{
    acp::AcpAgentPatch,
    collaboration::{Collaboration, ModelGuide, ModelRef, Templates},
    control::SettlementAutomation,
    git::GitAction,
    session::ReviewComment,
    settings::{ChildApprovalMode, ImageMode, ProfileSettingsPatch, TitleGenerationSettings},
    ui::{TerminalSplitDirection, WorkspaceMode},
};
use tcode_protocol::{
    Command, CommandResponse, ProtocolError, Query, QueryResponse, RuntimeOperationId,
    SettingsPatch,
};

use super::{
    ArchivedDeletion, KEPT_THREADS, ShowThread, StoreChange, TopicKind, WorkspaceStore,
    thread::ThreadReplica,
};

impl WorkspaceStore {
    pub(crate) fn local_settings_changed(&self, cx: &mut Context<Self>) {
        if !self.scope.is_full() {
            cx.emit(StoreChange {
                topic: TopicKind::Settings,
            });
            cx.notify();
        }
    }

    /// How the reader arranges and has read the machine's threads stays on
    /// this device for a space member, and for a device that may only view,
    /// whose commands the machine refuses, for as long as it is connected.
    pub(super) fn dispatch(&mut self, command: Command) {
        if !self.scope.is_full() || self.view_only {
            match &command {
                Command::ToggleProjectCollapsed { project_id } => {
                    if self
                        .settings_replica
                        .collapsed_projects
                        .contains(project_id)
                    {
                        self.settings_replica
                            .collapsed_projects
                            .retain(|id| id != project_id);
                    } else {
                        self.settings_replica
                            .collapsed_projects
                            .push(project_id.clone());
                    }
                }
                Command::CycleProjectSort => {
                    self.settings_replica.project_sort = self.settings_replica.project_sort.next()
                }
                Command::ToggleFavoriteModel {
                    provider,
                    profile_id,
                    acp_agent_id,
                    model,
                } => self.settings_replica.toggle_favorite_model(
                    *provider,
                    profile_id.clone(),
                    acp_agent_id.clone(),
                    model.clone(),
                ),
                Command::MarkSessionRead {
                    session_id,
                    through,
                } => {
                    self.settings_replica
                        .last_visited
                        .insert(session_id.clone(), *through);
                }
                Command::MarkSessionUnread { session_id } => {
                    self.settings_replica
                        .last_visited
                        .insert(session_id.clone(), 0);
                }
                _ => {
                    self.send(command);
                    return;
                }
            }
            self.thread_list_revision += 1;
            if !self.scope.is_full() {
                self.save_member_settings();
            }
            return;
        }
        self.send(command);
    }

    /// Send `command` now; a refusal reaches the window in the host's words.
    /// A message the composer sent shows its own failure in its thread. A
    /// link that closed or dropped answers nothing of the host's: its
    /// connection state says so, and a retained write waits in the outbox
    /// for the next link. A write the client could not keep for it (one that
    /// carries a secret, or was lost unacknowledged) is `disconnected`, and
    /// that is shown: nothing will send it again.
    fn send(&self, command: Command) {
        let shown_in_thread = matches!(
            command,
            Command::SendTurn { .. }
                | Command::ScheduleTurn { .. }
                | Command::Steer { .. }
                | Command::ConfirmRelayAndSend { .. }
        );
        let ack = self.host.command(command);
        let link = self.host.clone();
        let refused = self.refused.clone();
        self.background
            .spawn(async move {
                if let Err(error) = ack.await
                    && !shown_in_thread
                    && error.code != "transport_closed"
                    && (error.code == "disconnected"
                        || !matches!(
                            link.connection_state(),
                            ConnectionState::Reconnecting { .. } | ConnectionState::Offline { .. }
                        ))
                {
                    let _ = refused.send(error).await;
                }
            })
            .detach();
    }

    pub(crate) fn command(
        &self,
        command: Command,
        cx: &mut App,
    ) -> Task<Result<CommandResponse, ProtocolError>> {
        let host = self.host.clone();
        cx.spawn(async move |_| host.command(command).await)
    }
}

impl WorkspaceStore {
    fn patch_settings(&mut self, patch: SettingsPatch) {
        if !self.scope.is_full() || self.view_only {
            match patch {
                SettingsPatch::LastProject(id) => self.settings_replica.last_project_id = id,
                SettingsPatch::WordWrapDiffs(value) => {
                    self.settings_replica.word_wrap_diffs = value
                }
                SettingsPatch::LiveCommandPanelDisabled(value) => {
                    self.settings_replica.live_command_panel_disabled = value
                }
                SettingsPatch::InactiveFrameThrottleDisabled(value) => {
                    self.settings_replica.inactive_frame_throttle_disabled = value
                }
                SettingsPatch::ScrollToLatestOnSend(value) => {
                    self.settings_replica.scroll_to_latest_on_send = value
                }
                SettingsPatch::ShortenLongCommands(value) => {
                    self.settings_replica.shorten_long_commands = value
                }
                _ => return,
            }
            self.thread_list_revision += 1;
            if !self.scope.is_full() {
                self.save_member_settings();
            }
            return;
        }
        self.dispatch(Command::PatchSettings { patch });
    }

    /// Record the project the user navigated into. Called only from user
    /// navigation (opening a thread, starting a draft), because the empty
    /// workspace returns here: background activity must not move it.
    pub(super) fn remember_project(&mut self, project_id: Option<String>) {
        let Some(project_id) = project_id else {
            return;
        };
        if self.settings_replica.last_project_id.as_deref() == Some(project_id.as_str()) {
            return;
        }
        self.settings_replica.last_project_id = Some(project_id.clone());
        self.patch_settings(SettingsPatch::LastProject(Some(project_id)));
    }

    pub(super) fn remember_project_of(&mut self, session_id: &str) {
        let project_id = self
            .index_replica
            .0
            .iter()
            .find(|meta| meta.id == session_id)
            .and_then(|meta| meta.project_id.clone());
        self.remember_project(project_id);
    }

    pub fn set_word_wrap_diffs(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::WordWrapDiffs(value));
    }
    pub fn set_skip_delete_confirmation(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::SkipDeleteConfirmation(value));
    }
    pub fn set_live_command_panel_disabled(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::LiveCommandPanelDisabled(value));
    }
    pub fn set_provider_update_checks_disabled(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::ProviderUpdateChecksDisabled(value));
    }
    pub fn set_inactive_frame_throttle_disabled(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::InactiveFrameThrottleDisabled(value));
    }
    pub fn set_scroll_to_latest_on_send(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::ScrollToLatestOnSend(value));
    }
    pub fn set_shorten_long_commands(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::ShortenLongCommands(value));
    }
    pub fn set_background_commands_on_steer(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::BackgroundCommandsOnSteer(value));
    }
    pub fn set_resume_on_limit_reset(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::ResumeOnLimitReset(value));
    }
    pub fn set_child_approval(&mut self, value: ChildApprovalMode) {
        self.patch_settings(SettingsPatch::OrchestrateChildApproval(value));
    }
    pub fn set_child_worktrees(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::OrchestrateChildWorktrees(value));
    }
    pub fn set_computer_use_enabled(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::ComputerUseEnabled(value));
    }
    pub fn set_computer_use_image_mode(&mut self, value: ImageMode) {
        self.patch_settings(SettingsPatch::ComputerUseImageMode(value));
    }
    pub fn set_computer_use_allow_input(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::ComputerUseAllowInput(value));
    }
    pub fn set_computer_use_show_agent_cursor(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::ComputerUseShowAgentCursor(value));
    }
    pub fn set_browser_enabled(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::BrowserEnabled(value));
    }
    pub fn set_browser_home_url(&mut self, value: Option<String>) {
        self.patch_settings(SettingsPatch::BrowserHomeUrl(value));
    }
    pub fn set_new_project_dir(&mut self, value: Option<String>) {
        self.patch_settings(SettingsPatch::NewProjectDir(value));
    }
    pub fn set_project_start(&mut self, value: tcode_core::settings::ProjectStart) {
        self.patch_settings(SettingsPatch::ProjectStart(value));
    }
    pub fn set_project_start_custom(&mut self, value: Option<String>) {
        self.patch_settings(SettingsPatch::ProjectStartCustom(value));
    }
    pub fn set_browser_allow_evaluate(&mut self, value: bool) {
        self.patch_settings(SettingsPatch::BrowserAllowEvaluate(value));
    }
    pub fn set_title_generation(&mut self, value: Option<TitleGenerationSettings>) {
        self.patch_settings(SettingsPatch::TitleGeneration(value));
    }
    pub fn reset_settings(&mut self) {
        self.dispatch(Command::ResetSettings);
    }
    pub fn write_relaunch_marker_for(
        &mut self,
        session_id: Option<String>,
        reopen_settings: String,
    ) {
        self.dispatch(Command::WriteRelaunchMarker {
            session_id,
            reopen_settings,
        });
    }
    pub fn clear_relaunch_marker(&mut self) {
        self.dispatch(Command::ClearRelaunchMarker);
    }
}

impl WorkspaceStore {
    pub fn settle_children(&mut self, session_id: String) {
        self.dispatch(Command::SettleChildren { session_id });
    }

    pub fn settle_session(&mut self, session_id: String) {
        self.dispatch(Command::SettleSession { session_id });
    }
    pub fn cancel_agent(&mut self, session_id: String) {
        self.dispatch(Command::CancelAgent { session_id });
    }
    /// `op` for `thread_id`, a subagent `lead` started on machine `machine` of the group,
    /// through the lead's host.
    pub(crate) fn control_remote_child(
        &mut self,
        lead: String,
        machine: String,
        thread_id: String,
        op: tcode_core::control::RemoteChildOp,
    ) {
        self.dispatch(Command::ControlRemoteChild {
            session_id: lead,
            machine,
            thread_id,
            op,
        });
    }
    pub fn interrupt_session(&mut self, session_id: String) {
        self.dispatch(Command::Interrupt { session_id });
    }
    /// Kill a thread's provider process that no longer answers a stop.
    pub fn force_terminate(&mut self, session_id: String) {
        self.dispatch(Command::ForceTerminate { session_id });
    }
    /// Move a thread's running call into the background.
    pub fn move_to_background(&mut self, session_id: String, item_id: String) {
        self.dispatch(Command::MoveToBackground {
            session_id,
            item_id,
        });
    }
    /// Stop one piece of a thread's background work, or all of it with `None`.
    pub fn stop_background_task(&mut self, session_id: String, task_id: Option<String>) {
        self.dispatch(Command::StopBackgroundTask {
            session_id,
            task_id,
        });
    }
    pub fn set_auto_settle(&mut self, session_id: String, enabled: bool) {
        self.dispatch(Command::SetAutoSettle {
            session_id,
            enabled,
        });
    }
    pub fn set_auto_settle_after_days(&mut self, days: Option<f64>) {
        self.patch_settings(SettingsPatch::AutoSettleAfterDays(days));
    }
    pub fn set_project_merge_method(
        &mut self,
        project_id: String,
        method: tcode_core::pull_request::PullRequestMergeMethod,
    ) {
        self.patch_settings(SettingsPatch::ProjectMergeMethod { project_id, method });
    }
    pub fn set_remove_agent_credits_on_merge(&mut self, enabled: bool) {
        self.patch_settings(SettingsPatch::RemoveAgentCreditsOnMerge(enabled));
    }
    pub fn set_auto_settle_on_merge(&mut self, enabled: bool) {
        self.patch_settings(SettingsPatch::AutoSettleOnMerge(enabled));
    }
    pub fn set_project_settlement(
        &mut self,
        project_id: String,
        value: Option<tcode_core::settings::ProjectSettlementSettings>,
    ) {
        self.patch_settings(SettingsPatch::ProjectSettlement { project_id, value });
    }
    pub fn set_control_enabled(&mut self, enabled: bool) {
        self.patch_settings(SettingsPatch::ControlEnabled(enabled));
    }
    pub fn set_control_machines(&mut self, enabled: bool) {
        self.patch_settings(SettingsPatch::ControlMachines(enabled));
    }
    pub fn set_control_agents(&mut self, agents: tcode_core::control::AgentScope) {
        self.patch_settings(SettingsPatch::ControlAgents(agents));
    }
    pub fn set_visualize_enabled(&mut self, enabled: bool) {
        self.patch_settings(SettingsPatch::VisualizeEnabled(enabled));
    }
    pub fn save_collaboration(&mut self, collaboration: Collaboration) {
        self.patch_settings(SettingsPatch::SaveCollaboration(collaboration));
    }
    /// Put the collaboration among the model picker's favorites, or take it out.
    pub fn toggle_favorite_collaboration(&mut self, id: &str) {
        if let Some(mut collaboration) = self.settings_ref().collaboration(id).cloned() {
            collaboration.favorite = !collaboration.favorite;
            self.save_collaboration(collaboration);
        }
    }
    pub fn remove_collaboration(&mut self, id: String) {
        self.patch_settings(SettingsPatch::RemoveCollaboration { id });
    }
    pub fn set_model_guide(&mut self, guide: ModelGuide) {
        self.patch_settings(SettingsPatch::ModelGuide(guide));
    }
    /// Ask the host for the draft that researches `model`'s guide on the decision model
    /// `lead`; answers its id.
    pub fn research_model(
        &self,
        model: ModelRef,
        lead: ModelRef,
        cx: &mut App,
    ) -> Task<Result<CommandResponse, ProtocolError>> {
        self.command(Command::ResearchModel { model, lead }, cx)
    }
    pub fn refresh_collaboration_templates(
        &self,
        cx: &mut App,
    ) -> Task<Result<CommandResponse, ProtocolError>> {
        self.command(Command::RefreshCollaborationTemplates, cx)
    }
    /// The mandates collaborations are written from, as the host holds them.
    pub fn collaboration_templates(&self, cx: &mut App) -> Task<Result<Templates, String>> {
        let host = self.host.clone();
        cx.spawn(
            async move |_| match host.query(Query::CollaborationTemplates).await {
                Ok(QueryResponse::CollaborationTemplates(templates)) => Ok(templates),
                Ok(_) => Err("unexpected collaboration templates response".into()),
                Err(error) => Err(error.message),
            },
        )
    }
    pub fn set_settlement_automation(&mut self, value: SettlementAutomation) {
        self.patch_settings(SettingsPatch::SettlementAutomation(value));
    }
    pub fn set_follow_up(&mut self, session_id: String, on: bool) {
        self.dispatch(Command::SetFollowUp {
            session_id,
            on,
            note: None,
        });
    }
    pub fn set_parked(&mut self, session_id: String, parked: bool) {
        self.dispatch(Command::SetParked { session_id, parked });
    }
    pub fn revoke_self_settle(&mut self, session_id: String) {
        self.dispatch(Command::RevokeSelfSettle { session_id });
    }
    pub fn stop_watching_threads(&mut self, session_id: String, thread_ids: Vec<String>) {
        self.dispatch(Command::StopWatchingThreads {
            session_id,
            thread_ids,
        });
    }
    pub fn make_session_active(&mut self, session_id: String) {
        self.dispatch(Command::UnsettleSession { session_id });
    }
    pub fn archive_session(&mut self, session_id: String) {
        self.dispatch(Command::ArchiveSession { session_id });
    }
    pub fn unarchive_session(&mut self, session_id: String) {
        self.dispatch(Command::UnarchiveSession { session_id });
    }

    pub fn rename_session(&mut self, session_id: String, title: String) {
        self.dispatch(Command::RenameSession { session_id, title });
    }

    pub fn regenerate_session_title(&mut self, session_id: String) {
        self.dispatch(Command::RegenerateSessionTitle { session_id });
    }

    pub fn cancel_title_generation(&mut self, session_id: String) {
        self.dispatch(Command::CancelTitleGeneration { session_id });
    }
    pub fn fork_thread(&mut self, id: String, cx: &mut Context<Self>) {
        self.create_and_show(Command::ForkThread { id, at: None }, true, None, cx);
    }

    /// A new thread holding everything through the finished absolute `turn`.
    /// With a `quote`, the words the reader selected to carry over, it opens
    /// beside the thread it forks, the quote in its composer.
    pub fn fork_through_turn(
        &mut self,
        id: String,
        turn: usize,
        checkpoint_id: Option<String>,
        quote: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let at = Some(tcode_protocol::ForkAt {
            turn,
            checkpoint_id,
        });
        let beside = quote.map(|quote| (id.clone(), quote));
        self.create_and_show(Command::ForkThread { id, at }, true, beside, cx);
    }

    /// Show the thread going on in the branch the rewind of the divider at
    /// absolute `turn` left.
    pub fn open_rewound_branch(
        &mut self,
        session_id: String,
        turn: usize,
        checkpoint_id: String,
        cx: &mut Context<Self>,
    ) {
        self.create_and_show(
            Command::OpenRewoundBranch {
                session_id,
                turn,
                checkpoint_id,
            },
            true,
            None,
            cx,
        );
    }
    pub fn merge_worktree(&mut self, session_id: String) {
        self.dispatch(Command::MergeWorktree { session_id });
    }
    pub fn delete_session(&mut self, session_id: String, remove_worktree: bool) {
        self.dispatch(Command::DeleteSession {
            session_id,
            remove_worktree,
        });
    }
    /// Deletes what [`WorkspaceStore::archived_deletion`] counted.
    pub fn delete_archived(&mut self, deletion: ArchivedDeletion) {
        // ponytail: one DeleteSession command per tree; add a bulk command if thousands feel slow.
        for session_id in deletion.roots {
            self.delete_session(session_id, false);
        }
    }
    pub fn mark_session_unread(&mut self, session_id: String, cx: &mut Context<Self>) {
        self.dispatch(Command::MarkSessionUnread { session_id });
        self.local_settings_changed(cx);
    }
    /// The agent shown beside `lead` in the lead's chat.
    pub(crate) fn side_thread_for(&self, lead: &str) -> Option<String> {
        self.conversation_ui
            .get(&self.side_destination(lead))?
            .side_thread
            .clone()
    }

    /// Show `side` beside `lead` in the lead's chat, or nothing there.
    pub(crate) fn set_side_thread(
        &mut self,
        lead: &str,
        side: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let destination = self.side_destination(lead);
        let wrap = self.settings_replica.word_wrap_diffs;
        let ui = self
            .conversation_ui
            .entry(destination)
            .or_insert_with(|| crate::conversation_ui::ConversationUiState::new(wrap, false, 240.));
        if ui.side_thread != side {
            ui.side_thread = side;
            cx.notify();
        }
    }

    /// Where `lead`'s conversation state lives, as [`Self::open_tab_for`]
    /// finds it: also for a lead whose status has not arrived yet.
    fn side_destination(&self, lead: &str) -> tcode_core::ui::ConversationDestination {
        self.threads
            .get(lead)
            .filter(|thread| thread.open)
            .and_then(|thread| thread.destination.clone())
            .unwrap_or_else(|| tcode_core::ui::ConversationDestination::Thread(lead.to_owned()))
    }

    /// Whether a surface shows the thread, so its topics are subscribed.
    pub(crate) fn is_thread_open(&self, session_id: &str) -> bool {
        self.threads
            .get(session_id)
            .is_some_and(|thread| thread.open)
    }

    /// Stop showing a thread: its topics are unsubscribed and its paging
    /// state forgotten, while its replicas stay for a while so reopening it
    /// fetches only what it missed.
    pub(crate) fn close_thread(&mut self, session_id: &str, cx: &mut Context<Self>) {
        cx.notify();
        self.clear_command_outputs(session_id);
        if let Some(thread) = self.threads.get_mut(session_id) {
            thread.open = false;
            thread.generation = thread.generation.wrapping_add(1);
            thread.left_at = self.selection_generation;
            thread.reset_paging();
            if !self.timeline_leases.contains_key(session_id) {
                thread.timeline = None;
            }
            thread.read_acknowledged = None;
            thread.destination = None;
            // The thread reopens at its tail.
            if let Some(held) = &mut thread.history {
                held.drop_pages_above_tail();
            }
        }
        self.release_left_threads();
        self.unfollow_preview(session_id);
        for topic in [
            tcode_protocol::Topic::SessionEvents {
                session_id: session_id.to_owned(),
            },
            tcode_protocol::Topic::SessionStatus {
                session_id: session_id.to_owned(),
            },
            tcode_protocol::Topic::SessionPlan {
                session_id: session_id.to_owned(),
            },
            tcode_protocol::Topic::GitStatus {
                session_id: session_id.to_owned(),
            },
        ] {
            let _ = self.host.unsubscribe(tcode_protocol::Subscription {
                known_index: None,
                topic,
                after: None,
            });
        }
        self.sync_terminal_topics(cx);
    }

    /// Hold `session_id`'s timeline for a surface that draws it, so if the
    /// thread closes while it is drawn (a pane fading out), it still shows
    /// the thread rather than nothing. Each lease is released once.
    pub(crate) fn lease_timeline(&mut self, session_id: &str) {
        *self
            .timeline_leases
            .entry(session_id.to_owned())
            .or_default() += 1;
    }

    /// Let go of a lease from [`Self::lease_timeline`]: a closed thread no
    /// surface holds any more drops its timeline, as closing it would have.
    pub(crate) fn release_timeline(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let Some(count) = self.timeline_leases.get_mut(session_id) else {
            return;
        };
        *count -= 1;
        if *count > 0 {
            return;
        }
        self.timeline_leases.remove(session_id);
        if let Some(thread) = self.threads.get_mut(session_id)
            && !thread.open
        {
            thread.timeline = None;
            self.release_left_threads();
            cx.notify();
        }
    }

    /// Keep the replicas of the [`KEPT_THREADS`] threads left most recently,
    /// besides the open ones.
    fn release_left_threads(&mut self) {
        let mut left: Vec<(u64, String)> = self
            .threads
            .iter()
            .filter(|(id, thread)| !thread.open && !self.timeline_leases.contains_key(*id))
            .map(|(id, thread)| (thread.left_at, id.clone()))
            .collect();
        if left.len() <= KEPT_THREADS {
            return;
        }
        left.sort_unstable_by(|a, b| b.cmp(a));
        for (_, id) in &left[KEPT_THREADS..] {
            self.threads.remove(id);
        }
    }

    pub(crate) fn open_threads(&self) -> Vec<String> {
        self.threads
            .iter()
            .filter(|(_, thread)| thread.open)
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Show a thread: subscribe its topics and fold what the client already
    /// holds of it, so a kept thread is ready to draw as soon as its window
    /// brings it up to date.
    pub(crate) fn open_thread(&mut self, session_id: &str, cx: &mut gpui::App) {
        self.baseline_topics
            .remove(&tcode_protocol::Topic::SessionStatus {
                session_id: session_id.to_owned(),
            });
        self.baseline_topics
            .remove(&tcode_protocol::Topic::SessionPlan {
                session_id: session_id.to_owned(),
            });
        self.baseline_topics
            .remove(&tcode_protocol::Topic::SessionEvents {
                session_id: session_id.to_owned(),
            });
        let thread = self
            .threads
            .entry(session_id.to_owned())
            .or_insert_with(|| ThreadReplica::new(cx));
        if !thread.open {
            thread.open = true;
            thread.generation = thread.generation.wrapping_add(1);
        }
        thread.reset_paging();
        thread.timeline = None;
        let after = thread.history.as_ref().map(|held| held.end);
        if let Some(total_turns) = thread.total_turns.filter(|_| after.is_some()) {
            thread.refold(total_turns);
        }
        if !self.baseline_topics.contains(&tcode_protocol::Topic::Scope) {
            return;
        }
        // What the client held is the thread as it was left; it is the
        // thread's state only once the window brings it to the host's
        // position.
        if let Some(thread) = self.threads.get_mut(session_id) {
            thread.catching_up = true;
        }
        for topic in [
            tcode_protocol::Topic::SessionStatus {
                session_id: session_id.to_owned(),
            },
            tcode_protocol::Topic::SessionPlan {
                session_id: session_id.to_owned(),
            },
            tcode_protocol::Topic::GitStatus {
                session_id: session_id.to_owned(),
            },
            tcode_protocol::Topic::SessionEvents {
                session_id: session_id.to_owned(),
            },
        ] {
            let _ = self.host.subscribe(tcode_protocol::Subscription {
                known_index: None,
                after: if matches!(topic, tcode_protocol::Topic::SessionEvents { .. }) {
                    after
                } else {
                    None
                },
                topic,
            });
        }
        self.follow_preview(session_id, cx);
        self.sync_terminal_topics(cx);
        self.sync_conversation_ui(session_id);
        // The index carries neither a thread settled or started under one
        // nor what such a thread started.
        if self
            .thread_meta(session_id)
            .is_none_or(|meta| !self.in_index(meta))
        {
            self.load_family(session_id, cx);
        }
    }
    /// The user moved to another pane, which a reply in flight no longer
    /// lands in.
    pub(crate) fn selection_moved_on(&mut self) {
        self.selection_generation = self.selection_generation.wrapping_add(1);
    }

    /// Show a thread where the user is: the shell places it, opens it and
    /// gives it the keyboard.
    pub fn show_thread(&mut self, session_id: String, cx: &mut Context<Self>) {
        self.place_thread(session_id, None, true, cx);
    }

    /// Show a thread in the pane showing `replacing`, for a control of that
    /// pane.
    pub fn show_thread_replacing(
        &mut self,
        session_id: String,
        replacing: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.place_thread(session_id, replacing, true, cx);
    }

    /// Put back a thread that went from a pane, unasked: it leaves the compact
    /// stack, and any keyboard something holds, alone.
    pub(crate) fn put_back_thread(&mut self, session_id: String, cx: &mut Context<Self>) {
        self.place_thread(session_id, None, false, cx);
    }

    /// Show a thread the user asked for in a pane of its own beside the one
    /// showing `from`.
    fn place_thread_beside(&mut self, session_id: String, from: String, cx: &mut Context<Self>) {
        self.place(session_id, None, true, Some(from), cx);
    }

    pub(super) fn place_thread(
        &mut self,
        session_id: String,
        replacing: Option<String>,
        asked: bool,
        cx: &mut Context<Self>,
    ) {
        self.place(session_id, replacing, asked, None, cx);
    }

    fn place(
        &mut self,
        session_id: String,
        replacing: Option<String>,
        asked: bool,
        beside: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.selection_generation = self.selection_generation.wrapping_add(1);
        self.creation_request_generation = self.creation_request_generation.wrapping_add(1);
        self.draft_fallback_pending = false;
        self.anchor_turn_task = None;
        self.remember_project_of(&session_id);
        cx.emit(ShowThread {
            session_id,
            replacing,
            asked,
            beside,
        });
    }

    pub fn show_thread_at_turn(&mut self, session_id: String, turn: usize, cx: &mut Context<Self>) {
        self.pending_chat_turn = Some((session_id.clone(), turn));
        self.show_thread(session_id, cx);
        // Showing the thread already shown changes nothing else, and a turn
        // above the window it holds is read in from here.
        self.load_pending_chat_history(cx);
        cx.notify();
    }
    /// Open a thread, then scroll it to the turn holding the entry at
    /// `position` once the host names that turn. Only the host can: the
    /// records a client holds are merged and carry no row.
    pub fn show_thread_at_position(
        &mut self,
        session_id: String,
        position: u64,
        cx: &mut Context<Self>,
    ) {
        self.pending_chat_turn = None;
        self.show_thread(session_id.clone(), cx);
        let host = self.host.clone();
        self.anchor_turn_task = Some(cx.spawn(async move |this, cx| {
            let response = host
                .query(Query::ThreadAnchorTurn {
                    session_id: session_id.clone(),
                    position,
                })
                .await;
            _ = this.update(cx, |store, cx| {
                store.anchor_turn_task = None;
                match response {
                    Ok(QueryResponse::ThreadAnchorTurn(Some(turn))) => {
                        store.pending_chat_turn = Some((session_id, turn));
                        store.load_pending_chat_history(cx);
                        cx.notify();
                    }
                    Ok(QueryResponse::ThreadAnchorTurn(None)) => {}
                    Ok(other) => cx.emit(tcode_protocol::RuntimeNotification::Error(
                        tcode_protocol::RuntimeError::External(format!(
                            "unexpected anchor-turn response: {other:?}"
                        )),
                    )),
                    Err(error) => cx.emit(tcode_protocol::RuntimeNotification::Error(
                        tcode_protocol::RuntimeError::External(error.message),
                    )),
                }
            });
        }));
    }
    pub fn send_turn_for(
        &mut self,
        session_id: String,
        text: String,
        attachment_paths: Vec<PathBuf>,
    ) {
        self.dispatch(Command::SendTurn {
            session_id,
            text,
            attachment_paths,
        });
    }
    pub fn schedule_turn_for(
        &mut self,
        session_id: String,
        text: String,
        attachment_paths: Vec<PathBuf>,
        due: tcode_protocol::TurnDue,
    ) {
        self.dispatch(Command::ScheduleTurn {
            session_id,
            text,
            attachment_paths,
            due,
        });
    }
    pub fn confirm_relay_and_send_for(
        &mut self,
        session_id: String,
        text: String,
        attachment_paths: Vec<PathBuf>,
    ) {
        self.dispatch(Command::ConfirmRelayAndSend {
            session_id,
            text,
            attachment_paths,
        });
    }
    pub fn steer_for(&mut self, session_id: String, text: String, attachment_paths: Vec<PathBuf>) {
        self.dispatch(Command::Steer {
            session_id,
            text,
            attachment_paths,
        });
    }
    pub fn steer_queued_for(&mut self, session_id: String, id: u64) {
        self.dispatch(Command::SteerQueued { session_id, id });
    }
    pub fn drop_queued_for(&mut self, session_id: String, id: u64) {
        self.dispatch(Command::DropQueued { session_id, id });
    }
    pub fn move_queued_for(&mut self, session_id: String, id: u64, before: Option<u64>) {
        self.dispatch(Command::MoveQueued {
            session_id,
            id,
            before,
        });
    }
    pub fn retry_turn_for(&mut self, session_id: String, turn_id: String) {
        self.dispatch(Command::RetryTurn {
            session_id,
            turn_id,
        });
    }
    pub fn interrupt_for(&mut self, session_id: String) {
        self.dispatch(Command::Interrupt { session_id });
    }
    pub fn compact_context_for(&mut self, session_id: String) {
        self.dispatch(Command::CompactContext { session_id });
    }
    pub fn set_goal_for(
        &mut self,
        session_id: String,
        objective: Option<String>,
        status: Option<agent::GoalStatus>,
    ) {
        self.dispatch(Command::SetGoal {
            session_id,
            objective,
            status,
        });
    }
    pub fn clear_goal_for(&mut self, session_id: String) {
        self.dispatch(Command::ClearGoal { session_id });
    }
    pub fn respond_approval_for(
        &mut self,
        session_id: String,
        request_id: String,
        decision: ApprovalDecision,
    ) {
        if self.approval_delivery_pending_for(Some(&session_id), &request_id) {
            return;
        }
        self.dispatch(Command::RespondApproval {
            session_id,
            request_id,
            decision,
        });
    }
    pub fn respond_user_input_for(
        &mut self,
        session_id: String,
        request_id: String,
        answers: serde_json::Map<String, serde_json::Value>,
    ) {
        self.dispatch(Command::RespondUserInput {
            session_id,
            request_id,
            answers,
        });
    }
    /// Rewind to the message at `turn` (or the steer in it) whose restore
    /// point this client saw as `checkpoint_id`.
    pub fn rewind_turn_for(
        &mut self,
        session_id: String,
        turn: usize,
        steer: Option<String>,
        checkpoint_id: Option<String>,
        mode: RewindMode,
    ) {
        let client_id = Some(self.client_id().to_owned());
        self.dispatch(Command::RewindTurn {
            steer,
            checkpoint_id,
            client_id,
            turn: self.absolute_turn_for(Some(&session_id), turn),
            session_id,
            mode,
        });
    }
    pub fn undo_rewind_for(&mut self, session_id: String, checkpoint_id: String) {
        self.dispatch(Command::UndoRewind {
            session_id,
            checkpoint_id,
        });
    }
    pub fn add_review_comment_for(&mut self, session_id: String, comment: ReviewComment) {
        self.dispatch(Command::AddReviewComment {
            session_id,
            comment,
        });
    }
    pub fn remove_review_comment_for(&mut self, session_id: String, index: usize) {
        self.dispatch(Command::RemoveReviewComment { session_id, index });
    }
}

impl WorkspaceStore {
    pub fn create_project(
        &self,
        root: PathBuf,
        cx: &mut App,
    ) -> Task<Result<CommandResponse, ProtocolError>> {
        self.command(Command::CreateProject { root }, cx)
    }
    pub fn create_new_project(
        &self,
        name: String,
        parent: Option<String>,
        cx: &mut App,
    ) -> Task<Result<CommandResponse, ProtocolError>> {
        self.command(Command::CreateNewProject { name, parent }, cx)
    }
    pub fn set_project_root(
        &self,
        project_id: String,
        root: PathBuf,
        move_files: bool,
        cx: &mut App,
    ) -> Task<Result<CommandResponse, ProtocolError>> {
        self.command(
            Command::SetProjectRoot {
                project_id,
                root,
                move_files,
            },
            cx,
        )
    }
    pub fn toggle_project_collapsed(&mut self, project_id: String, cx: &mut Context<Self>) {
        self.dispatch(Command::ToggleProjectCollapsed { project_id });
        self.local_settings_changed(cx);
    }
    pub fn delete_project(&mut self, project_id: String) {
        self.dispatch(Command::DeleteProject { project_id });
    }
    pub fn start_draft(&mut self, project_id: String, cwd: PathBuf, cx: &mut Context<Self>) {
        self.remember_project(Some(project_id.clone()));
        self.create_and_show(Command::StartDraft { project_id, cwd }, true, None, cx);
    }
    pub fn start_scratch_draft(&mut self, cx: &mut Context<Self>) {
        self.create_and_show(Command::StartScratchDraft, true, None, cx);
    }
    /// A project's draft for a workspace left with nothing to show, unasked:
    /// it leaves the compact stack, and any keyboard something holds, alone.
    pub(super) fn fall_back_to_draft(
        &mut self,
        project_id: String,
        cwd: PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.remember_project(Some(project_id.clone()));
        self.create_and_show(Command::StartDraft { project_id, cwd }, false, None, cx);
    }
    /// The quick thread's draft, on the same terms.
    pub(super) fn fall_back_to_scratch_draft(&mut self, cx: &mut Context<Self>) {
        self.create_and_show(Command::StartScratchDraft, false, None, cx);
    }

    /// Start a draft in the project `session_id` belongs to, or a scratch
    /// draft when it belongs to none. Beside a draft holding no text nothing
    /// starts: the host answers a project's or a quick chat's draft request
    /// with its standing draft, which would be that same draft.
    pub(crate) fn start_draft_beside(&mut self, session_id: Option<&str>, cx: &mut Context<Self>) {
        if self
            .draft_text_for(session_id, cx)
            .is_some_and(|text| text.is_empty())
        {
            return;
        }
        let project = session_id
            .and_then(|id| {
                self.index_replica
                    .0
                    .iter()
                    .find(|meta| meta.id == id)
                    .and_then(|meta| meta.project_id.clone())
                    .or_else(|| self.threads.get(id)?.status.as_ref()?.project_id.clone())
            })
            .and_then(|project_id| self.project(&project_id))
            .filter(|project| !project.quick_chat)
            .map(|project| (project.id.clone(), project.root.clone()));
        match project {
            Some((project_id, root)) => self.start_draft(project_id, root, cx),
            None => self.start_scratch_draft(cx),
        }
    }
    /// Ask the host for a thread and show what it answers, unless the user
    /// has moved on by then. `beside` names the thread it opens beside and
    /// the text its composer starts with.
    fn create_and_show(
        &mut self,
        command: Command,
        asked: bool,
        beside: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        self.creation_request_generation = self.creation_request_generation.wrapping_add(1);
        let request_generation = self.creation_request_generation;
        let selection_generation = self.selection_generation;
        self.draft_fallback_pending = true;
        let request = self.command(command, cx);
        cx.spawn(async move |this, cx| {
            let response = request.await;
            let _ = this.update(cx, |store, cx| {
                let created = match response {
                    Ok(CommandResponse::SessionId(id)) => id,
                    Ok(_) => None,
                    // A workspace's own fallback to a draft is asked again
                    // with every index change; the user is told of what they
                    // asked for.
                    Err(error) => {
                        if asked {
                            cx.emit(tcode_protocol::RuntimeNotification::Error(
                                tcode_protocol::RuntimeError::External(error.message),
                            ));
                        }
                        None
                    }
                };
                if store.creation_request_generation != request_generation {
                    return;
                }
                store.draft_fallback_pending = false;
                if store.selection_generation == selection_generation
                    && let Some(id) = created
                {
                    match beside {
                        Some((from, text)) => {
                            store.append_to_composer(id.clone(), text, cx);
                            store.place_thread_beside(id, from, cx);
                        }
                        None => store.place_thread(id, None, asked, cx),
                    }
                }
            });
        })
        .detach();
    }
    /// Tell the host what the draft's composer holds. Resolves once the host
    /// answers (or the link drops), so the composer can tell its own in-flight
    /// saves apart from another client's edits.
    pub fn set_draft_text(&self, session_id: String, text: String, cx: &mut App) -> Task<()> {
        let ack = self
            .host
            .command(Command::SetDraftText { session_id, text });
        let link = self.host.clone();
        let refused = self.refused.clone();
        cx.spawn(async move |_| {
            if let Err(error) = ack.await
                && error.code != "transport_closed"
                && (error.code == "disconnected"
                    || !matches!(
                        link.connection_state(),
                        ConnectionState::Reconnecting { .. } | ConnectionState::Offline { .. }
                    ))
            {
                let _ = refused.send(error).await;
            }
        })
    }
    pub fn set_draft_workspace_for(&mut self, session_id: String, mode: WorkspaceMode) {
        self.dispatch(Command::SetDraftWorkspace { session_id, mode });
    }
    pub fn run_git_action_for(
        &mut self,
        session_id: String,
        action: GitAction,
        message: Option<String>,
        included: Option<Vec<String>>,
        feature_branch: Option<String>,
    ) {
        self.dispatch(Command::RunGitAction {
            session_id,
            action,
            message,
            included,
            feature_branch,
        });
    }
    pub fn retry_git_action(&mut self, request: tcode_protocol::GitActionRequest) {
        self.dispatch(Command::RunGitAction {
            session_id: request.session_id,
            action: request.action,
            message: request.message,
            included: request.included,
            feature_branch: request.feature_branch,
        });
    }
    pub fn load_branches_for(&mut self, session_id: String) {
        self.dispatch(Command::LoadBranches { session_id });
    }
    pub fn checkout_branch_for(&mut self, session_id: String, branch: String) {
        self.dispatch(Command::CheckoutBranch { session_id, branch });
    }
    pub fn cycle_project_sort(&mut self, cx: &mut Context<Self>) {
        self.dispatch(Command::CycleProjectSort);
        self.local_settings_changed(cx);
    }
}

impl WorkspaceStore {
    pub fn toggle_terminal_panel_for(&mut self, session_id: String, cx: &mut Context<Self>) {
        if !self.space_allows(|policy| policy.terminals) {
            return;
        }
        let opening = !self
            .thread_conversation_ui(Some(&session_id))
            .is_some_and(|ui| ui.terminal_open);
        if let Some(ui) = self.thread_conversation_ui_mut(Some(&session_id)) {
            ui.terminal_open = opening;
        }
        if opening {
            self.dispatch(Command::ToggleTerminalPanel { session_id });
        } else {
            self.dispatch(Command::CloseTerminalPanel { session_id });
        }
        cx.emit(StoreChange {
            topic: TopicKind::Terminal,
        });
        cx.notify();
    }
    pub fn close_terminal_panel_for(&mut self, session_id: String, cx: &mut Context<Self>) {
        if let Some(ui) = self.thread_conversation_ui_mut(Some(&session_id)) {
            ui.terminal_open = false;
        }
        self.dispatch(Command::CloseTerminalPanel { session_id });
        cx.emit(StoreChange {
            topic: TopicKind::Terminal,
        });
        cx.notify();
    }
    pub fn set_terminal_height_for(
        &mut self,
        session_id: String,
        height: f32,
        cx: &mut Context<Self>,
    ) {
        if let Some(ui) = self.thread_conversation_ui_mut(Some(&session_id)) {
            ui.terminal_height = height;
        }
        self.dispatch(Command::SetTerminalHeight { session_id, height });
        cx.emit(StoreChange {
            topic: TopicKind::Terminal,
        });
        cx.notify();
    }
    pub fn close_terminal_for(
        &mut self,
        session_id: String,
        terminal_id: u64,
        cx: &mut Context<Self>,
    ) {
        let closes_drawer = self
            .thread_status(Some(&session_id), cx)
            .is_some_and(|status| status.terminals.len() <= 1);
        if closes_drawer && let Some(ui) = self.thread_conversation_ui_mut(Some(&session_id)) {
            ui.terminal_open = false;
        }
        self.dispatch(Command::CloseTerminal {
            session_id,
            terminal_id,
        });
        cx.emit(StoreChange {
            topic: TopicKind::Terminal,
        });
        cx.notify();
    }
    pub fn restart_terminal_for(&mut self, session_id: String) {
        self.dispatch(Command::RestartTerminal { session_id });
    }
    pub fn new_terminal_for(&mut self, session_id: String) {
        self.dispatch(Command::NewTerminal { session_id });
    }
    pub fn split_terminal_for(&mut self, session_id: String, direction: TerminalSplitDirection) {
        self.dispatch(Command::SplitTerminal {
            session_id,
            direction,
        });
    }
    pub fn activate_terminal_for(&mut self, session_id: String, terminal_id: u64) {
        self.dispatch(Command::ActivateTerminal {
            session_id,
            terminal_id,
        });
    }
    pub fn capture_terminal_selection_for(&mut self, session_id: String, terminal_id: u64) {
        let selection = self
            .client_terminal(terminal_id)
            .and_then(|terminal| terminal.selected_text())
            .map(|selection| tcode_protocol::TerminalSelection {
                line_start: selection.line_start,
                line_end: selection.line_end,
                text: selection.text,
            });
        self.dispatch(Command::CaptureTerminalSelection {
            session_id,
            terminal_id,
            selection,
        });
    }
    pub fn remove_terminal_context_for(&mut self, session_id: String, context_id: u64) {
        self.dispatch(Command::RemoveTerminalContext {
            session_id,
            context_id,
        });
    }
}

impl WorkspaceStore {
    pub fn refresh_provider_status(&mut self) {
        self.dispatch(Command::RefreshProviderStatus);
    }
    pub fn refresh_provider_usage(&mut self) {
        self.dispatch(Command::RefreshProviderUsage);
    }
    pub fn check_provider_versions(&mut self) {
        self.dispatch(Command::CheckProviderVersions);
    }
    pub fn reload_provider(&mut self) {
        self.dispatch(Command::ReloadProvider);
    }
    pub fn refresh_host_credentials(&mut self) {
        self.dispatch(Command::RefreshHostCredentials);
    }
    /// Saves (`Some`) or clears (`None`) the host's token; `email` names the account a host
    /// that takes one authenticates it with.
    pub fn set_host_token(&mut self, host: String, token: Option<String>, email: Option<String>) {
        self.dispatch(Command::SetHostToken { host, token, email });
    }
    /// Asks the host whose `token` is; the host saves it only when the platform takes it.
    pub fn verify_host_token(
        &self,
        host: String,
        token: String,
        email: Option<String>,
        cx: &mut App,
    ) -> Task<Result<CommandResponse, ProtocolError>> {
        self.command(Command::VerifyHostToken { host, token, email }, cx)
    }
    pub fn patch_source_control_host(
        &mut self,
        host: String,
        kind: tcode_core::pull_request::HostKind,
        enabled: Option<bool>,
        account: Option<Option<String>>,
    ) {
        self.patch_settings(SettingsPatch::SourceControlHost {
            host,
            kind,
            enabled,
            account,
        });
    }
    /// Removes a host the user added, with its saved token.
    pub fn remove_source_control_host(&mut self, host: String) {
        self.dispatch(Command::SetHostToken {
            host: host.clone(),
            token: None,
            email: None,
        });
        self.patch_settings(SettingsPatch::RemoveSourceControlHost { host });
    }

    pub fn set_profile_secret(&mut self, profile_id: String, name: String, value: Option<String>) {
        self.dispatch(Command::SetProfileSecret {
            profile_id,
            name,
            value,
        });
    }
    pub fn update_profile_settings(&mut self, profile_id: String, patch: ProfileSettingsPatch) {
        self.dispatch(Command::UpdateProfileSettings { profile_id, patch });
    }
    pub fn create_third_party_profile(
        &mut self,
        provider: ProviderKind,
        name: String,
        base_url: String,
        model: Option<String>,
        api_key: String,
        inherit_config: bool,
    ) {
        self.dispatch(Command::CreateThirdPartyProfile {
            provider,
            name,
            base_url,
            model,
            api_key,
            inherit_config,
        });
    }
    pub fn create_account_profile(
        &self,
        provider: ProviderKind,
        name: String,
        inherit_config: bool,
        cx: &mut App,
    ) -> Task<Result<CommandResponse, ProtocolError>> {
        self.command(
            Command::CreateAccountProfile {
                provider,
                name,
                inherit_config,
            },
            cx,
        )
    }
    pub fn delete_profile(&mut self, profile_id: String) {
        self.dispatch(Command::DeleteProfile { profile_id });
    }
    pub fn start_provider_login(&mut self, profile_id: String) {
        self.dispatch(Command::StartProviderLogin { profile_id });
    }
    pub fn submit_provider_login_code(&mut self, profile_id: String, code: String) {
        self.dispatch(Command::SubmitProviderLoginCode { profile_id, code });
    }
    pub fn cancel_provider_login(&mut self, profile_id: String) {
        self.dispatch(Command::CancelProviderLogin { profile_id });
    }
    pub fn logout_provider(&mut self, profile_id: String) {
        self.dispatch(Command::LogoutProvider { profile_id });
    }
    pub fn update_providers(&mut self, providers: Vec<ProviderKind>) {
        self.dispatch(Command::UpdateProviders { providers });
    }
    pub fn cancel_provider_update(&mut self) {
        self.dispatch(Command::CancelProviderUpdate);
    }
    pub fn set_active_model_for(
        &mut self,
        session_id: String,
        provider: ProviderKind,
        model: Option<String>,
        profile_id: Option<String>,
    ) {
        self.dispatch(Command::SetActiveModel {
            session_id,
            provider,
            model,
            profile_id,
        });
    }
    pub fn set_active_collaboration_for(&mut self, session_id: String, collaboration_id: String) {
        self.dispatch(Command::SetActiveCollaboration {
            session_id,
            collaboration_id,
        });
    }
    pub fn toggle_favorite_model(
        &mut self,
        provider: agent::ProviderKind,
        profile_id: Option<String>,
        acp_agent_id: Option<String>,
        model: String,
        cx: &mut Context<Self>,
    ) {
        self.dispatch(Command::ToggleFavoriteModel {
            provider,
            profile_id,
            acp_agent_id,
            model,
        });
        self.local_settings_changed(cx);
    }
    pub fn set_active_option_for(
        &mut self,
        session_id: String,
        id: String,
        value: Option<serde_json::Value>,
    ) {
        self.dispatch(Command::SetActiveOption {
            session_id,
            id,
            value,
        });
    }
}

impl WorkspaceStore {
    pub fn refresh_acp_registry(&mut self) {
        self.dispatch(Command::RefreshAcpRegistry);
    }
    pub fn install_acp_agent(&mut self, id: String) {
        self.dispatch(Command::InstallAcpAgent { id });
    }
    pub fn cancel_acp_install(&mut self, id: String) {
        self.dispatch(Command::CancelAcpInstall { id });
    }
    pub fn remove_acp_agent(&mut self, id: String) {
        self.dispatch(Command::RemoveAcpAgent { id });
    }
    pub fn add_custom_acp_agent(&mut self, name: String, command: String, args: Vec<String>) {
        self.dispatch(Command::AddCustomAcpAgent {
            name,
            command,
            args,
        });
    }
    pub fn update_acp_agent(&mut self, id: String, patch: AcpAgentPatch) {
        self.dispatch(Command::UpdateAcpAgent { id, patch });
    }
    pub fn set_active_acp_agent_for(
        &mut self,
        session_id: String,
        id: String,
        model: Option<String>,
    ) {
        self.dispatch(Command::SetActiveAcpAgent {
            session_id,
            id,
            model,
        });
    }
    pub fn refresh_models(&mut self, provider: agent::ProviderKind) {
        self.dispatch(Command::RefreshModels { provider });
    }
    pub fn refresh_acp_catalog(&mut self, id: String) {
        self.dispatch(Command::RefreshAcpCatalog { id });
    }
}

impl WorkspaceStore {
    pub fn refresh_provider_plugins(&mut self, profile_id: String, cwd: Option<PathBuf>) {
        self.dispatch(Command::RefreshProviderPlugins { profile_id, cwd });
    }
    /// Run one action the host offered for `entry_id` in the catalog listed
    /// from `cwd`.
    pub fn run_provider_plugin_action(
        &mut self,
        profile_id: String,
        entry_id: String,
        action: PluginAction,
        cwd: Option<PathBuf>,
    ) {
        let scope = action.scope();
        self.dispatch(match action {
            PluginAction::Install { .. } => Command::InstallProviderPlugin {
                profile_id,
                entry_id,
                scope,
                cwd,
            },
            PluginAction::Uninstall { .. } => Command::UninstallProviderPlugin {
                profile_id,
                entry_id,
                scope,
                cwd,
            },
            PluginAction::Enable { .. } | PluginAction::Disable { .. } => {
                Command::SetProviderPluginEnabled {
                    profile_id,
                    entry_id,
                    scope,
                    enabled: matches!(action, PluginAction::Enable { .. }),
                    cwd,
                }
            }
            PluginAction::Update { .. } => Command::UpdateProviderPlugin {
                profile_id,
                entry_id,
                scope,
                cwd,
            },
        });
    }
    pub fn add_provider_marketplace(
        &mut self,
        profile_id: String,
        source: String,
        cwd: Option<PathBuf>,
    ) {
        self.dispatch(Command::AddProviderMarketplace {
            profile_id,
            source,
            cwd,
        });
    }
    pub fn remove_provider_marketplace(
        &mut self,
        profile_id: String,
        name: String,
        cwd: Option<PathBuf>,
    ) {
        self.dispatch(Command::RemoveProviderMarketplace {
            profile_id,
            name,
            cwd,
        });
    }
    pub fn resolve_plugin_challenge(&mut self, op_id: RuntimeOperationId, accept: bool) {
        self.dispatch(Command::ResolvePluginChallenge { op_id, accept });
    }
    pub fn stop_plugin_listing(&mut self, profile_id: String) {
        self.dispatch(Command::StopPluginListing { profile_id });
    }
    pub fn cancel_plugin_operation(&mut self, profile_id: String) {
        self.dispatch(Command::CancelPluginOperation { profile_id });
    }
}
