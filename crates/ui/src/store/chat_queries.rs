use super::*;

impl WorkspaceStore {
    pub(crate) fn message_byline_for(
        &self,
        session_id: Option<&str>,
        entry_id: &str,
        cx: &App,
    ) -> Option<String> {
        let held = self
            .watched(session_id, Part::Timeline, cx)?
            .history
            .as_ref()?;
        let attribution = &held.attribution;
        if attribution.origins.get(entry_id) == Some(&tcode_core::session::MessageOrigin::Agent) {
            return Some(tr_s!("chat.from_orchestrator"));
        }
        let author = attribution.authors.get(entry_id)?;
        let own_id = self
            .client_host
            .as_ref()
            .and_then(|host| host.device_id().ok());
        let other = author.as_ref().map_or(!self.scope.is_full(), |author| {
            own_id.as_deref() != Some(author.device_id.as_str())
        });
        (attribution.distinct_authors.len() > 1 || other).then(|| {
            author
                .as_ref()
                .map(|author| author.name.clone())
                .unwrap_or_else(|| tr_s!("member.owner"))
        })
    }

    pub fn with_timeline_for<R>(
        &self,
        session_id: Option<&str>,
        read: impl FnOnce(&Timeline) -> R,
        cx: &App,
    ) -> Option<R> {
        self.thread_timeline(session_id, cx).map(read)
    }

    pub fn with_entries_for<R>(
        &self,
        session_id: Option<&str>,
        read: impl FnOnce(&Timeline) -> R,
        cx: &App,
    ) -> Option<R> {
        self.watched(session_id, Part::Entries, cx)?
            .timeline
            .as_ref()
            .map(read)
    }

    pub(crate) fn entries_revision_for(&self, session_id: Option<&str>, cx: &App) -> Option<u64> {
        Some(self.thread(session_id)?.watch(Part::Entries, cx))
    }

    pub(crate) fn timeline_revision_for(&self, session_id: Option<&str>, cx: &App) -> Option<u64> {
        Some(self.thread(session_id)?.watch(Part::Timeline, cx))
    }

    pub(crate) fn timeline_folds_for(&self, session_id: Option<&str>) -> u64 {
        self.thread(session_id).map_or(0, |thread| thread.folds)
    }

    pub(crate) fn pending_chat_turn(&self, session_id: &str) -> Option<usize> {
        let turn_offset = self.threads.get(session_id)?.turn_offset;
        self.pending_chat_turn
            .as_ref()
            .filter(|(id, _)| id == session_id)
            .and_then(|(_, turn)| turn.checked_sub(turn_offset))
    }

    pub(crate) fn take_pending_chat_turn(&mut self, session_id: &str, turn: usize) {
        let turn_offset = self
            .threads
            .get(session_id)
            .map_or(0, |thread| thread.turn_offset);
        if self.pending_chat_turn.as_ref() == Some(&(session_id.to_string(), turn + turn_offset)) {
            self.pending_chat_turn = None;
        }
    }

    pub fn draft_text_for(&self, session_id: Option<&str>, cx: &App) -> Option<&str> {
        let status = self
            .thread_status(session_id, cx)
            .filter(|status| status.draft)?;
        Some(
            self.index_replica
                .0
                .iter()
                .find(|meta| meta.id == status.session_id)
                .and_then(|meta| meta.draft_text.as_deref())
                .unwrap_or_default(),
        )
    }

    pub(crate) fn native_subagent_readonly_for(&self, session_id: Option<&str>, cx: &App) -> bool {
        self.thread_status(session_id, cx)
            .is_some_and(|status| status.conversation_read_only)
    }

    pub fn composer_state_for(&self, session_id: Option<&str>, cx: &App) -> ComposerState {
        let mut state = snapshots::composer_state(
            self.thread_status(session_id, cx),
            &self.settings_replica,
            &self.providers_replica,
        );
        state.space_policy = self.space_policy.clone();
        state
    }

    pub fn append_to_composer(&mut self, session_id: String, text: String, cx: &mut Context<Self>) {
        let pending = self.composer_appends.entry(session_id).or_default();
        if !pending.is_empty() {
            pending.push_str("\n\n");
        }
        pending.push_str(&text);
        cx.emit(StoreChange {
            topic: TopicKind::SessionStatus,
        });
        cx.notify();
    }

