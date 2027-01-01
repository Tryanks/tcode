use crate::ui_prelude::*;
use std::path::PathBuf;

use crate::session::Task;
use agent::{ApprovalDecision, PluginAction, ProviderKind, RewindMode};
use tcode_client::ConnectionState;
use tcode_core::{
    acp::AcpAgentPatch,
    collaboration::Templates,
    git::GitAction,
    provider_models::set_model_shown,
    session::ReviewComment,
    settings::ProfileSettingsPatch,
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

macro_rules! dispatch_intents {
    ($( $vis:vis fn $name:ident ($($arg:ident : $ty:ty),* $(,)?) => $variant:ident $( { $($field:ident $(: $val:expr)?),* $(,)? } )? ; )*) => {
        $(
            $vis fn $name(&mut self $(, $arg: $ty)*) {
                self.dispatch(Command::$variant $( { $($field $(: $val)?),* } )?);
            }
        )*
    };
}

macro_rules! command_intents {
    ($( $vis:vis fn $name:ident ($($arg:ident : $ty:ty),* $(,)?) => $variant:ident $( { $($field:ident),* $(,)? } )? ; )*) => {
        $(
            $vis fn $name(&self $(, $arg: $ty)*, cx: &mut ClientUi) -> Task<Result<CommandResponse, ProtocolError>> {
                self.command(Command::$variant $( { $($field),* } )?, cx)
            }
        )*
    };
}

impl WorkspaceStore {
    pub(crate) fn local_settings_changed(&self, cx: &mut ModelCx<Self>) {
        if !self.scope.is_full() {
            cx.emit(StoreChange {
                topic: TopicKind::Settings,
            });
            cx.changed();
        }
    }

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
            self.finish_local_setting();
            return;
        }
        self.send(command);
    }

    fn finish_local_setting(&mut self) {
        self.thread_list_revision += 1;
        if !self.scope.is_full() {
            self.save_member_settings();
        }
    }

    async fn report_if_refused(
        link: tcode_client::HostLink,
        refused: async_channel::Sender<ProtocolError>,
        shown_in_thread: bool,
        ack: impl std::future::Future<Output = Result<CommandResponse, ProtocolError>>,
    ) {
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
    }

    fn send(&self, command: Command) {
        let shown_in_thread = matches!(
            command,
            Command::SendTurn { .. }
                | Command::ScheduleTurn { .. }
                | Command::Steer { .. }
                | Command::ConfirmRelayAndSend { .. }
        );
        let ack = self.host.command(command);
        let (link, refused) = (self.host.clone(), self.refused.clone());
        crate::session::background(Self::report_if_refused(link, refused, shown_in_thread, ack))
            .detach();
    }

    pub(crate) fn command(
        &self,
        command: Command,
        cx: &mut ClientUi,
    ) -> Task<Result<CommandResponse, ProtocolError>> {
        let host = self.host.clone();
        cx.spawn(async move |_| host.command(command).await)
    }
}

impl WorkspaceStore {
    pub(crate) fn patch_settings(&mut self, patch: SettingsPatch) {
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
            self.finish_local_setting();
            return;
        }
        self.dispatch(Command::PatchSettings { patch });
    }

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

    dispatch_intents! {
        pub fn reset_settings() => ResetSettings;
        pub fn write_relaunch_marker_for(session_id: Option<String>, reopen_settings: String) => WriteRelaunchMarker { session_id, reopen_settings };
        pub fn clear_relaunch_marker() => ClearRelaunchMarker;
    }
}