    pub fn composer_text_waiting_for(&self, session_id: Option<&str>, cx: &App) -> bool {
        self.thread_status(session_id, cx).is_some_and(|status| {
            self.composer_appends.contains_key(&status.session_id)
                || self.native_rewind_prefills.contains_key(&status.session_id)
        })
    }

    pub fn take_composer_append_for(
        &mut self,
        session_id: Option<&str>,
        cx: &App,
    ) -> Option<String> {
        let session_id = self.thread_status(session_id, cx)?.session_id.clone();
        self.composer_appends.remove(&session_id)
    }

    pub fn take_native_rewind_prefill_for(
        &mut self,
        session_id: Option<&str>,
        cx: &App,
    ) -> Option<RewindPrefill> {
        let session_id = self.thread_status(session_id, cx)?.session_id.clone();
        self.native_rewind_prefills.remove(&session_id)
    }

    pub fn with_terminal_workspace_for<R>(
        &self,
        session_id: Option<&str>,
        read: impl FnOnce(&TerminalWorkspace) -> R,
        cx: &App,
    ) -> Option<R> {
        let status = self.thread_status(session_id, cx)?;
        let workspace = TerminalWorkspace::from_replica(status, |id| self.client_terminal(id));
        Some(read(&workspace))
    }

    pub(crate) fn timeline_settled_for(&self, session_id: &str) -> bool {
        self.threads.get(session_id).is_some_and(|thread| {
            thread.timeline.is_some() && thread.status.is_some() && !thread.catching_up
        })
    }

    pub(crate) fn session_loading_for(&self, session_id: &str) -> bool {
        self.threads
            .get(session_id)
            .is_none_or(|thread| thread.timeline.is_none() || thread.status.is_none())
    }

    pub fn chat_active_session_for(
        &self,
        session_id: Option<&str>,
        cx: &App,
    ) -> Option<(String, PathBuf, bool)> {
        self.thread_status(session_id, cx)
            .map(|status| (status.title.clone(), status.cwd.clone(), status.draft))
            .or_else(|| {
                let id = session_id?;
                self.index_replica
                    .0
                    .iter()
                    .find(|meta| meta.id == id)
                    .map(|meta| (meta.title.clone(), meta.cwd.clone(), false))
            })
            .or_else(|| {
                (!self.delivery_messages_for(session_id, cx).is_empty())
                    .then(|| (tr_s!("chat.waiting_connection"), PathBuf::new(), false))
            })
    }

    pub fn chat_requested_model_for(&self, session_id: Option<&str>, cx: &App) -> Option<String> {
        self.thread_status(session_id, cx)
            .and_then(|status| status.requested_model.clone())
    }

    pub fn chat_turn_changes_for(
        &self,
        session_id: Option<&str>,
        turn: usize,
        cx: &App,
    ) -> (Vec<agent::FileChange>, agent::ChangeCompleteness) {
        self.with_timeline_for(
            session_id,
            |timeline| {
                timeline
                    .turns
                    .get(turn)
                    .and_then(|turn| turn.changes.as_ref())
                    .map(|changes| (changes.changes.clone(), changes.completeness))
            },
            cx,
        )
        .flatten()
        .unwrap_or((Vec::new(), agent::ChangeCompleteness::Partial))
    }