impl WorkspaceStore {
    dispatch_intents! {
        pub fn settle_children(session_id: String) => SettleChildren { session_id };
        pub fn settle_session(session_id: String) => SettleSession { session_id };
        pub fn cancel_agent(session_id: String) => CancelAgent { session_id };
        pub(crate) fn control_remote_child(lead: String, machine: String, thread_id: String, op: tcode_core::control::RemoteChildOp) => ControlRemoteChild { session_id: lead, machine, thread_id, op };
        pub fn interrupt_session(session_id: String) => Interrupt { session_id };
        pub(crate) fn restore_cut_off(session_ids: Vec<String>) => RestoreCutOff { session_ids };
        pub(crate) fn dismiss_cut_off(session_ids: Vec<String>) => DismissCutOff { session_ids };
        pub fn force_terminate(session_id: String) => ForceTerminate { session_id };
        pub fn move_to_background(session_id: String, item_id: String) => MoveToBackground { session_id, item_id };
        pub fn stop_background_task(session_id: String, task_id: Option<String>) => StopBackgroundTask { session_id, task_id };
        pub fn set_auto_settle(session_id: String, enabled: bool) => SetAutoSettle { session_id, enabled };
        pub fn set_follow_up(session_id: String, on: bool) => SetFollowUp { session_id, on, note: None };
        pub fn set_parked(session_id: String, parked: bool) => SetParked { session_id, parked };
        pub fn revoke_self_settle(session_id: String) => RevokeSelfSettle { session_id };
        pub(crate) fn dismiss_settle_suggestion(session_id: String) => DismissSettleSuggestion { session_id };
        pub fn stop_watching_threads(session_id: String, thread_ids: Vec<String>) => StopWatchingThreads { session_id, thread_ids };
        pub fn make_session_active(session_id: String) => UnsettleSession { session_id };
        pub fn archive_session(session_id: String) => ArchiveSession { session_id };
        pub fn unarchive_session(session_id: String) => UnarchiveSession { session_id };
        pub fn rename_session(session_id: String, title: String) => RenameSession { session_id, title };
        pub fn regenerate_session_title(session_id: String) => RegenerateSessionTitle { session_id };
        pub fn cancel_title_generation(session_id: String) => CancelTitleGeneration { session_id };
    }
    command_intents! {
        pub fn research_model(model: tcode_core::collaboration::ModelRef, lead: tcode_core::collaboration::ModelRef) => ResearchModel { model, lead };
        pub fn refresh_collaboration_templates() => RefreshCollaborationTemplates;
    }
    pub fn toggle_favorite_collaboration(&mut self, id: &str) {
        if let Some(mut collaboration) = self.settings_ref().collaboration(id).cloned() {
            collaboration.favorite = !collaboration.favorite;
            self.patch_settings(SettingsPatch::SaveCollaboration(collaboration));
        }
    }
    query_intents! {
        pub fn collaboration_templates() -> Task<Result<Templates, String>>
            => Query::CollaborationTemplates => QueryResponse::CollaborationTemplates(templates) => templates, "collaboration templates";
    }
    pub fn fork_thread(&mut self, id: String, cx: &mut ModelCx<Self>) {
        self.create_and_show(Command::ForkThread { id, at: None }, true, None, cx);
    }

    pub fn fork_through_turn(
        &mut self,
        id: String,
        turn: usize,
        checkpoint_id: Option<String>,
        quote: Option<String>,
        cx: &mut ModelCx<Self>,
    ) {
        let at = Some(tcode_protocol::ForkAt {
            turn,
            checkpoint_id,
        });
        let beside = quote.map(|quote| (id.clone(), quote));
        self.create_and_show(Command::ForkThread { id, at }, true, beside, cx);
    }

    pub fn open_rewound_branch(
        &mut self,
        session_id: String,
        turn: usize,
        checkpoint_id: String,
        cx: &mut ModelCx<Self>,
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
    dispatch_intents! {
        pub fn merge_worktree(session_id: String) => MergeWorktree { session_id };
        pub fn delete_session(session_id: String, remove_worktree: bool) => DeleteSession { session_id, remove_worktree };
    }
    pub fn delete_archived(&mut self, deletion: ArchivedDeletion) {
        for session_id in deletion.roots {
            self.delete_session(session_id, false);
        }
    }
    pub fn mark_session_unread(&mut self, session_id: String, cx: &mut ModelCx<Self>) {
        self.dispatch(Command::MarkSessionUnread { session_id });
        self.local_settings_changed(cx);
    }
    pub(crate) fn side_target_for(&self, lead: &str) -> Option<crate::conversation_ui::SideTarget> {
        self.conversation_ui
            .get(&self.side_destination(lead))?
            .side
            .clone()
    }

    pub(crate) fn set_side_target(
        &mut self,
        lead: &str,
        side: Option<crate::conversation_ui::SideTarget>,
        cx: &mut ModelCx<Self>,
    ) {
        let destination = self.side_destination(lead);
        let wrap = self.settings_replica.word_wrap_diffs;
        let ui = self
            .conversation_ui
            .entry(destination)
            .or_insert_with(|| crate::conversation_ui::ConversationUiState::new(wrap, false, 240.));
        if ui.side != side {
            ui.side = side;
            cx.changed();
        }
    }

    fn side_destination(&self, lead: &str) -> tcode_core::ui::ConversationDestination {
        self.threads
            .get(lead)
            .filter(|thread| thread.open)
            .and_then(|thread| thread.destination.clone())
            .unwrap_or_else(|| tcode_core::ui::ConversationDestination::Thread(lead.to_owned()))
    }

    pub(crate) fn is_thread_open(&self, session_id: &str) -> bool {
        self.threads
            .get(session_id)
            .is_some_and(|thread| thread.open)
    }

    pub(crate) fn close_thread(&mut self, session_id: &str, cx: &mut ModelCx<Self>) {
        cx.changed();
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
            if let Some(held) = &mut thread.history {
                held.drop_pages_above_tail();
            }
        }
        self.release_left_threads();
        self.unfollow_preview(session_id, cx);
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
            if matches!(topic, tcode_protocol::Topic::SessionStatus { .. })
                && self.status_leases.contains_key(session_id)
            {
                continue;
            }
            let _ = self.host.unsubscribe(tcode_protocol::Subscription {
                known_index: None,
                topic,
                after: None,
            });
        }
        self.sync_terminal_topics(cx);
    }

    pub(crate) fn lease_status(&mut self, session_id: &str, cx: &mut ModelCx<Self>) {
        let count = self.status_leases.entry(session_id.to_owned()).or_default();
        *count += 1;
        if *count > 1 {
            return;
        }
        let thread = self
            .threads
            .entry(session_id.to_owned())
            .or_insert_with(|| ThreadReplica::new(cx));
        if thread.open {
            return;
        }
        let _ = self.host.subscribe(tcode_protocol::Subscription {
            known_index: None,
            after: None,
            topic: tcode_protocol::Topic::SessionStatus {
                session_id: session_id.to_owned(),
            },
        });
    }

    pub(crate) fn release_status(&mut self, session_id: &str) {
        let Some(count) = self.status_leases.get_mut(session_id) else {
            return;
        };
        *count -= 1;
        if *count > 0 {
            return;
        }
        self.status_leases.remove(session_id);
        if self.is_thread_open(session_id) {
            return;
        }
        let topic = tcode_protocol::Topic::SessionStatus {
            session_id: session_id.to_owned(),
        };
        self.baseline_topics.remove(&topic);
        let _ = self.host.unsubscribe(tcode_protocol::Subscription {
            known_index: None,
            topic,
            after: None,
        });
        if let Some(thread) = self.threads.get_mut(session_id) {
            thread.status = None;
        }
        self.release_left_threads();
    }

    pub(crate) fn lease_timeline(&mut self, session_id: &str) {
        *self
            .timeline_leases
            .entry(session_id.to_owned())
            .or_default() += 1;
    }

    pub(crate) fn release_timeline(&mut self, session_id: &str, cx: &mut ModelCx<Self>) {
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
            cx.changed();
        }
    }

    fn release_left_threads(&mut self) {
        let mut left: Vec<(u64, String)> = self
            .threads
            .iter()
            .filter(|(id, thread)| {
                !thread.open
                    && !self.timeline_leases.contains_key(*id)
                    && !self.status_leases.contains_key(*id)
            })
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

    pub(crate) fn open_thread(&mut self, session_id: &str, cx: &mut crate::session::ClientUi) {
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
        if self
            .thread_meta(session_id)
            .is_none_or(|meta| !self.in_index(meta))
        {
            self.load_family(session_id, cx);
        }
    }
    pub(crate) fn selection_moved_on(&mut self) {
        self.selection_generation = self.selection_generation.wrapping_add(1);
    }

    pub fn show_thread(&mut self, session_id: String, cx: &mut ModelCx<Self>) {
        self.place_thread(session_id, None, true, cx);
    }

    pub fn show_thread_replacing(
        &mut self,
        session_id: String,
        replacing: Option<String>,
        cx: &mut ModelCx<Self>,
    ) {
        self.place_thread(session_id, replacing, true, cx);
    }

    pub(crate) fn put_back_thread(&mut self, session_id: String, cx: &mut ModelCx<Self>) {
        self.place_thread(session_id, None, false, cx);
    }

    fn place_thread_beside(&mut self, session_id: String, from: String, cx: &mut ModelCx<Self>) {
        self.place(session_id, None, true, Some(from), cx);
    }

    pub(super) fn place_thread(
        &mut self,
        session_id: String,
        replacing: Option<String>,
        asked: bool,
        cx: &mut ModelCx<Self>,
    ) {
        self.place(session_id, replacing, asked, None, cx);
    }

    fn place(
        &mut self,
        session_id: String,
        replacing: Option<String>,
        asked: bool,
        beside: Option<String>,
        cx: &mut ModelCx<Self>,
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

    pub fn show_thread_at_turn(&mut self, session_id: String, turn: usize, cx: &mut ModelCx<Self>) {
        self.pending_chat_turn = Some((session_id.clone(), turn));
        self.show_thread(session_id, cx);
        self.load_pending_chat_history(cx);
        cx.changed();
    }
    pub fn show_thread_at_position(
        &mut self,
        session_id: String,
        position: u64,
        cx: &mut ModelCx<Self>,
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
                        cx.changed();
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
    dispatch_intents! {
        pub fn send_turn_for(session_id: String, text: String, attachment_paths: Vec<PathBuf>) => SendTurn { session_id, text, attachment_paths };
        pub fn schedule_turn_for(session_id: String, text: String, attachment_paths: Vec<PathBuf>, due: tcode_protocol::TurnDue) => ScheduleTurn { session_id, text, attachment_paths, due };
        pub fn confirm_relay_and_send_for(session_id: String, text: String, attachment_paths: Vec<PathBuf>) => ConfirmRelayAndSend { session_id, text, attachment_paths };
        pub fn steer_for(session_id: String, text: String, attachment_paths: Vec<PathBuf>) => Steer { session_id, text, attachment_paths };
        pub fn steer_queued_for(session_id: String, id: u64) => SteerQueued { session_id, id };
        pub fn drop_queued_for(session_id: String, id: u64) => DropQueued { session_id, id };
        pub fn move_queued_for(session_id: String, id: u64, before: Option<u64>) => MoveQueued { session_id, id, before };
        pub fn retry_turn_for(session_id: String, turn_id: String) => RetryTurn { session_id, turn_id };
        pub fn interrupt_for(session_id: String) => Interrupt { session_id };
        pub fn compact_context_for(session_id: String) => CompactContext { session_id };
        pub fn set_goal_for(session_id: String, objective: Option<String>, status: Option<agent::GoalStatus>) => SetGoal { session_id, objective, status };
        pub fn clear_goal_for(session_id: String) => ClearGoal { session_id };
        pub fn respond_user_input_for(session_id: String, request_id: String, answers: serde_json::Map<String, serde_json::Value>) => RespondUserInput { session_id, request_id, answers };
        pub fn undo_rewind_for(session_id: String, checkpoint_id: String) => UndoRewind { session_id, checkpoint_id };
        pub fn add_review_comment_for(session_id: String, comment: ReviewComment) => AddReviewComment { session_id, comment };
        pub fn remove_review_comment_for(session_id: String, index: usize) => RemoveReviewComment { session_id, index };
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
}

impl WorkspaceStore {
    command_intents! {
        pub fn create_project(root: PathBuf) => CreateProject { root };
        pub fn create_new_project(name: String, parent: Option<String>) => CreateNewProject { name, parent };
        pub fn clone_project(url: String, name: String, parent: Option<String>) => CloneProject { url, name, parent };
        pub fn cancel_project_clone(project_id: String) => CancelProjectClone { project_id };
        pub fn set_project_root(project_id: String, root: PathBuf, move_files: bool) => SetProjectRoot { project_id, root, move_files };
    }
    dispatch_intents! {
        pub fn delete_project(project_id: String) => DeleteProject { project_id };
    }
    pub fn toggle_project_collapsed(&mut self, project_id: String, cx: &mut ModelCx<Self>) {
        self.dispatch(Command::ToggleProjectCollapsed { project_id });
        self.local_settings_changed(cx);
    }
    pub fn start_draft(&mut self, project_id: String, cwd: PathBuf, cx: &mut ModelCx<Self>) {
        self.remember_project(Some(project_id.clone()));
        self.create_and_show(Command::StartDraft { project_id, cwd }, true, None, cx);
    }
    pub fn start_scratch_draft(&mut self, cx: &mut ModelCx<Self>) {
        self.create_and_show(Command::StartScratchDraft, true, None, cx);
    }
    pub(crate) fn start_draft_with_collaboration(
        &mut self,
        collaboration_id: String,
        cx: &mut ModelCx<Self>,
    ) {
        let command = match self.default_project() {
            Some(project) => {
                self.remember_project(Some(project.id.clone()));
                Command::StartDraft {
                    project_id: project.id,
                    cwd: project.root,
                }
            }
            None => Command::StartScratchDraft,
        };
        let request = self.command(command, cx);
        cx.spawn_then(request, move |store, response, cx| match response {
            Ok(CommandResponse::SessionId(Some(id))) => {
                store.set_active_collaboration_for(id.clone(), collaboration_id);
                store.show_thread(id, cx);
            }
            Ok(_) => {}
            Err(error) => cx.emit(tcode_protocol::RuntimeNotification::Error(
                tcode_protocol::RuntimeError::External(error.message),
            )),
        });
    }
    pub(super) fn fall_back_to_draft(
        &mut self,
        project_id: String,
        cwd: PathBuf,
        cx: &mut ModelCx<Self>,
    ) {
        self.remember_project(Some(project_id.clone()));
        self.create_and_show(Command::StartDraft { project_id, cwd }, false, None, cx);
    }
    pub(super) fn fall_back_to_scratch_draft(&mut self, cx: &mut ModelCx<Self>) {
        self.create_and_show(Command::StartScratchDraft, false, None, cx);
    }

    pub(crate) fn start_draft_beside(&mut self, session_id: Option<&str>, cx: &mut ModelCx<Self>) {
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
    fn create_and_show(
        &mut self,
        command: Command,
        asked: bool,
        beside: Option<(String, String)>,
        cx: &mut ModelCx<Self>,
    ) {
        self.creation_request_generation = self.creation_request_generation.wrapping_add(1);
        let request_generation = self.creation_request_generation;
        let selection_generation = self.selection_generation;
        self.draft_fallback_pending = true;
        let request = self.command(command, cx);
        cx.spawn_then(request, move |store, response, cx| {
            let created = match response {
                Ok(CommandResponse::SessionId(id)) => id,
                Ok(_) => None,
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
    }
    pub fn set_draft_text(&self, session_id: String, text: String, cx: &mut ClientUi) -> Task<()> {
        let ack = self
            .host
            .command(Command::SetDraftText { session_id, text });
        let (link, refused) = (self.host.clone(), self.refused.clone());
        cx.spawn(async move |_| Self::report_if_refused(link, refused, false, ack).await)
    }
    dispatch_intents! {
        pub fn set_draft_workspace_for(session_id: String, mode: WorkspaceMode) => SetDraftWorkspace { session_id, mode };
        pub fn run_git_action_for(session_id: String, action: GitAction, message: Option<String>, included: Option<Vec<String>>, feature_branch: Option<String>) => RunGitAction { session_id, action, message, included, feature_branch };
        pub fn retry_git_action(request: tcode_protocol::GitActionRequest) => RunGitAction {
            session_id: request.session_id,
            action: request.action,
            message: request.message,
            included: request.included,
            feature_branch: request.feature_branch,
        };
        pub fn load_branches_for(session_id: String) => LoadBranches { session_id };
        pub fn checkout_branch_for(session_id: String, branch: String) => CheckoutBranch { session_id, branch };
    }
    pub fn cycle_project_sort(&mut self, cx: &mut ModelCx<Self>) {
        self.dispatch(Command::CycleProjectSort);
        self.local_settings_changed(cx);
    }
}

impl WorkspaceStore {
    fn dispatch_terminal(&mut self, command: Command, cx: &mut ModelCx<Self>) {
        self.dispatch(command);
        cx.emit(StoreChange {
            topic: TopicKind::Terminal,
        });
        cx.changed();
    }
    pub fn toggle_terminal_panel_for(&mut self, session_id: String, cx: &mut ModelCx<Self>) {
        if !self.space_allows(|policy| policy.terminals) {
            return;
        }
        let opening = !self
            .thread_conversation_ui(Some(&session_id))
            .is_some_and(|ui| ui.terminal_open);
        if let Some(ui) = self.thread_conversation_ui_mut(Some(&session_id)) {
            ui.terminal_open = opening;
        }
        self.dispatch_terminal(
            if opening {
                Command::ToggleTerminalPanel { session_id }
            } else {
                Command::CloseTerminalPanel { session_id }
            },
            cx,
        );
    }
    pub fn show_terminal_for(
        &mut self,
        session_id: String,
        terminal_id: u64,
        cx: &mut ModelCx<Self>,
    ) {
        if !self
            .thread_conversation_ui(Some(&session_id))
            .is_some_and(|ui| ui.terminal_open)
        {
            self.toggle_terminal_panel_for(session_id.clone(), cx);
        }
        self.activate_terminal_for(session_id, terminal_id);
    }
    pub fn close_terminal_panel_for(&mut self, session_id: String, cx: &mut ModelCx<Self>) {
        if let Some(ui) = self.thread_conversation_ui_mut(Some(&session_id)) {
            ui.terminal_open = false;
        }
        self.dispatch_terminal(Command::CloseTerminalPanel { session_id }, cx);
    }
    pub fn set_terminal_height_for(
        &mut self,
        session_id: String,
        height: f32,
        cx: &mut ModelCx<Self>,
    ) {
        if let Some(ui) = self.thread_conversation_ui_mut(Some(&session_id)) {
            ui.terminal_height = height;
        }
        self.dispatch_terminal(Command::SetTerminalHeight { session_id, height }, cx);
    }
    pub fn close_terminal_for(
        &mut self,
        session_id: String,
        terminal_id: u64,
        cx: &mut ModelCx<Self>,
    ) {
        let closes_drawer = self.thread_status(Some(&session_id), cx).is_some_and(
            |status| matches!(status.terminals.as_slice(), [tab] if tab.id == terminal_id),
        );
        if closes_drawer && let Some(ui) = self.thread_conversation_ui_mut(Some(&session_id)) {
            ui.terminal_open = false;
        }
        self.dispatch_terminal(
            Command::CloseTerminal {
                session_id,
                terminal_id,
            },
            cx,
        );
    }
    dispatch_intents! {
        pub fn restart_terminal_for(session_id: String, terminal_id: Option<u64>) => RestartTerminal { session_id, terminal_id };
        pub fn new_terminal_for(session_id: String) => NewTerminal { session_id };
        pub fn split_terminal_for(session_id: String, direction: TerminalSplitDirection) => SplitTerminal { session_id, direction };
        pub fn activate_terminal_for(session_id: String, terminal_id: u64) => ActivateTerminal { session_id, terminal_id };
        pub fn remove_terminal_context_for(session_id: String, context_id: u64) => RemoveTerminalContext { session_id, context_id };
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
}

impl WorkspaceStore {
    dispatch_intents! {
        pub fn refresh_provider_status() => RefreshProviderStatus;
        pub(crate) fn scan_usage() => ScanUsage;
        pub fn refresh_provider_usage() => RefreshProviderUsage;
        pub fn redeem_usage_reset(profile_id: String) => RedeemUsageReset { profile_id };
        pub fn check_provider_versions() => CheckProviderVersions;
        pub fn reload_provider() => ReloadProvider;
        pub fn refresh_host_credentials() => RefreshHostCredentials;
        pub fn set_host_token(host: String, token: Option<String>, email: Option<String>) => SetHostToken { host, token, email };
        pub fn set_profile_secret(profile_id: String, name: String, value: Option<String>) => SetProfileSecret { profile_id, name, value };
        pub fn create_third_party_profile(provider: ProviderKind, name: String, base_url: String, model: Option<String>, api_key: String, inherit_config: bool) => CreateThirdPartyProfile { provider, name, base_url, model, api_key, inherit_config };
        pub fn delete_profile(profile_id: String) => DeleteProfile { profile_id };
        pub fn start_provider_login(profile_id: String) => StartProviderLogin { profile_id };
        pub fn submit_provider_login_code(profile_id: String, code: String) => SubmitProviderLoginCode { profile_id, code };
        pub fn cancel_provider_login(profile_id: String) => CancelProviderLogin { profile_id };
        pub fn logout_provider(profile_id: String) => LogoutProvider { profile_id };
        pub fn update_providers(providers: Vec<ProviderKind>) => UpdateProviders { providers };
        pub fn cancel_provider_update() => CancelProviderUpdate;
        pub fn download_tcode_update() => DownloadTcodeUpdate;
        pub fn apply_tcode_update(idle: bool) => ApplyTcodeUpdate { idle };
        pub fn open_tcode_download() => OpenTcodeDownload;
        pub fn set_active_model_for(session_id: String, provider: ProviderKind, model: Option<String>, profile_id: Option<String>) => SetActiveModel { session_id, provider, model, profile_id };
        pub fn set_active_collaboration_for(session_id: String, collaboration_id: String) => SetActiveCollaboration { session_id, collaboration_id };
        pub fn set_active_option_for(session_id: String, id: String, value: Option<serde_json::Value>) => SetActiveOption { session_id, id, value };
    }
    command_intents! {
        pub fn verify_host_token(host: String, token: String, email: Option<String>) => VerifyHostToken { host, token, email };
        pub fn create_account_profile(provider: ProviderKind, name: String, inherit_config: bool) => CreateAccountProfile { provider, name, inherit_config };
    }
    pub fn check_tcode_update(&mut self) {
        self.dispatch(
            if self.host_takes(tcode_protocol::BuildVersion::checks_tcode_apart) {
                Command::CheckTcodeUpdate
            } else {
                Command::CheckProviderVersions
            },
        );
    }
    pub fn update_profile_settings(&mut self, profile_id: String, patch: ProfileSettingsPatch) {
        match patch {
            ProfileSettingsPatch::SetModelShown { model, shown }
                if !self.host_takes(tcode_protocol::BuildVersion::takes_model_switches) =>
            {
                let mut hidden_models = self
                    .profile_settings_with_edits_under_way(&profile_id)
                    .hidden_models;
                set_model_shown(&mut hidden_models, model, shown);
                self.dispatch(Command::UpdateProfileSettings {
                    profile_id,
                    patch: ProfileSettingsPatch::SetHiddenModels(hidden_models),
                });
                self.reload_provider();
            }
            patch => self.dispatch(Command::UpdateProfileSettings { profile_id, patch }),
        }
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
    pub fn remove_source_control_host(&mut self, host: String) {
        self.dispatch(Command::SetHostToken {
            host: host.clone(),
            token: None,
            email: None,
        });
        self.patch_settings(SettingsPatch::RemoveSourceControlHost { host });
    }
    pub fn toggle_favorite_model(
        &mut self,
        provider: agent::ProviderKind,
        profile_id: Option<String>,
        acp_agent_id: Option<String>,
        model: String,
        cx: &mut ModelCx<Self>,
    ) {
        self.dispatch(Command::ToggleFavoriteModel {
            provider,
            profile_id,
            acp_agent_id,
            model,
        });
        self.local_settings_changed(cx);
    }
}

impl WorkspaceStore {
    dispatch_intents! {
        pub fn refresh_acp_registry() => RefreshAcpRegistry;
        pub fn install_acp_agent(id: String) => InstallAcpAgent { id };
        pub fn cancel_acp_install(id: String) => CancelAcpInstall { id };
        pub fn remove_acp_agent(id: String) => RemoveAcpAgent { id };
        pub fn add_custom_acp_agent(name: String, command: String, args: Vec<String>) => AddCustomAcpAgent { name, command, args };
        pub fn update_acp_agent(id: String, patch: AcpAgentPatch) => UpdateAcpAgent { id, patch };
        pub fn set_active_acp_agent_for(session_id: String, id: String, model: Option<String>) => SetActiveAcpAgent { session_id, id, model };
        pub fn refresh_models(provider: agent::ProviderKind) => RefreshModels { provider };
        pub fn refresh_acp_catalog(id: String) => RefreshAcpCatalog { id };
    }
}

impl WorkspaceStore {
    dispatch_intents! {
        pub fn refresh_provider_plugins(profile_id: String, cwd: Option<PathBuf>) => RefreshProviderPlugins { profile_id, cwd };
        pub fn add_provider_marketplace(profile_id: String, source: String, cwd: Option<PathBuf>) => AddProviderMarketplace { profile_id, source, cwd };
        pub fn remove_provider_marketplace(profile_id: String, name: String, cwd: Option<PathBuf>) => RemoveProviderMarketplace { profile_id, name, cwd };
        pub fn resolve_plugin_challenge(op_id: RuntimeOperationId, accept: bool) => ResolvePluginChallenge { op_id, accept };
        pub fn stop_plugin_listing(profile_id: String) => StopPluginListing { profile_id };
        pub fn cancel_plugin_operation(profile_id: String) => CancelPluginOperation { profile_id };
    }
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
}