    pub fn chat_rewind_target_for(
        &self,
        session_id: Option<&str>,
        turn: usize,
        steer: Option<&str>,
        cx: &App,
    ) -> Option<RewindTarget> {
        let status = self
            .thread_status(session_id, cx)
            .filter(|_| !self.view_only)?;
        let mut rewind = status.rewind.clone()?;
        let absolute = self.absolute_turn_for(session_id, turn);
        let (checkpoint_id, later_turns, started, returns) = self.with_timeline_for(
            session_id,
            |timeline| {
                let returns = match steer {
                    None => timeline.rewind_return(turn, absolute),
                    Some(_) => timeline.left_session(turn).map(|_| None),
                }
                .map(|returns| {
                    returns.map(|to| {
                        let harness = self.harness_name(
                            to.session.acp_agent.as_deref(),
                            to.session.profile.as_deref(),
                            to.provider,
                        );
                        let left = (!to.harness_rewinds).then(|| to.session.id.clone());
                        (harness, left)
                    })
                });
                if returns == Some(None) {
                    return None;
                }
                let meta = timeline.turns.get(turn)?;
                let returns = returns.flatten();
                let left = returns.as_ref().and_then(|(_, left)| left.clone());
                let checkpoint = match steer {
                    None => left.or_else(|| meta.provider_checkpoint_id.clone()),
                    Some(steer) => meta
                        .steer_checkpoints
                        .iter()
                        .find(|(id, _)| id == steer)
                        .map(|(_, checkpoint)| checkpoint.clone()),
                }?;
                let opened: HashSet<usize> = timeline
                    .entries
                    .iter()
                    .filter(|entry| {
                        entry.turn >= turn
                            && matches!(
                                entry.content,
                                tcode_core::session::EntryContent::Item(
                                    agent::ItemContent::UserMessage { .. }
                                )
                            )
                    })
                    .map(|entry| entry.turn)
                    .collect();
                let later = opened.len() - usize::from(steer.is_some() && opened.contains(&turn));
                Some((
                    checkpoint,
                    later,
                    meta.start_ts,
                    returns.map(|(harness, _)| harness),
                ))
            },
            cx,
        )??;
        if returns.is_some() {
            rewind = tcode_protocol::RewindStatus {
                modes: vec![tcode_core::session::RewindReturn::MODE],
                first_turn_conversation: true,
                steer_targets: false,
                later_history: agent::LaterHistory::Truncated,
                preview: agent::RewindPreviewKind::None,
                restores_command_edits: false,
                ..rewind
            };
        }
        let modes: Vec<agent::RewindMode> = rewind
            .modes
            .iter()
            .copied()
            .filter(|&mode| rewind.offers(mode, absolute, steer.is_some()))
            .collect();
        if modes.is_empty() {
            return None;
        }
        let since = started.map(|ms| ms / 1000);
        let delegated_after = self
            .index_replica
            .0
            .iter()
            .filter(|meta| {
                meta.parent_session_id.as_deref() == Some(status.session_id.as_str())
                    && since.is_some_and(|since| meta.created_at >= since)
            })
            .count();
        let returning = returns.is_some();
        let harness = returns.unwrap_or_else(|| self.harness_name_for(session_id, cx));
        Some(RewindTarget {
            returns: returning,
            in_progress: rewind
                .pending
                .as_ref()
                .is_some_and(|pending| !pending.undo && pending.checkpoint_id == checkpoint_id),
            checkpoint_id,
            modes,
            later_turns,
            delegated_after,
            queued: status.queued_messages.len(),
            turn_running: status.activity.turn_running,
            worktree: status.worktree.is_some(),
            harness,
            rewind,
        })
    }

    pub fn chat_fork_target_for(
        &self,
        session_id: Option<&str>,
        turn: usize,
        cx: &App,
    ) -> Option<ForkTarget> {
        let fork = self
            .thread_status(session_id, cx)
            .filter(|_| !self.view_only)?
            .fork_at?;
        let checkpoint_id = self.with_timeline_for(
            session_id,
            |timeline| {
                if fork.left_only && timeline.left_session(turn).is_none() {
                    return None;
                }
                timeline.fork_edge(turn)?;
                Some(timeline.turns[turn].provider_checkpoint_id.clone())
            },
            cx,
        )??;
        Some(ForkTarget {
            turn: self.absolute_turn_for(session_id, turn),
            checkpoint_id,
            blocked: fork.blocked,
        })
    }

    pub(crate) fn client_id(&self) -> &str {
        self.preview.client_id()
    }

    pub fn harness_name_for(&self, session_id: Option<&str>, cx: &App) -> String {
        let Some(status) = self.thread_status(session_id, cx) else {
            return tr_s!("providers.harness.unnamed");
        };
        self.harness_name(
            status.acp_agent_id.as_deref(),
            status.requested_profile_id.as_deref(),
            status.provider,
        )
    }

    pub fn harness_name_of(&self, meta: &SessionMeta) -> String {
        self.harness_name(
            meta.acp_agent_id.as_deref(),
            meta.profile_id.as_deref(),
            meta.provider,
        )
    }

    pub(super) fn harness_name(
        &self,
        acp_agent_id: Option<&str>,
        profile_id: Option<&str>,
        provider: agent::ProviderKind,
    ) -> String {
        acp_agent_id
            .and_then(|id| self.installed_acp_agent(id))
            .map(|agent| agent.name)
            .unwrap_or_else(|| {
                self.provider_profile_display_name(
                    profile_id
                        .unwrap_or(tcode_core::settings::Settings::builtin_profile_id(provider)),
                )
            })
    }

    pub fn preview_rewind_for(
        &self,
        session_id: String,
        turn: usize,
        steer: Option<String>,
        checkpoint_id: String,
        mode: agent::RewindMode,
        cx: &mut App,
    ) -> Task<Result<agent::RewindPreviewResult, String>> {
        let command = self.command(
            Command::PreviewRewind {
                turn: self.absolute_turn_for(Some(&session_id), turn),
                session_id,
                steer,
                checkpoint_id: Some(checkpoint_id),
                mode,
            },
            cx,
        );
        cx.spawn(async move |_| match command.await {
            Ok(CommandResponse::RewindPreview(result)) => Ok(result),
            Ok(other) => Err(format!("unexpected answer {other:?}")),
            Err(error) => Err(error.message),
        })
    }

    pub fn ask_side_question_for(
        &self,
        session_id: String,
        question: String,
        cx: &mut App,
    ) -> Task<Result<agent::SideAnswer, tcode_protocol::ProtocolError>> {
        let command = self.command(
            Command::AskSideQuestion {
                session_id,
                question,
            },
            cx,
        );
        cx.spawn(async move |_| match command.await {
            Ok(CommandResponse::SideAnswer(answer)) => Ok(answer),
            Ok(other) => Err(tcode_protocol::ProtocolError::new(
                "side_question_failed",
                format!("unexpected answer {other:?}"),
            )),
            Err(error) => Err(error),
        })
    }

    pub fn chat_git_controls_for(
        &self,
        session_id: Option<&str>,
        cx: &App,
    ) -> Option<(QuickAction, Vec<MenuItem>)> {
        if self.view_only() {
            return None;
        }
        let git = self.thread_git(session_id, cx)?;
        let remote = self.space_allows(|policy| policy.git_remote);
        git.status.as_ref().map(|status| {
            if remote {
                (quick_action(status, git.busy), menu_items(status, git.busy))
            } else {
                tcode_core::git::local_controls(status, git.busy)
            }
        })
    }

    pub fn chat_git_error_for(&self, session_id: Option<&str>, cx: &App) -> Option<String> {
        self.thread_git(session_id, cx)?.error.clone()
    }

    pub fn generate_commit_message_for(
        &self,
        session_id: Option<&str>,
        included: Option<Vec<String>>,
        cx: &mut App,
    ) -> Task<Result<String, String>> {
        extract_query!(
            self,
            Query::GenerateCommitMessage { session_id: session_id.unwrap_or_default().to_owned(), included },
            QueryResponse::CommitMessage(message) => message,
            "commit-message",
            cx
        )
    }

    pub(crate) fn thread_turn_marks(
        &self,
        session_id: &str,
        cx: &mut App,
    ) -> Task<Result<Vec<tcode_core::turn_marks::TurnMark>, String>> {
        extract_query!(
            self,
            Query::ThreadTurnMarks { session_id: session_id.to_owned() },
            QueryResponse::ThreadTurnMarks(marks) => marks,
            "turn-marks",
            cx
        )
    }

    pub fn absolute_turn_for(&self, session_id: Option<&str>, local: usize) -> usize {
        local
            + self
                .thread(session_id)
                .map_or(0, |thread| thread.turn_offset)
    }

    pub fn session_plan_for(&self, session_id: Option<&str>, cx: &App) -> Option<&SessionPlan> {
        self.watched(session_id, Part::Status, cx)?.plan.as_ref()
    }

    pub fn session_status_for(&self, session_id: Option<&str>, cx: &App) -> Option<&SessionStatus> {
        self.thread_status(session_id, cx)
    }

    pub(crate) fn stop_seen(
        &self,
        session_id: Option<&str>,
        task: Option<&str>,
        cx: &App,
    ) -> Option<Instant> {
        let thread = self.watched(session_id, Part::Status, cx)?;
        let (_, seen) = thread.stops_seen.get(&task.map(str::to_owned))?;
        Some(*seen)
    }
}
