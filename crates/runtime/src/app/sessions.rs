use super::*;
use tcode_core::control::WatchEvent;

enum DraftModel {
    Native(ProviderKind, String, Option<String>),
    Acp(String, Option<String>),
}

pub(super) fn preferred_visible_model<'a>(
    models: &'a [ModelSpec],
    hidden: &[String],
) -> Option<&'a str> {
    models
        .iter()
        .filter(|model| !hidden.contains(&model.id))
        .min_by_key(|model| !model.is_default)
        .map(|model| model.id.as_str())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SettleEffects {
    pub provider_detached: bool,
    pub pull_request_watches_ended: usize,
    pub terminals_checked: usize,
    pub unpinned: bool,
    pub input_closed: bool,
}

#[derive(Default)]
pub struct ResidentSessions {
    pub live: RevisionedMap<ActiveSession>,
    pub(super) parked: RevisionedMap<ActiveSession>,
}
impl ResidentSessions {
    pub(crate) fn resident(&self, id: &str) -> Option<&ActiveSession> {
        self.live.get(id).or_else(|| self.parked.get(id))
    }
    pub(super) fn resident_mut(&mut self, id: &str) -> Option<&mut ActiveSession> {
        self.live.get_mut(id).or_else(|| self.parked.get_mut(id))
    }
    pub(super) fn park(&mut self, session: ActiveSession) {
        self.parked.insert(session.meta.id.clone(), session);
    }
    pub(super) fn take_parked(&mut self, id: &str) -> Option<ActiveSession> {
        self.parked.remove(id)
    }
    pub(super) fn ids(&self) -> impl Iterator<Item = &str> {
        self.live
            .keys()
            .chain(self.parked.keys())
            .map(String::as_str)
    }
    pub(super) fn values(&self) -> impl Iterator<Item = &ActiveSession> {
        self.live.values().chain(self.parked.values())
    }
    pub(super) fn values_mut(&mut self) -> impl Iterator<Item = &mut ActiveSession> {
        self.live.values_mut().chain(self.parked.values_mut())
    }
    pub(super) fn touched_since(&self, revision: u64) -> impl Iterator<Item = &str> {
        self.live
            .touched_since(revision)
            .chain(self.parked.touched_since(revision))
    }
}

const DELETED_DRAFTS_KEPT: usize = 8;

fn busy_work(session: &ActiveSession) -> Vec<&'static str> {
    let running = session.background_work();
    let subagents = if running == 0 {
        0
    } else {
        session
            .background_statuses()
            .iter()
            .filter(|status| !status.ended && status.task.kind == agent::BackgroundKind::Agent)
            .count()
    };
    [
        (session.has_live_run(), "a running turn"),
        (subagents > 0, "a running subagent"),
        (running > subagents, "background work"),
        (
            !session.timeline.pending_approvals.is_empty(),
            "a pending approval",
        ),
        (
            session
                .timeline
                .pending_user_input
                .as_ref()
                .is_some_and(|input| input.delivery.is_blocking()),
            "a question waiting for its answer",
        ),
    ]
    .into_iter()
    .filter_map(|(holds, what)| holds.then_some(what))
    .collect()
}

impl AppState {
    pub(super) fn advance_decision_revision(&mut self, id: &str) {
        let revision = self.decision_revisions.entry(id.to_owned()).or_default();
        *revision = revision
            .checked_add(1)
            .expect("thread decision revision overflow");
    }

    pub(super) fn decision_revision(&self, id: &str) -> u64 {
        self.decision_revisions.get(id).copied().unwrap_or(0)
    }

    pub(crate) fn subscribe(
        &mut self,
        subscription: &tcode_protocol::Subscription,
        cx: &mut HostCx,
    ) {
        if self.subscriptions.insert(subscription.topic.clone()) {
            match &subscription.topic {
                Topic::SessionStatus { session_id }
                | Topic::SessionPlan { session_id }
                | Topic::SessionEvents { session_id }
                | Topic::GitStatus { session_id } => self.select_session(session_id, cx),
                Topic::Terminal { terminal_id } => {
                    self.refresh_terminal_projection(*terminal_id, cx);
                }
                Topic::CommandOutput { .. } => self.open_command_output(&subscription.topic),
                Topic::Preview { client } => self.preview_client_subscribed(client, cx),
                Topic::DevServers { .. } => self.dev_servers_subscribed(cx),
                Topic::Dictation { dictation_id } => self.start_dictation(dictation_id, cx),
                _ => {}
            }
        }
        if subscription.topic == Topic::DiskUsage {
            self.disk_usage_subscribed(cx);
        }
    }

    pub(crate) fn unsubscribe(
        &mut self,
        subscription: &tcode_protocol::Subscription,
        cx: &mut HostCx,
    ) {
        self.subscriptions.remove(&subscription.topic);
        if let Topic::CommandOutput { .. } = &subscription.topic {
            self.close_command_output(&subscription.topic);
        }
        if let Topic::Preview { client } = &subscription.topic {
            self.preview_client_unsubscribed(client, cx);
        }
        if let Topic::Dictation { dictation_id } = &subscription.topic {
            self.end_dictation(dictation_id);
        }
        if let Topic::SpaceIndex { space_id } = &subscription.topic {
            self.space_scopes.remove(space_id);
            if let Some(archive) = self.space_archives.remove(space_id) {
                self.space_archive_revisions
                    .insert(space_id.clone(), archive.revision);
            }
        }
        let session_id = match &subscription.topic {
            Topic::SessionStatus { session_id }
            | Topic::SessionPlan { session_id }
            | Topic::SessionEvents { session_id }
            | Topic::GitStatus { session_id } => session_id,
            _ => return,
        };
        if !self.subscriptions.iter().any(|topic| match topic {
            Topic::SessionStatus { session_id: id }
            | Topic::SessionPlan { session_id: id }
            | Topic::SessionEvents { session_id: id }
            | Topic::GitStatus { session_id: id } => id == session_id,
            _ => false,
        }) {
            self.park_active(session_id, cx);
        }
        self.settle_self_if_due(session_id, cx);
    }

    pub(super) fn assemble_user_message(
        &mut self,
        target_id: &str,
        text: String,
        attachment_paths: Vec<PathBuf>,
        cx: &mut HostCx,
    ) -> Option<(String, Vec<Attachment>)> {
        let attachments = match read_attachments(attachment_paths) {
            Ok(attachments) => attachments,
            Err(error) => {
                self.report_error(RuntimeError::External(error), cx);
                return None;
            }
        };
        let terminal_contexts = self
            .terminals_of(target_id)
            .map(|workspace| workspace.contexts.as_slice())
            .unwrap_or_default();
        let text = append_terminal_contexts_to_prompt(&text, terminal_contexts);
        let text = append_review_comments_to_prompt(&text, self.review_comments(target_id));
        Some((text, attachments))
    }

    pub(super) fn clear_consumed_draft_context(&mut self, target_id: &str, cx: &mut HostCx) {
        self.clear_terminal_contexts(target_id);
        self.clear_review_comments(target_id, cx);
    }

    pub fn cycle_project_sort(&mut self, cx: &mut HostCx) {
        let mut settings = self.settings.clone();
        settings.project_sort = settings.project_sort.next();
        self.update_settings(settings, cx);
    }

    pub fn set_project_icon(
        &mut self,
        project_id: &str,
        png: Option<Vec<u8>>,
        cx: &mut HostCx,
    ) -> std::io::Result<()> {
        let project = self
            .projects
            .iter_mut()
            .find(|p| p.id == project_id)
            .ok_or_else(|| std::io::Error::other("unknown project"))?;
        let path = if let Some(png) = png {
            let path = self
                .store
                .root()
                .join("project-icons")
                .join(format!("{}.png", uuid::Uuid::new_v4()));
            tcode_services::project_icons::save_override(&path, &png)?;
            Some(path)
        } else {
            None
        };
        let refresh_default = path.is_none() && project.icon_path.is_none();
        project.icon_path = path;
        let project = project.clone();
        if refresh_default {
            cx.emit_domain(
                Topic::Index,
                ServerEvent::IndexUpsertProject(project.clone()),
            );
        }
        self.enqueue_store_write(StoreWrite::UpsertProject(project), cx);
        Ok(())
    }

    pub(super) fn require_project(&self, id: &str) -> Result<Project, ProtocolError> {
        self.projects
            .iter()
            .find(|project| project.id == id)
            .cloned()
            .ok_or_else(unknown_project)
    }

    pub fn create_project(
        &mut self,
        root: PathBuf,
        cx: &mut HostCx,
    ) -> Result<String, ProtocolError> {
        let root = self
            .user_directories
            .resolve_host_path(&root)
            .map_err(|error| {
                let message = match error.kind() {
                    std::io::ErrorKind::InvalidInput => {
                        format!("{} is not an absolute path on this host", root.display())
                    }
                    _ => error.to_string(),
                };
                ProtocolError::new("invalid_project_root", message)
            })?;
        if let Some(existing) = self.projects.iter().find(|p| p.root == root) {
            return Ok(existing.id.clone());
        }
        if !root.is_dir() {
            return Err(ProtocolError::new(
                "invalid_project_root",
                format!("{} is not a directory on this host", root.display()),
            ));
        }
        let project = Project::from_root(root);
        let id = project.id.clone();
        self.register_project(project, cx);
        Ok(id)
    }

    pub(super) fn register_project(&mut self, mut project: Project, cx: &mut HostCx) {
        project.quick_chat =
            self.user_directories.scratch_root().ok().as_ref() == Some(&project.root);
        self.enqueue_store_write(StoreWrite::UpsertProject(project.clone()), cx);
        self.projects.push(project);
    }

    pub fn set_project_root(
        &mut self,
        project_id: &str,
        root: PathBuf,
        move_files: bool,
        cx: &mut HostCx,
    ) -> HostTask<Result<(), ProtocolError>> {
        let outcome = self.prepare_project_root_change(project_id, &root, move_files, cx);
        let host = cx.clone();
        let project_id = project_id.to_string();
        cx.spawn_background(async move {
            let (old_root, worktrees) = outcome?;
            let destination = root.clone();
            let changed = host
                .unblock(move || {
                    if move_files {
                        tcode_services::fs_tree::move_tree(&old_root, &destination)?;
                    } else if !destination.is_dir() {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            format!("{} is not a directory on this host", destination.display()),
                        ));
                    }
                    Ok(tcode_services::worktree::repair(&destination, &worktrees))
                })
                .await;
            let repaired = changed.map_err(project_root_error)?;
            host.enqueue_or_closed(
                move |app, cx| {
                    if let Err(error) = repaired {
                        app.report_error(RuntimeError::External(error.to_string()), cx);
                    }
                    app.apply_project_root(&project_id, root, cx)
                },
                "Host stopped before the project root changed.",
            )
            .await?
        })
    }

    fn prepare_project_root_change(
        &mut self,
        project_id: &str,
        root: &Path,
        move_files: bool,
        cx: &mut HostCx,
    ) -> Result<(PathBuf, Vec<PathBuf>), ProtocolError> {
        let project = self.require_project(project_id)?;
        if !root.is_absolute() {
            return Err(ProtocolError::new(
                "invalid_project_root",
                format!("{} is not an absolute path on this host", root.display()),
            ));
        }
        let old_root = project.root;
        if move_files && root.starts_with(&old_root) {
            return Err(ProtocolError::new(
                "invalid_project_root",
                format!(
                    "cannot move {} into itself at {}",
                    old_root.display(),
                    root.display()
                ),
            ));
        }
        let in_project = |meta: &SessionMeta| {
            meta.project_id.as_deref() == Some(project_id) || meta.cwd.starts_with(&old_root)
        };
        let resident_ids: Vec<String> = self
            .residents
            .values()
            .filter(|active| in_project(&active.meta))
            .map(|active| active.meta.id.clone())
            .collect();
        if resident_ids.iter().any(|id| {
            self.resident(id)
                .is_some_and(|active| active.has_work() && !active.queue_stranded())
        }) {
            return Err(ProtocolError::new(
                "project_busy",
                "A thread of this project is still running; wait for it to finish.",
            ));
        }
        for id in &resident_ids {
            if self.resident(id).is_some_and(ActiveSession::queue_stranded) {
                continue;
            }
            self.stop_resident(id, cx);
        }
        let worktrees = self
            .sessions
            .iter()
            .filter(|meta| in_project(meta))
            .flat_map(SessionMeta::owned_worktree_paths)
            .collect();
        Ok((old_root, worktrees))
    }

    fn apply_project_root(
        &mut self,
        project_id: &str,
        root: PathBuf,
        cx: &mut HostCx,
    ) -> Result<(), ProtocolError> {
        let project = self.require_project(project_id)?;
        let old_root = project.root.clone();
        let absorbing = self
            .projects
            .iter()
            .find(|other| other.root == root && other.id != project_id)
            .map(|other| other.id.clone());
        let metas: Vec<SessionMeta> = self
            .sessions
            .iter()
            .filter(|meta| {
                meta.project_id.as_deref() == Some(project_id) || meta.cwd.starts_with(&old_root)
            })
            .cloned()
            .collect();
        let mut stranded = Vec::new();
        for mut meta in metas {
            let mut moved = None;
            if let Some(cwd) = rebase_path(&meta.cwd, &old_root, &root) {
                if meta.cwd != cwd {
                    moved = move_meta(&mut meta, cwd);
                }
                if self
                    .resident(&meta.id)
                    .is_some_and(ActiveSession::queue_stranded)
                {
                    stranded.push(meta.clone());
                }
            }
            for worktree in meta
                .worktree
                .iter_mut()
                .chain(meta.other_worktrees.iter_mut().map(|owned| &mut owned.info))
            {
                if let Some(path) = rebase_path(&worktree.root_project_path, &old_root, &root) {
                    worktree.root_project_path = path;
                }
            }
            if let Some(target) = &absorbing
                && meta.project_id.as_deref() == Some(project_id)
            {
                meta.project_id = Some(target.clone());
            }
            if let Some(resident) = self.resident_mut(&meta.id) {
                resident.meta.cwd = meta.cwd.clone();
                resident.meta.worktree = meta.worktree.clone();
                resident.meta.other_worktrees = meta.other_worktrees.clone();
                resident.meta.project_id = meta.project_id.clone();
                resident.meta.moved_from = meta.moved_from.clone();
                resident.meta.resume_cursor = meta.resume_cursor.clone();
                resident.meta.pending_fork = meta.pending_fork.clone();
                resident.meta.dual = meta.dual.clone();
                resident.settle_standby();
            }
            self.persist_meta(&meta, cx);
            if let Some(moved) = moved {
                self.record_event(&meta.id, &moved, cx);
            }
        }
        match absorbing {
            Some(target_id) => {
                let target = self
                    .projects
                    .iter_mut()
                    .find(|other| other.id == target_id)
                    .expect("absorbing project was just found");
                for (key, value) in &project.permission_defaults {
                    target
                        .permission_defaults
                        .entry(key.clone())
                        .or_insert_with(|| value.clone());
                }
                if target.icon_path.is_none() {
                    target.icon_path = project.icon_path.clone();
                }
                let target = target.clone();
                self.enqueue_store_write(StoreWrite::UpsertProject(target), cx);
                let draft_destination =
                    ConversationDestination::ProjectDraft(project_id.to_string());
                self.terminal_workspaces.remove(&draft_destination);
                self.enqueue_store_write(StoreWrite::RemoveProject(project_id.to_string()), cx);
                self.settings
                    .collapsed_projects
                    .retain(|id| id != project_id);
                self.persist_settings(cx);
                self.projects.retain(|other| other.id != project_id);
                self.replace_external_import_status(project_id, None, cx);
            }
            None => {
                let project = self
                    .projects
                    .iter_mut()
                    .find(|other| other.id == project_id)
                    .expect("project was just found");
                if project.name == project_name_from_root(&old_root) {
                    project.name = project_name_from_root(&root);
                }
                project.quick_chat =
                    self.user_directories.scratch_root().ok().as_ref() == Some(&root);
                project.root = root;
                let project = project.clone();
                self.enqueue_store_write(StoreWrite::UpsertProject(project), cx);
            }
        }
        for meta in stranded {
            self.ensure_session_started(&meta.id, cx);
            self.refresh_git_status(&meta.id, cx);
            self.refresh_session_git_branch(meta.id, meta.cwd, cx);
        }
        Ok(())
    }

    pub fn move_session(
        &self,
        session_id: String,
        project_id: String,
        cwd: Option<PathBuf>,
        cx: &HostCx,
    ) -> HostTask<Result<(), ProtocolError>> {
        let root = self
            .projects
            .iter()
            .find(|project| project.id == project_id)
            .map(|project| project.root.clone());
        let host = cx.clone();
        cx.spawn_background(async move {
            let root = root.ok_or_else(unknown_project)?;
            let cwd = host.unblock(move || project_directory(&root, cwd)).await?;
            host.enqueue_or_closed(
                move |app, cx| app.move_session_by(&session_id, &project_id, cwd, false, cx),
                "Host stopped before moving the thread.",
            )
            .await?
        })
    }

    pub(super) fn move_session_by(
        &mut self,
        session_id: &str,
        project_id: &str,
        cwd: PathBuf,
        by_own_turn: bool,
        cx: &mut HostCx,
    ) -> Result<(), ProtocolError> {
        let resident_meta = self
            .resident(session_id)
            .map(|session| session.meta.clone());
        let Some(mut meta) = resident_meta.or_else(|| self.find_meta(session_id)) else {
            return Err(ProtocolError::new(
                "unknown_session",
                "This thread is no longer available on the host.",
            ));
        };
        let project = self.require_project(project_id)?;
        if self.project_moving(project_id) || self.thread_moving(session_id) {
            return Err(crate::app::machines::moves::project_moving());
        }
        if meta.archived_at.is_some() {
            return Err(ProtocolError::new(
                "archived_session",
                "Unarchive this thread before moving it.",
            ));
        }
        if self
            .resident(session_id)
            .is_some_and(|session| session.draft)
        {
            return Err(ProtocolError::new(
                "draft_session",
                "An unsent draft is not a thread yet; start it in the other project instead.",
            ));
        }
        if Self::conversation_read_only(&meta) {
            return Err(ProtocolError::new(
                "read_only_session",
                "A native subagent's mirror cannot be moved.",
            ));
        }
        if meta.worktree.is_some() {
            return Err(ProtocolError::new(
                "worktree_session",
                "This thread runs in its own worktree; move the worktree's branch instead.",
            ));
        }
        if meta.project_id.as_deref() == Some(project_id) && meta.cwd == cwd {
            return Ok(());
        }
        if !by_own_turn && self.thread_busy(session_id) {
            return Err(ProtocolError::new(
                "thread_busy",
                "This thread is busy; wait for it to finish before moving it.",
            ));
        }

        meta.project_id = Some(project.id.clone());
        self.apply_session_move(meta, cwd, by_own_turn, cx);
        Ok(())
    }

    pub(super) fn apply_session_move(
        &mut self,
        mut meta: SessionMeta,
        cwd: PathBuf,
        by_own_turn: bool,
        cx: &mut HostCx,
    ) {
        let moved = move_meta(&mut meta, cwd);
        let session_id = &meta.id;
        meta.updated_at = cx.clock().unix_secs();
        if !by_own_turn && moved.is_none() {
            self.detach_provider_to_idle(session_id, cx);
        }
        if let Some(resident) = self.resident_mut(session_id) {
            resident.meta = meta.clone();
            resident.settle_standby();
            resident.git_branch = None;
            resident.branches.clear();
        }
        self.persist_meta(&meta, cx);
        if let Some(moved) = moved {
            self.record_event(session_id, &moved, cx);
        }
        if self.resident(session_id).is_some() {
            self.refresh_session_git_branch(meta.id.clone(), meta.cwd.clone(), cx);
            self.refresh_git_status(session_id, cx);
        }
    }

    pub(super) fn follow_native_move(
        &mut self,
        session_id: &str,
        cwd: &Path,
        cx: &mut HostCx,
    ) -> bool {
        let Some(session) = self
            .resident_mut(session_id)
            .filter(|session| session.meta.cwd != cwd)
        else {
            return false;
        };
        let meta = &mut session.meta;
        if let Some(own) = meta.worktree.take() {
            meta.other_worktrees
                .push(tcode_core::project::OwnedWorktree {
                    path: meta.cwd.clone(),
                    info: own,
                });
        }
        if let Some(index) = meta
            .other_worktrees
            .iter()
            .position(|owned| owned.path == cwd)
        {
            meta.worktree = Some(meta.other_worktrees.remove(index).info);
        }
        meta.cwd = cwd.to_path_buf();
        meta.updated_at = cx.clock().unix_secs();
        if let Some(dual) = &mut meta.dual {
            dual.directory_changed(true);
        }
        session.settle_standby();
        session.live_cwd = cwd.to_path_buf();
        session.git_branch = None;
        session.branches.clear();
        let meta = session.meta.clone();
        self.persist_meta(&meta, cx);
        self.refresh_session_git_branch(meta.id, meta.cwd, cx);
        self.refresh_git_status(session_id, cx);
        true
    }

    pub fn create_new_project(
        &self,
        name: String,
        parent: Option<String>,
        cx: &HostCx,
    ) -> HostTask<Result<String, ProtocolError>> {
        let directories = self.user_directories.clone();
        let parent = parent.unwrap_or_else(|| self.settings.new_project_dir().to_owned());
        let task = cx.unblock(move || directories.new_project_root(&parent, &name));
        let host = cx.clone();
        cx.spawn_background(async move {
            let root = task.await.map_err(project_directory_error)?;
            host.enqueue_or_closed(
                move |app, cx| app.create_project(root, cx),
                "Host stopped before creating the project.",
            )
            .await?
        })
    }

    pub fn start_scratch_draft(&self, cx: &HostCx) -> HostTask<Result<String, ProtocolError>> {
        let directories = self.user_directories.clone();
        let today = cx.clock().today();
        let task = cx.unblock(move || directories.scratch_directory(today));
        let host = cx.clone();
        cx.spawn_background(async move {
            let (root, cwd) = task.await.map_err(project_directory_error)?;
            host.enqueue_or_closed(
                move |app, cx| {
                    let project_id = app.create_project(root, cx)?;
                    app.start_draft(project_id, cwd, cx)
                },
                "Host stopped before creating the project.",
            )
            .await?
        })
    }

    pub fn scan_external_history(&self, executor: &HostCx) -> HostTask<ExternalHistory> {
        let exclude: Vec<_> = self
            .projects
            .iter()
            .map(|project| project.root.clone())
            .collect();
        let sessions = self.sessions.clone();
        let roots = ExternalRoots::in_config_dirs(
            history_dirs(&self.settings, ProviderKind::ClaudeCode),
            history_dirs(&self.settings, ProviderKind::Codex),
        );
        executor.unblock(move || {
            let known = existing_external_ids(&sessions);
            let mut history = scan_recent_dirs(&roots, &exclude);
            for dir in &mut history.dirs {
                dir.threads
                    .retain(|thread| !known.contains(&thread.external_id));
            }
            history.dirs.retain(|dir| !dir.threads.is_empty());
            history
        })
    }

    pub fn start_external_import(
        &mut self,
        project_id: &str,
        threads: Vec<ExternalThread>,
        cx: &mut HostCx,
    ) -> Result<bool, ProtocolError> {
        let Some(project) = self
            .projects
            .iter()
            .find(|project| project.id == project_id)
            .cloned()
        else {
            return Ok(false);
        };
        if let Some(status) = self.external_imports.get(project_id)
            && matches!(status.state, ExternalImportState::Progress { .. })
        {
            return Err(ProtocolError::new(
                "import_in_progress",
                format!("an import is already running for project {project_id}"),
            ));
        }
        let run_id = self.next_import_run_id;
        self.next_import_run_id += 1;
        let total = threads.len();
        let tool = threads
            .first()
            .map(|thread| thread.source.display_name().to_string())
            .unwrap_or_default();
        self.replace_external_import_status(
            project_id,
            Some(ExternalImportStatus {
                run_id,
                state: ExternalImportState::Progress {
                    done: 0,
                    total,
                    tool,
                },
            }),
            cx,
        );

        let store = self.store.clone();
        let metas = self.sessions.clone();
        let id = project_id.to_string();
        let updates = cx.clone();
        cx.unblock(move || {
            let mut imported = 0;
            let mut skipped = 0;
            let mut failed = Vec::new();
            let mut existing = existing_external_ids(&metas);
            for (index, thread) in threads.into_iter().enumerate() {
                let tool = thread.source.display_name().to_string();
                match import_thread(&store, &project, &thread, &mut existing) {
                    ImportOutcome::Imported => imported += 1,
                    ImportOutcome::SkippedDuplicate | ImportOutcome::SkippedEmpty => skipped += 1,
                    ImportOutcome::Failed(error) => failed.push(ImportFailure {
                        file: thread.file.clone(),
                        error,
                    }),
                }
                let (id, done) = (id.clone(), index + 1);
                updates.enqueue(move |state, cx| {
                    state.advance_external_import(
                        &id,
                        run_id,
                        ExternalImportState::Progress { done, total, tool },
                        cx,
                    );
                });
            }
            updates.enqueue(move |state, cx| {
                state.complete_external_import(&id, run_id, imported, skipped, failed, cx);
            });
        })
        .detach();
        Ok(true)
    }

    fn advance_external_import(
        &mut self,
        project_id: &str,
        run_id: u64,
        state: ExternalImportState,
        cx: &mut HostCx,
    ) {
        if self
            .external_imports
            .get(project_id)
            .map(|status| status.run_id)
            != Some(run_id)
        {
            return;
        }
        self.replace_external_import_status(
            project_id,
            Some(ExternalImportStatus { run_id, state }),
            cx,
        );
    }

    fn complete_external_import(
        &mut self,
        project_id: &str,
        run_id: u64,
        imported: usize,
        skipped: usize,
        failed: Vec<ImportFailure>,
        cx: &mut HostCx,
    ) {
        if self
            .external_imports
            .get(project_id)
            .map(|status| status.run_id)
            != Some(run_id)
        {
            return;
        }
        self.finish_external_import(project_id, cx);
        let project_id = project_id.to_string();
        cx.enqueue(move |state, cx| {
            state.advance_external_import(
                &project_id,
                run_id,
                ExternalImportState::Finished {
                    imported,
                    skipped,
                    failed,
                },
                cx,
            );
        });
    }

    pub(crate) fn replace_external_import_status(
        &mut self,
        project_id: &str,
        status: Option<ExternalImportStatus>,
        cx: &mut HostCx,
    ) {
        match &status {
            Some(status) => {
                self.external_imports
                    .insert(project_id.to_string(), status.clone());
            }
            None => {
                self.external_imports.remove(project_id);
            }
        }
        cx.emit_domain(
            Topic::ExternalImport {
                project_id: project_id.to_string(),
            },
            ServerEvent::ExternalImportStatusReplaced {
                project_id: project_id.to_string(),
                status,
            },
        );
    }

    pub fn search_session_content(
        &self,
        query: String,
        limit: u32,
        executor: &HostCx,
    ) -> HostTask<SessionContentHits> {
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        let sessions = self
            .sessions
            .iter()
            .filter(|meta| match &executor.principal {
                tcode_protocol::Principal::Full | tcode_protocol::Principal::Viewer { .. } => true,
                tcode_protocol::Principal::Machine { .. } => false,
                tcode_protocol::Principal::Space { project_ids, .. } => meta
                    .project_id
                    .as_ref()
                    .is_some_and(|id| project_ids.contains(id)),
            })
            .cloned()
            .collect::<Vec<_>>();
        let search = self.session_search.clone();
        executor.unblock(move || search.search(&sessions, &query, limit))
    }

    pub(crate) fn index_session_search(&self, cx: &mut HostCx) {
        let search = self.session_search.clone();
        let ids: Vec<_> = self.sessions.iter().map(|meta| meta.id.clone()).collect();
        cx.unblock(move || search.index(&ids)).detach();
    }

    pub(crate) fn list_workspace(
        &self,
        session_id: &str,
        cx: &HostCx,
    ) -> HostTask<Result<QueryResponse, ProtocolError>> {
        let Some(cwd) = self.current_meta(session_id).map(|meta| meta.cwd.clone()) else {
            return cx.ready(Err(ProtocolError::new(
                "unknown_session",
                format!("unknown session {session_id}"),
            )));
        };
        cx.unblock(move || {
            list_workspace(&cwd)
                .map(QueryResponse::ActiveWorkspace)
                .map_err(|message| ProtocolError::new("workspace_unreadable", message))
        })
    }

    fn finish_external_import(&mut self, project_id: &str, cx: &mut HostCx) {
        match self.store.load_index() {
            Ok(sessions) => {
                let archived = self.archived_sessions();
                self.sessions = sessions.into();
                let missing: Vec<_> = self
                    .sessions
                    .iter()
                    .filter(|meta| !self.thread_activity.contains_key(&meta.id))
                    .map(|meta| meta.id.clone())
                    .collect();
                for id in missing {
                    self.queue_activity_load(&id, cx);
                }
                if self.archived_sessions() != archived {
                    self.archived_revision += 1;
                }
            }
            Err(error) => self.report_error(
                RuntimeError::External(format!("could not reload the imported threads: {error}")),
                cx,
            ),
        }
        if self
            .settings
            .collapsed_projects
            .iter()
            .any(|id| id == project_id)
        {
            let mut settings = self.settings.clone();
            settings.collapsed_projects.retain(|id| id != project_id);
            self.update_settings(settings, cx);
        }
    }

    pub fn render_thread_export(
        &mut self,
        session_id: &str,
        format: ThreadExportFormat,
        cx: &mut HostCx,
    ) -> HostTask<Result<QueryResponse, ProtocolError>> {
        let Some(meta) = self.find_meta(session_id) else {
            return cx.ready(Err(ProtocolError::new(
                "unknown_session",
                format!("unknown session {session_id}"),
            )));
        };
        let barrier = self.store_write_barrier(cx);
        let store = self.store.clone();
        let host_cx = cx.clone();
        cx.spawn_background(async move {
            barrier
                .recv()
                .await
                .map_err(|error| {
                    ProtocolError::new(
                        "store_barrier_closed",
                        format!("session-store flush failed: {error}"),
                    )
                })?
                .map_err(|message| ProtocolError::new("store_flush_failed", message))?;
            let suggested_name = export::export_file_name(&meta.title, format);
            let bytes = host_cx
                .unblock(move || export::render_thread(&store, &meta, format))
                .await
                .map_err(|error| ProtocolError::new("export_failed", error.to_string()))?;
            if bytes.len() > tcode_protocol::MAX_THREAD_EXPORT_BYTES {
                return Err(ProtocolError::new(
                    "export_too_large",
                    format!(
                        "the rendered export is {} bytes, over the {} byte transfer limit",
                        bytes.len(),
                        tcode_protocol::MAX_THREAD_EXPORT_BYTES
                    ),
                ));
            }
            Ok(QueryResponse::ThreadExport {
                bytes,
                suggested_name,
                mime: export::export_mime(format).to_owned(),
            })
        })
    }

    pub fn merge_worktree(
        &mut self,
        session_id: &str,
        cx: &mut HostCx,
    ) -> smol::channel::Receiver<RuntimeNotice> {
        let (done, outcome) = smol::channel::bounded(1);
        let Some(meta) = self.find_meta(session_id) else {
            return outcome;
        };
        let Some(worktree) = meta.worktree else {
            return outcome;
        };
        let destination = worktree.root_project_path;
        let worktree_path = meta.cwd;
        let branch = worktree.branch;
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let result = host_cx
                .unblock(move || merge_back(&destination, &worktree_path, &branch))
                .await;
            host_cx.enqueue(move |_state, cx| {
                let notice = match result {
                    Ok(MergeBackOutcome::FastForward) => RuntimeNotice::WorktreeMergedFastForward,
                    Ok(MergeBackOutcome::MergeCommit) => RuntimeNotice::WorktreeMergedCommit,
                    Err(error) => {
                        let (reason, detail) = match error {
                            MergeBackError::WorktreeMissing => {
                                (MergeWorktreeFailure::Missing, None)
                            }
                            MergeBackError::DirtyWorktree => {
                                (MergeWorktreeFailure::DirtyWorktree, None)
                            }
                            MergeBackError::DestinationDetached => {
                                (MergeWorktreeFailure::DestinationDetached, None)
                            }
                            MergeBackError::DirtyDestination => {
                                (MergeWorktreeFailure::DirtyDestination, None)
                            }
                            MergeBackError::DivergedConflict => {
                                (MergeWorktreeFailure::DivergedConflict, None)
                            }
                            MergeBackError::Git(detail) => {
                                (MergeWorktreeFailure::Git, Some(detail))
                            }
                        };
                        RuntimeNotice::WorktreeMergeFailed { reason, detail }
                    }
                };
                emit_runtime(cx, RuntimeEvent::Notice(notice.clone()));
                let _ = done.try_send(notice);
            });
        });
        outcome
    }

    pub fn toggle_project_collapsed(&mut self, project_id: &str, cx: &mut HostCx) {
        let mut settings = self.settings.clone();
        if let Some(pos) = settings
            .collapsed_projects
            .iter()
            .position(|id| id == project_id)
        {
            settings.collapsed_projects.remove(pos);
        } else {
            settings.collapsed_projects.push(project_id.to_string());
        }
        self.update_settings(settings, cx);
    }

    pub(crate) fn resident(&self, id: &str) -> Option<&ActiveSession> {
        self.residents.resident(id)
    }

    pub(super) fn resident_mut(&mut self, id: &str) -> Option<&mut ActiveSession> {
        self.residents.resident_mut(id)
    }

    pub(crate) fn find_meta(&self, id: &str) -> Option<SessionMeta> {
        self.sessions
            .by_id(id)
            .cloned()
            .or_else(|| self.resident(id).map(|session| session.meta.clone()))
    }

    pub(crate) fn attachments_dir_for(&self, session_id: &str) -> PathBuf {
        user_files::attachment_dir(self.store.root(), session_id)
    }

    pub(crate) fn user_directories(&self) -> &user_files::UserDirectories {
        &self.user_directories
    }

    pub(crate) fn accepts_attachment(&self, dir: &Path, ext: &str) -> bool {
        dir.starts_with(user_files::attachments_root(self.store.root()))
            && !dir
                .components()
                .any(|component| matches!(component, std::path::Component::ParentDir))
            && tcode_core::attachments::is_safe_extension(ext)
    }

    pub(crate) fn data_root(&self) -> &Path {
        self.store.root()
    }

    pub fn update_settings(&mut self, settings: Settings, cx: &mut HostCx) {
        if self.settings_change_refused(cx) {
            return;
        }
        let settlement_changed = self.settings.auto_settle_after_days
            != settings.auto_settle_after_days
            || self.settings.auto_settle_on_merge != settings.auto_settle_on_merge
            || self.settings.project_settlement_overrides != settings.project_settlement_overrides
            || self.settings.settlement_automation != settings.settlement_automation;
        self.enqueue_settings(&settings, cx);
        let reads_differ = |id: &str| {
            providers::probed_profile(&self.settings, id)
                != providers::probed_profile(&settings, id)
        };
        if ProviderKind::NATIVE
            .into_iter()
            .any(|provider| reads_differ(Settings::builtin_profile_id(provider)))
        {
            self.providers.invalidate_versions();
        }
        let language = settings.language.clone();
        let changed: HashSet<_> = self
            .providers
            .provider_usage
            .keys()
            .chain(self.providers.usage_checking.iter())
            .chain(self.providers.provider_snapshots.keys())
            .filter(|id| reads_differ(id))
            .cloned()
            .collect();
        for id in changed {
            self.providers.invalidate_profile_reads(&id);
        }
        let hosts_changed = self.settings.source_control.hosts != settings.source_control.hosts;
        let control_changed = self.settings.control != settings.control
            || self.settings.agent_titles != settings.agent_titles
            || self.settings.settlement_automation != settings.settlement_automation;
        self.settings = settings;
        tcode_services::proxy::configure(self.settings.network_proxy());
        self.executions.settings_changed(&self.settings);
        self.relist_changed_models(cx);
        self.refresh_collaboration_briefs();
        self.resume_provider_queues(cx);
        if control_changed {
            self.refresh_control_access();
        }
        self.refresh_tcode_plugins_offered();
        self.forge
            .configure(self.settings.source_control.hosts.clone());
        if hosts_changed {
            self.name_pull_request_hosts();
            self.refresh_host_credentials(cx);
        }
        if settlement_changed {
            self.evaluate_all_settlement(cx);
        }
        match provider_secret_names(&self.settings, &self.settings_store) {
            Ok(names) => {
                self.providers.provider_secret_names = names;
                self.providers.secrets_unreadable = None;
            }
            Err(error) => self.providers.secrets_unreadable = Some(error.to_string()),
        }
        computer_use_mcp::config::set(self.settings.computer_use.clone());
        emit_runtime(
            cx,
            RuntimeEvent::Effect(RuntimeEffect::ApplyLocale { language }),
        );
    }

    pub fn patch_settings(&mut self, patch: tcode_protocol::SettingsPatch, cx: &mut HostCx) {
        let mut settings = self.settings.clone();
        if settings.apply(patch).is_ok() {
            self.update_settings(settings, cx);
        }
    }

    pub fn write_relaunch_marker(
        &self,
        target_id: Option<&str>,
        reopen_settings: &str,
    ) -> std::io::Result<()> {
        let marker = tcode_services::relaunch::RelaunchMarker {
            reopen_settings: reopen_settings.to_string(),
            active_session: target_id
                .and_then(|id| self.resident(id))
                .map(|session| session.meta.id.clone()),
        };
        tcode_services::relaunch::write(self.store.root(), &marker)
    }

    pub fn clear_relaunch_marker(&self) -> std::io::Result<()> {
        tcode_services::relaunch::clear(self.store.root())
    }

    pub fn apply_pending_relaunch(&mut self) -> (Option<String>, Option<String>) {
        let Some(marker) = self.pending_relaunch.take() else {
            return (None, None);
        };
        let session_id = marker
            .active_session
            .filter(|id| self.sessions.iter().any(|meta| meta.id == *id));
        (Some(marker.reopen_settings), session_id)
    }

    pub(super) fn settle_thread_busy(&self, id: &str) -> bool {
        !self.settle_waits_for(id).is_empty()
    }

    pub(super) fn settle_waits_for(&self, id: &str) -> Vec<String> {
        let Some(session) = self.resident(id) else {
            return Vec::new();
        };
        let mut waits: Vec<String> = busy_work(session).into_iter().map(Into::into).collect();
        match session.queue.len() {
            0 => {}
            1 => waits.push("1 queued message".into()),
            queued => waits.push(format!("{queued} queued messages")),
        }
        waits
    }

    pub(super) fn record_new_meta(&mut self, meta: &SessionMeta, cx: &mut HostCx) {
        self.thread_activity
            .insert(meta.id.clone(), Default::default());
        self.enqueue_store_write(
            StoreWrite::UpsertMeta {
                meta: Box::new(meta.clone()),
                initial: true,
            },
            cx,
        );
    }

    pub(super) fn stop_resident(&mut self, id: &str, cx: &mut HostCx) {
        if self.residents.live.contains_key(id) {
            self.shutdown_active(id, cx);
        } else if let Some(parked) = self.residents.take_parked(id) {
            parked.stop_provider();
        }
    }

    pub(super) fn thread_busy(&self, id: &str) -> bool {
        self.resident(id).is_some_and(|session| {
            !busy_work(session).is_empty()
                || session
                    .queue
                    .iter()
                    .any(|message| message.origin == MessageOrigin::Human)
        })
    }

    pub fn settle_session(&mut self, id: &str, cx: &mut HostCx) -> Option<SettleEffects> {
        if self.settle_thread_busy(id) {
            return None;
        }
        self.settle_session_at(id, cx.clock().unix_secs(), cx)
    }

    pub(super) fn settle_effects(&self, id: &str) -> SettleEffects {
        let meta = self.find_meta(id);
        let resident = self.resident(id);
        SettleEffects {
            provider_detached: resident
                .is_some_and(|session| !matches!(session.runtime, Runtime::Idle)),
            pull_request_watches_ended: meta.as_ref().map_or(0, |meta| {
                meta.pull_requests
                    .iter()
                    .filter(|link| link.watch.is_some())
                    .count()
            }),
            terminals_checked: self
                .terminals_of(id)
                .map_or(0, |workspace| workspace.terminals.len()),
            unpinned: meta.as_ref().is_some_and(|meta| meta.pinned_at.is_some()),
            input_closed: resident
                .and_then(|session| session.timeline.pending_user_input.as_ref())
                .is_some_and(|input| !input.delivery.is_blocking()),
        }
    }

    pub(super) fn settle_session_at(
        &mut self,
        id: &str,
        timestamp: u64,
        cx: &mut HostCx,
    ) -> Option<SettleEffects> {
        let mut meta = self
            .find_meta(id)
            .filter(|meta| meta.archived_at.is_none())?;
        let effects = self.settle_effects(id);
        if !meta.is_settled() {
            meta.settled_at = Some(timestamp);
        }
        meta.settled_override = Some(SettledOverride::Settled);
        meta.unsettled_at = None;
        meta.cut_off = None;
        meta.self_settle = None;
        meta.finished = None;
        self.end_pull_request_watches(&mut meta);
        meta.pinned_at = None;
        meta.pin_order = None;
        self.detach_provider_to_idle(id, cx);
        if let Some(session) = self.resident_mut(id) {
            session.meta = meta.clone();
        }
        self.persist_meta(&meta, cx);
        self.close_settled_idle_terminals(id, cx);
        self.fire_control_watches(id, WatchEvent::Settled, cx);
        Some(effects)
    }

    pub(in crate::app) fn mutate_meta(
        &mut self,
        id: &str,
        unarchived_only: bool,
        touch_updated_at: bool,
        cx: &mut HostCx,
        f: impl FnOnce(&mut SessionMeta) -> bool,
    ) -> bool {
        let Some(mut meta) = self
            .find_meta(id)
            .filter(|meta| !unarchived_only || meta.archived_at.is_none())
        else {
            return false;
        };
        if !f(&mut meta) {
            return false;
        }
        if touch_updated_at {
            meta.updated_at = cx.clock().unix_secs();
        }
        self.store_meta(meta, cx);
        true
    }

    pub(in crate::app) fn mutate_resident_meta(
        &mut self,
        id: &str,
        touch_updated_at: bool,
        cx: &mut HostCx,
        f: impl FnOnce(&mut SessionMeta),
    ) {
        if let Some(meta) = self.meta_mut(id) {
            f(meta);
            if touch_updated_at {
                meta.updated_at = cx.clock().unix_secs();
            }
            let meta = meta.clone();
            self.persist_meta(&meta, cx);
        }
    }

    pub(super) fn update_unarchived_meta(
        &mut self,
        id: &str,
        cx: &mut HostCx,
        f: impl FnOnce(&mut SessionMeta) -> bool,
    ) -> bool {
        self.mutate_meta(id, true, false, cx, f)
    }

    pub fn unsettle_session(&mut self, id: &str, cx: &mut HostCx) {
        let now = cx.clock().unix_secs();
        self.update_unarchived_meta(id, cx, |meta| {
            if meta.settled_override == Some(SettledOverride::Active) {
                return false;
            }
            meta.settled_override = Some(SettledOverride::Active);
            meta.settled_at = None;
            meta.unsettled_at = Some(now);
            true
        });
        self.keep_wakes(id, cx);
    }

    pub fn pin_session(&mut self, id: &str, order_key: Option<String>, cx: &mut HostCx) {
        let now = cx.clock().unix_secs();
        self.update_unarchived_meta(id, cx, |meta| {
            let promotes = meta.is_settled();
            if meta.pinned_at.is_some() && !promotes {
                return false;
            }
            if meta.pinned_at.is_none() {
                meta.pinned_at = Some(now);
                meta.pin_order = order_key;
            }
            if promotes {
                meta.settled_override = Some(SettledOverride::Active);
                meta.settled_at = None;
            }
            true
        });
        self.keep_wakes(id, cx);
    }

    pub fn unpin_session(&mut self, id: &str, cx: &mut HostCx) {
        self.update_unarchived_meta(id, cx, |meta| {
            if meta.pinned_at.is_none() {
                return false;
            }
            meta.pinned_at = None;
            meta.pin_order = None;
            true
        });
    }

    pub fn reorder_pinned(&mut self, id: &str, order_key: String, cx: &mut HostCx) {
        self.update_unarchived_meta(id, cx, |meta| {
            if meta.pin_order.as_deref() == Some(order_key.as_str()) {
                return false;
            }
            meta.pin_order = Some(order_key);
            true
        });
    }

    pub fn set_auto_settle(&mut self, id: &str, enabled: bool, cx: &mut HostCx) {
        let now = cx.clock().unix_secs();
        if self.update_unarchived_meta(id, cx, |meta| {
            if enabled == meta.auto_settle_disabled_at.is_none() {
                return false;
            }
            meta.auto_settle_disabled_at = (!enabled).then_some(now);
            true
        }) {
            self.evaluate_thread_settlement(id, cx);
        }
    }

    pub(super) fn reactivate_session(&mut self, id: &str, cx: &mut HostCx) {
        let human = cx.origin.unwrap_or(MessageOrigin::Human) == MessageOrigin::Human;
        let now = cx.clock().unix_secs();
        self.update_unarchived_meta(id, cx, |meta| {
            let withdraws_self_settle = meta.self_settle.is_some() && human;
            if !withdraws_self_settle
                && meta.finished.is_none()
                && meta.settled_override.is_none()
                && meta.settled_at.is_none()
                && meta.cancelled_at.is_none()
            {
                return false;
            }
            if withdraws_self_settle {
                meta.self_settle = None;
            }
            meta.finished = None;
            if meta.is_settled() {
                meta.unsettled_at = Some(now);
            }
            meta.settled_override = None;
            meta.settled_at = None;
            meta.cancelled_at = None;
            true
        });
    }

    pub fn archive_session(&mut self, session_id: &str, cx: &mut HostCx) {
        if self
            .sessions
            .iter()
            .find(|meta| meta.id == session_id)
            .is_none_or(|meta| meta.archived_at.is_some())
        {
            return;
        }
        self.archive_session_ids(&[session_id.to_owned()], cx.clock().unix_secs(), cx);
    }

    pub fn unarchive_session(&mut self, session_id: &str, cx: &mut HostCx) {
        let Some(archived_at) = self
            .sessions
            .iter()
            .find(|meta| meta.id == session_id)
            .and_then(|meta| meta.archived_at)
        else {
            return;
        };
        let now = cx.clock().unix_secs();
        let mut visited_changed = false;
        let ids = descendant_session_ids(&self.sessions, session_id);
        for id in ids {
            let Some(mut meta) = self
                .sessions
                .iter()
                .find(|meta| meta.id == id && meta.archived_at == Some(archived_at))
                .cloned()
            else {
                continue;
            };
            if let Some(visited) = self.settings.last_visited.get_mut(&id)
                && *visited >= meta.updated_at
            {
                *visited = now;
                visited_changed = true;
            }
            meta.archived_at = None;
            meta.updated_at = now;
            self.persist_meta(&meta, cx);
            self.keep_wakes(&id, cx);
        }
        if visited_changed {
            self.persist_settings(cx);
        }
    }

    pub(super) fn archive_session_ids(
        &mut self,
        ids: &[String],
        archived_at: u64,
        cx: &mut HostCx,
    ) {
        let ids: HashSet<String> = ids
            .iter()
            .flat_map(|id| descendant_session_ids(&self.sessions, id))
            .collect();

        for id in &ids {
            super::tcode_plugins::terminal::release_runs(self, id, cx);
            self.retire_provider_work(id, cx);
            self.shutdown_active(id, cx);
            self.terminal_workspaces
                .remove(&ConversationDestination::Thread(id.to_string()));
            self.drop_background(id, cx);
            self.revoke_mcp_registrations(id, false);
        }
        for id in &ids {
            self.close_orchestrator_children(id, cx);
        }
        if cx.space.is_none() {
            self.remote_children_gone(ids.iter().map(|id| &**id), cx);
        }
        let changed: Vec<_> = self
            .sessions
            .iter()
            .filter(|meta| ids.contains(meta.id.as_str()))
            .map(|meta| {
                let mut meta = meta.clone();
                meta.archived_at = Some(archived_at);
                meta.cut_off = None;
                if meta.is_dispatched() && !meta.is_settled() && meta.cancelled_at.is_none() {
                    meta.cancelled_at = Some(archived_at);
                }
                meta
            })
            .collect();
        for mut meta in changed {
            self.end_pull_request_watches(&mut meta);
            meta.control_watches.clear();
            self.persist_meta(&meta, cx);
        }
        self.end_control_watches_on(&ids.iter().map(String::as_str).collect(), cx);
    }

    pub fn rename_session(&mut self, session_id: &str, title: &str, cx: &mut HostCx) {
        let title = title.trim();
        if title.is_empty() {
            return;
        }
        if let Some(session) = self.resident_mut(session_id) {
            session.meta.title = title.to_string();
            session.meta.title_origin = Some(TitleOrigin::Given);
        }
        if let Some(mut meta) = self.sessions.iter().find(|m| m.id == session_id).cloned() {
            meta.title = title.to_string();
            meta.title_origin = Some(TitleOrigin::Given);
            self.persist_meta(&meta, cx);
        }
    }

    pub(super) fn session_fork_availability(
        meta: &SessionMeta,
        resident: Option<&ActiveSession>,
    ) -> ForkAvailability {
        if !meta.provider.caps().supports_fork {
            ForkAvailability::Unsupported
        } else if meta.resume_cursor.is_none() && !meta.handoff_due {
            ForkAvailability::Empty
        } else if resident.is_some_and(|session| session.turn_in_flight) {
            ForkAvailability::Running
        } else {
            ForkAvailability::Available
        }
    }

    pub fn delete_session(
        &mut self,
        session_id: &str,
        remove_worktree: bool,
        cx: &mut HostCx,
    ) -> HostTask<Result<(), ProtocolError>> {
        let mut ids = descendant_session_ids(&self.sessions, session_id);
        if ids.is_empty() {
            ids.push(session_id.to_string());
        }
        self.delete_session_ids(&ids, remove_worktree, cx)
    }

    fn delete_session_ids(
        &mut self,
        ids: &[String],
        remove_worktree: bool,
        cx: &mut HostCx,
    ) -> HostTask<Result<(), ProtocolError>> {
        if ids.is_empty() {
            return cx.spawn_background(async { Ok(()) });
        }
        let deleted: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let metas: Vec<_> = self
            .sessions
            .iter()
            .filter(|meta| deleted.contains(meta.id.as_str()))
            .cloned()
            .collect();
        self.remote_children_gone(ids.iter().map(String::as_str), cx);
        self.remote_threads_deleted(ids, cx);
        for id in ids {
            if let Some(draft) = self.resident(id).filter(|active| active.holds_draft_text()) {
                self.deleted_drafts.push(draft.meta.clone());
                let over = self
                    .deleted_drafts
                    .len()
                    .saturating_sub(DELETED_DRAFTS_KEPT);
                self.deleted_drafts.drain(..over);
            }
            super::tcode_plugins::terminal::release_runs(self, id, cx);
            self.clear_approvals(id);
            if self.residents.live.contains_key(id) {
                self.shutdown_active(id, cx);
            }
            self.drop_background(id, cx);
            self.terminal_workspaces
                .remove(&ConversationDestination::Thread(id.clone()));
            self.close_orchestrator_children(id, cx);
            self.settings.last_visited.remove(id);
            self.stored_queues.remove(id);
        }
        if metas
            .iter()
            .any(|meta| meta.archived_at.is_some() || self.archived_sharing_affected(meta))
        {
            self.archived_revision += 1;
        }
        self.sessions
            .retain(|meta| !deleted.contains(meta.id.as_str()));
        self.end_control_watches_on(&deleted, cx);
        self.thread_activity
            .retain(|id, _| !deleted.contains(id.as_str()));
        self.settlement_deadlines
            .retain(|id, _| !deleted.contains(id.as_str()));
        self.rearm_settlement_timer(cx);
        self.activity_pending
            .retain(|id| !deleted.contains(id.as_str()));
        self.activity_priority
            .retain(|id| !deleted.contains(id.as_str()));
        self.activity_queued
            .retain(|id| !deleted.contains(id.as_str()));
        self.activity_deferred
            .retain(|id| !deleted.contains(id.as_str()));
        self.decision_revisions
            .retain(|id, _| !deleted.contains(id.as_str()));
        let mut kept_worktrees = Vec::new();
        let mut worktree_removals = Vec::new();
        let sharing = self.worktree_sharing();
        for meta in &metas {
            let owned = meta
                .worktree
                .iter()
                .map(|worktree| (worktree, &meta.cwd))
                .chain(
                    meta.other_worktrees
                        .iter()
                        .map(|owned| (&owned.info, &owned.path)),
                );
            for (worktree, path) in owned {
                if !remove_worktree {
                    kept_worktrees.push(path.clone());
                } else if sharing.is_used_elsewhere(meta, path, &worktree.branch) {
                    log::info!(
                        "keeping worktree {} in use by another thread",
                        path.display()
                    );
                } else {
                    worktree_removals.push((
                        meta.id.clone(),
                        worktree.root_project_path.clone(),
                        path.clone(),
                    ));
                }
            }
        }
        self.enqueue_store_write(
            StoreWrite::RemoveSessions {
                ids: ids.to_vec(),
                kept_worktrees,
            },
            cx,
        );
        let parents: HashSet<_> = metas
            .iter()
            .filter_map(|meta| meta.parent_session_id.as_deref())
            .filter(|id| !deleted.contains(*id))
            .collect();
        for parent in parents {
            self.subagent_changed(parent, cx);
            self.evaluate_thread_settlement(parent, cx);
        }
        self.persist_settings(cx);
        let uploads = self.remove_thread_uploads(ids.to_vec(), cx);
        let journals: Vec<PathBuf> = ids.iter().map(|id| self.write_journal_dir(id)).collect();
        cx.unblock(move || {
            for journal in journals {
                match std::fs::remove_dir_all(&journal) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => log::warn!(
                        "could not remove a deleted thread's write journal {}: {error}",
                        journal.display()
                    ),
                }
            }
        })
        .detach();
        for (deleted_id, root, cwd) in worktree_removals {
            cx.unblock_then(
                move || remove_git_worktree(&root, &cwd),
                move |state, result, cx| {
                    if let Err(err) = result
                        && !state.sessions.iter().any(|meta| meta.id == deleted_id)
                        && state.resident(&deleted_id).is_none()
                    {
                        state.report_error(
                            RuntimeError::WorktreeRemove {
                                error: err.to_string(),
                            },
                            cx,
                        );
                    }
                },
            );
        }
        uploads
    }

    pub fn delete_project(
        &mut self,
        project_id: &str,
        cx: &mut HostCx,
    ) -> HostTask<Result<(), ProtocolError>> {
        let session_ids: Vec<String> = self
            .sessions
            .iter()
            .filter(|meta| meta.project_id.as_deref() == Some(project_id))
            .map(|meta| meta.id.clone())
            .collect();
        self.remove_project_and_threads(project_id, &session_ids, false, cx)
    }

    pub(super) fn descendant_ids_for_roots<'a>(
        &self,
        roots: impl IntoIterator<Item = &'a str>,
    ) -> Vec<String> {
        let mut ids = Vec::new();
        let mut seen = HashSet::new();
        for root in roots {
            if seen.contains(root) {
                continue;
            }
            for id in descendant_session_ids(&self.sessions, root) {
                if seen.insert(id.clone()) {
                    ids.push(id);
                }
            }
        }
        ids
    }

    pub(super) fn project_descendant_ids(&self, project_id: &str) -> Vec<String> {
        let roots: Vec<&str> = self
            .sessions
            .iter()
            .filter(|meta| meta.project_id.as_deref() == Some(project_id))
            .map(|meta| meta.id.as_str())
            .collect();
        self.descendant_ids_for_roots(roots)
    }

    pub(super) fn remove_project_and_threads(
        &mut self,
        project_id: &str,
        session_ids: &[String],
        remove_worktrees: bool,
        cx: &mut HostCx,
    ) -> HostTask<Result<(), ProtocolError>> {
        let drafts: Vec<_> = self
            .residents
            .live
            .values()
            .chain(self.residents.parked.values())
            .filter(|s| s.draft && s.meta.project_id.as_deref() == Some(project_id))
            .map(|s| s.meta.id.clone())
            .collect();
        for id in &drafts {
            self.shutdown_active(id, cx);
            self.drop_background(id, cx);
        }
        if !drafts.is_empty() {
            self.enqueue_store_write(
                StoreWrite::RemoveSessions {
                    ids: drafts.clone(),
                    kept_worktrees: Vec::new(),
                },
                cx,
            );
        }
        let draft_uploads = self.remove_thread_uploads(drafts, cx);
        let draft_destination = ConversationDestination::ProjectDraft(project_id.to_string());
        self.terminal_workspaces.remove(&draft_destination);
        let ids = self.descendant_ids_for_roots(session_ids.iter().map(String::as_str));
        let uploads = self.delete_session_ids(&ids, remove_worktrees, cx);
        self.enqueue_store_write(StoreWrite::RemoveProject(project_id.to_string()), cx);
        self.settings
            .collapsed_projects
            .retain(|id| id != project_id);
        self.persist_settings(cx);
        self.projects.retain(|project| project.id != project_id);
        self.replace_external_import_status(project_id, None, cx);
        cx.spawn_background(async move {
            let drafts = draft_uploads.await;
            uploads.await.and(drafts)
        })
    }

    fn remove_thread_uploads(
        &self,
        session_ids: Vec<String>,
        cx: &mut HostCx,
    ) -> HostTask<Result<(), ProtocolError>> {
        let directories = self.user_directories.clone();
        cx.unblock(move || {
            directories
                .remove_thread_uploads(&session_ids)
                .map_err(|error| {
                    ProtocolError::new(
                        "uploads_not_removed",
                        format!("could not remove a deleted thread's uploads: {error}"),
                    )
                })
        })
    }

    pub(crate) fn turn_running_for(&self, session_id: &str) -> bool {
        self.resident(session_id)
            .is_some_and(ActiveSession::has_work)
    }

    pub fn mark_session_read(&mut self, session_id: &str, through: u64, cx: &mut HostCx) {
        if self
            .settings
            .last_visited
            .get(session_id)
            .is_some_and(|&visited| visited >= through)
        {
            return;
        }
        self.settings
            .last_visited
            .insert(session_id.to_string(), through);
        self.persist_settings(cx);
        self.settle_self_if_due(session_id, cx);
    }

    pub fn mark_session_unread(&mut self, session_id: &str, cx: &mut HostCx) {
        let updated = self
            .sessions
            .iter()
            .find(|m| m.id == session_id)
            .map(|m| m.updated_at)
            .unwrap_or(0);
        self.settings
            .last_visited
            .insert(session_id.to_string(), updated.saturating_sub(1));
        self.persist_settings(cx);
    }

    pub(crate) fn session_unread(&self, meta: &SessionMeta) -> bool {
        !meta.is_settled()
            && !self.residents.live.contains_key(&meta.id)
            && self
                .settings
                .last_visited
                .get(&meta.id)
                .is_some_and(|&visited| meta.updated_at > visited)
    }

    pub(crate) fn recover_orphaned_worktrees(&self, cx: &mut HostCx) {
        let store = self.store.clone();
        let now = cx.clock().wall();
        cx.unblock_then(
            move || cleanup_orphans(&store, now),
            |state, result, cx| {
                let error = match result {
                    Ok(summary) if summary.failed.is_empty() => return,
                    Ok(summary) => RuntimeError::OrphansLeft {
                        left: summary
                            .failed
                            .into_iter()
                            .map(|(path, error)| tcode_protocol::LeftOrphan { path, error })
                            .collect(),
                    },
                    Err(error) => RuntimeError::OrphanSweepSkipped {
                        error: error.to_string(),
                    },
                };
                state.report_error(error, cx);
            },
        );
    }

    pub fn set_draft_workspace(&mut self, target_id: &str, mode: WorkspaceMode, _cx: &mut HostCx) {
        if let Some(active) = self.resident_mut(target_id).filter(|a| a.draft) {
            active.draft_workspace = mode;
        }
    }

    pub fn set_draft_text(&mut self, target_id: &str, text: String, cx: &mut HostCx) {
        let text = if text.trim().is_empty() {
            String::new()
        } else {
            text
        };
        let Some(active) = self
            .resident_mut(target_id)
            .filter(|active| active.draft && active.meta.draft_text.as_ref() != Some(&text))
        else {
            return;
        };
        let was_kept = active.holds_draft_text();
        active.meta.draft_text = Some(text);
        active.meta.updated_at = tcode_core::project::now_secs();
        active.idle_since = None;
        let meta = active.meta.clone();
        let write = if active.holds_draft_text() {
            StoreWrite::UpsertMeta {
                meta: Box::new(meta),
                initial: !was_kept,
            }
        } else {
            StoreWrite::RemoveSessions {
                ids: vec![meta.id],
                kept_worktrees: Vec::new(),
            }
        };
        self.enqueue_store_write(write, cx);
    }

    pub fn restore_draft(&mut self, session_id: &str, cx: &mut HostCx) {
        let Some(position) = self
            .deleted_drafts
            .iter()
            .position(|meta| meta.id == session_id)
        else {
            return;
        };
        let meta = self.deleted_drafts.remove(position);
        if !self
            .projects
            .iter()
            .any(|project| Some(&project.id) == meta.project_id.as_ref())
        {
            return;
        }
        self.record_new_meta(&meta, cx);
        let commands = self.cached_provider_commands_for(&meta);
        let mut draft = ActiveSession::new(meta, true, commands);
        self.seed_acp_session(&mut draft);
        self.residents.park(draft);
    }

    pub(super) fn listed_drafts(&self) -> impl Iterator<Item = &SessionMeta> {
        let shown = self.residents.live.values().filter(|active| active.draft);
        let kept = self
            .residents
            .parked
            .values()
            .filter(|active| active.holds_draft_text());
        shown.chain(kept).map(|active| &active.meta)
    }

    pub(super) fn begin_worktree_prep(
        &mut self,
        target_id: &str,
        text: String,
        attachments: Vec<Attachment>,
        base: String,
        cx: &mut HostCx,
    ) {
        let Some(active) = self.resident_mut(target_id) else {
            return;
        };
        active.preparing_worktree = true;
        let session_id = active.meta.id.clone();
        let session_id_for_task = session_id.clone();
        let root = active.meta.cwd.clone();

        let root_for_task = root.clone();
        let data_dir = self.store.root().clone();
        let target_id = target_id.to_string();
        let delivery_key = cx.delivery_key.clone();
        let author = cx.author.clone();
        let space = cx.space.clone();
        let reach = cx.reach.clone();
        cx.unblock_then(
            move || provision(&root_for_task, &session_id_for_task, Some(&base), &data_dir),
            move |state, result, cx| {
                if state
                    .resident(&target_id)
                    .is_some_and(|active| state.archived_sharing_affected(&active.meta))
                {
                    state.archived_revision += 1;
                }
                let Some(active) = state
                    .resident_mut(&target_id)
                    .filter(|a| a.meta.id == session_id && a.draft)
                else {
                    return;
                };
                active.preparing_worktree = false;
                match result {
                    Ok(created) => {
                        active.meta.cwd = created.path.clone();
                        active.meta.worktree = Some(WorktreeInfo {
                            root_project_path: root,
                            base: created.base,
                            branch: created.branch.clone(),
                        });
                        active.draft_workspace = WorkspaceMode::LocalCheckout;
                        active.git_branch = Some(created.branch);
                        if created.seed_summary.manifest_found {
                            emit_runtime(
                                cx,
                                RuntimeEvent::Notice(RuntimeNotice::WorktreeSeeded {
                                    copied_files: created.seed_summary.copied_files,
                                    skipped: created.seed_summary.skipped,
                                }),
                            );
                        }
                        let previous_key = std::mem::replace(&mut cx.delivery_key, delivery_key);
                        let previous_author = std::mem::replace(&mut cx.author, author);
                        let previous_space = std::mem::replace(&mut cx.space, space);
                        let previous_reach = std::mem::replace(&mut cx.reach, reach);
                        state.send_turn_assembled(&target_id, text, attachments, cx);
                        cx.delivery_key = previous_key;
                        cx.author = previous_author;
                        cx.space = previous_space;
                        cx.reach = previous_reach;
                    }
                    Err(err) => {
                        active.draft_workspace = WorkspaceMode::LocalCheckout;
                        state.report_error(
                            RuntimeError::WorktreeAdd {
                                error: err.to_string(),
                            },
                            cx,
                        );
                    }
                }
            },
        );
    }

    pub(super) fn build_draft_session(
        project_id: String,
        cwd: PathBuf,
        provider: ProviderKind,
        model: Option<String>,
        acp_agent_id: Option<String>,
        provider_commands: Vec<ProviderCommand>,
    ) -> ActiveSession {
        let mut meta = SessionMeta::new(provider, cwd, model);
        meta.project_id = Some(project_id);
        meta.acp_agent_id = acp_agent_id;
        ActiveSession::new(meta, true, provider_commands)
    }

    #[allow(clippy::type_complexity)]
    pub(super) fn draft_defaults(
        &self,
        project_id: &str,
    ) -> (
        ProviderKind,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<OptionSelection>,
        Option<OptionSelection>,
    ) {
        if let Some(meta) = self
            .sessions
            .iter()
            .filter(|meta| {
                meta.archived_at.is_none() && meta.project_id.as_deref() == Some(project_id)
            })
            .max_by_key(|meta| meta.updated_at)
        {
            let selection = |id: &str| {
                meta.option_selections
                    .iter()
                    .find(|selection| selection.id == id)
                    .cloned()
            };
            let permission = permission_control(meta.provider).and_then(|d| selection(d.id()));
            return (
                meta.provider,
                meta.model.clone(),
                meta.acp_agent_id.clone(),
                meta.profile_id.clone(),
                selection(agent::EFFORT_OPTION_ID),
                permission,
            );
        }

        match self
            .sessions
            .iter()
            .filter(|meta| meta.archived_at.is_none())
            .max_by_key(|meta| meta.updated_at)
        {
            Some(meta) => (
                meta.provider,
                meta.model.clone(),
                meta.acp_agent_id.clone(),
                meta.profile_id.clone(),
                None,
                None,
            ),
            None => (ProviderKind::ClaudeCode, None, None, None, None, None),
        }
    }

    pub(super) fn initial_permission_selection(
        &self,
        project_id: Option<&str>,
        provider: ProviderKind,
        inherited: Option<OptionSelection>,
    ) -> Option<OptionSelection> {
        let descriptor = permission_control(provider)?;
        let configured = project_id
            .and_then(|id| self.projects.iter().find(|project| project.id == id))
            .and_then(|project| {
                project
                    .permission_defaults
                    .get(tcode_core::settings::provider_key(provider))
            })
            .cloned()
            .or_else(|| {
                let builtin = self
                    .settings
                    .resolved_profile(Settings::builtin_profile_id(provider))?;
                builtin.settings.default_permission
            });
        if configured.is_none()
            && let Some(inherited) = inherited
        {
            return Some(inherited);
        }
        match descriptor {
            OptionDescriptor::Select {
                id, recommended, ..
            } => Some(OptionSelection {
                id,
                value: serde_json::Value::String(configured.or(recommended)?),
            }),
            OptionDescriptor::Boolean {
                id, recommended, ..
            } => Some(OptionSelection {
                id,
                value: serde_json::Value::Bool(
                    configured
                        .and_then(|configured| configured.parse().ok())
                        .or(recommended)?,
                ),
            }),
        }
    }

    pub(super) fn remembered_effort(
        &self,
        provider: ProviderKind,
        profile_id: Option<&str>,
        model: Option<&str>,
    ) -> Option<OptionSelection> {
        self.sessions
            .iter()
            .filter(|meta| {
                meta.provider == provider
                    && meta.profile_id.as_deref() == profile_id
                    && meta.model.as_deref() == model
            })
            .max_by_key(|meta| meta.updated_at)
            .and_then(|meta| {
                meta.option_selections
                    .iter()
                    .find(|selection| selection.id == agent::EFFORT_OPTION_ID)
                    .cloned()
            })
    }

    pub fn start_draft(
        &mut self,
        project_id: String,
        cwd: PathBuf,
        cx: &mut HostCx,
    ) -> Result<String, ProtocolError> {
        let device_id = match &cx.principal {
            tcode_protocol::Principal::Full
            | tcode_protocol::Principal::Machine { .. }
            | tcode_protocol::Principal::Viewer { .. } => None,
            tcode_protocol::Principal::Space { device_id, .. } => Some(device_id.clone()),
        };
        let standing = self
            .residents
            .live
            .values()
            .chain(self.residents.parked.values())
            .find(|active| {
                active.draft
                    && !active.holds_draft_text()
                    && active.draft_device_id == device_id
                    && active.meta.project_id.as_deref() == Some(project_id.as_str())
                    && active.meta.cwd == cwd
            })
            .map(|active| active.meta.id.clone());
        if let Some(session_id) = standing {
            if let Some(standing) = self.resident_mut(&session_id) {
                standing.meta.updated_at = tcode_core::project::now_secs();
                standing.meta.guide_for = None;
            }
            let selection = self
                .draft_model_selection(self.current_meta(&session_id).expect("standing draft"))?;
            if let Some(mut parked) = self.residents.take_parked(&session_id) {
                self.restore_terminal_workspace(&mut parked);
                if self.archived_sharing_affected(&parked.meta) {
                    self.archived_revision += 1;
                }
                self.residents.live.insert(session_id.clone(), parked);
            }
            if let Some(selection) = selection {
                self.apply_draft_model(&session_id, selection, cx);
            }
            self.refresh_git_status(&session_id, cx);
            return Ok(session_id);
        }
        let (provider, model, acp_agent_id, profile_id, reasoning_effort, permission) =
            self.draft_defaults(&project_id);
        let provider_commands =
            self.cached_provider_commands(provider, profile_id.as_deref(), acp_agent_id.as_deref());
        let mut draft = Self::build_draft_session(
            project_id,
            cwd,
            provider,
            model,
            acp_agent_id,
            provider_commands,
        );
        draft.draft_device_id = device_id;
        draft.meta.draft_text = Some(String::new());
        draft.meta.profile_id = profile_id;
        draft.meta.option_selections = reasoning_effort.into_iter().collect();
        if let Some(selection) = self.initial_permission_selection(
            draft.meta.project_id.as_deref(),
            provider,
            permission,
        ) {
            draft.meta.option_selections.push(selection);
        }
        self.seed_acp_session(&mut draft);
        let selection = self.draft_model_selection(&draft.meta)?;
        self.restore_terminal_workspace(&mut draft);
        let session_id = draft.meta.id.clone();
        self.thread_activity
            .insert(session_id.clone(), Default::default());
        if self.archived_sharing_affected(&draft.meta) {
            self.archived_revision += 1;
        }
        self.residents.live.insert(session_id.clone(), draft);
        if let Some(selection) = selection {
            self.apply_draft_model(&session_id, selection, cx);
        }
        if let Some(active) = self.resident(&session_id) {
            self.refresh_session_git_branch(active.meta.id.clone(), active.meta.cwd.clone(), cx);
        }
        self.refresh_git_status(&session_id, cx);
        Ok(session_id)
    }

    fn apply_draft_model(&mut self, id: &str, selection: DraftModel, cx: &mut HostCx) {
        match selection {
            DraftModel::Native(kind, profile, model) => {
                self.set_active_model(id, kind, model, Some(profile), cx)
            }
            DraftModel::Acp(agent, model) => self.set_active_acp_agent(id, &agent, model, cx),
        }
    }

    fn acp_draft_choice(&self, agent: &InstalledAgent) -> Option<DraftModel> {
        let models = self
            .providers
            .acp_catalogs
            .get(&agent.id)
            .map_or(&[][..], |catalog| catalog.models.as_slice());
        let visible = preferred_visible_model(models, &agent.hidden_models);
        let offered = self.settings.provider(ProviderKind::Acp).enabled
            && agent.enabled
            && agent.offered_for_new_sessions()
            && (models.is_empty() || visible.is_some());
        offered.then(|| DraftModel::Acp(agent.id.clone(), visible.map(str::to_owned)))
    }

    fn draft_model_selection(
        &self,
        meta: &SessionMeta,
    ) -> Result<Option<DraftModel>, ProtocolError> {
        let profile_id = meta
            .profile_id
            .as_deref()
            .unwrap_or_else(|| Settings::builtin_profile_id(meta.provider));
        let profile = self
            .settings
            .resolved_profile(profile_id)
            .filter(|profile| profile.settings.enabled);
        if meta.provider == ProviderKind::Acp {
            if let Some(agent) = meta
                .acp_agent_id
                .as_deref()
                .and_then(|id| self.settings.acp_agent(id))
                && let Some(choice) = self.acp_draft_choice(agent)
            {
                let hidden = meta
                    .model
                    .as_ref()
                    .is_some_and(|id| agent.hidden_models.contains(id));
                if !hidden {
                    return Ok(None);
                }
                if matches!(choice, DraftModel::Acp(_, Some(_))) {
                    return Ok(Some(choice));
                }
            }
        } else if let Some(profile) = profile {
            let hidden = &profile.settings.hidden_models;
            let unavailable = match &meta.model {
                Some(id) => hidden.contains(id),
                None => {
                    let models = self.profile_models(&profile);
                    models.iter().find(|model| model.is_default).map_or_else(
                        || !hidden.is_empty() && preferred_visible_model(&models, hidden).is_none(),
                        |model| hidden.contains(&model.id),
                    )
                }
            };
            if !unavailable {
                return Ok(None);
            }
        }
        let mut profiles: Vec<_> = ProviderKind::NATIVE
            .into_iter()
            .flat_map(|kind| self.settings.profiles_for_kind(kind))
            .filter(|profile| profile.settings.enabled)
            .collect();
        profiles.sort_by_key(|profile| (profile.id != profile_id, profile.kind != meta.provider));
        let choice = profiles.into_iter().find_map(|profile| {
            let models = self.profile_models(&profile);
            let model = preferred_visible_model(&models, &profile.settings.hidden_models)
                .map(str::to_owned);
            if model.is_none() && (!models.is_empty() || !profile.settings.hidden_models.is_empty())
            {
                return None;
            }
            Some(DraftModel::Native(profile.kind, profile.id, model))
        });
        let choice = choice.or_else(|| {
            self.settings
                .installed_acp_agents()
                .into_iter()
                .find_map(|agent| self.acp_draft_choice(agent))
        });
        let Some(choice) = choice else {
            return Err(ProtocolError::new(
                "no_available_model",
                "Enable an account and a model in Harness settings before starting a new thread.",
            ));
        };
        Ok(Some(choice))
    }

    pub(super) fn commit_draft(&mut self, target_id: &str, cx: &mut HostCx) {
        if let Some(active) = self.resident_mut(target_id)
            && active.draft
        {
            active.draft = false;
            active.meta.draft_text = None;
            let meta = active.meta.clone();
            self.emit_domain(
                Topic::SessionEvents {
                    session_id: meta.id.clone(),
                },
                ServerEvent::SessionSnapshot {
                    total: 0,
                    total_turns: 0,
                    truncated: false,
                    from: 0,
                    end: 0,
                    records: Vec::new(),
                },
                cx,
            );
            self.enqueue_store_write(
                StoreWrite::UpsertMeta {
                    meta: Box::new(meta.clone()),
                    initial: true,
                },
                cx,
            );
            self.upsert_session_in_memory(meta);
        }
    }

    pub(super) fn schedule_timeline_load(
        &mut self,
        session_id: String,
        target: TimelineLoadTarget,
        cx: &mut HostCx,
    ) {
        let generation = {
            let generation = self
                .timeline_load_generations
                .entry(session_id.clone())
                .or_default();
            *generation += 1;
            *generation
        };
        let intended = match target {
            TimelineLoadTarget::Active { .. } => self.resident(&session_id),
            TimelineLoadTarget::Background => self.residents.parked.get(&session_id),
        };
        let Some(cwd) = intended.map(|session| session.meta.cwd.clone()) else {
            return;
        };
        if matches!(target, TimelineLoadTarget::Active { .. }) {
            self.refresh_session_git_branch(session_id.clone(), cwd, cx);
        }
        self.timeline_loads.entry(session_id.clone()).or_default();
        let load = TimelineLoad { generation, target };
        match self.event_records.get(&session_id) {
            Some(log) => {
                let cursor = log.end();
                let fold = log.fold().clone();
                self.fold_timeline(session_id, load, cursor, fold, cx);
            }
            None => {
                self.hydrate_log(&session_id, Some(load), cx);
            }
        }
    }

    pub(crate) fn timeline_settled(
        &mut self,
        session_id: &str,
    ) -> Option<smol::channel::Receiver<()>> {
        let waiters = self.timeline_loads.get_mut(session_id)?;
        let (settled, settles) = smol::channel::bounded(1);
        waiters.push(settled);
        Some(settles)
    }

    pub(super) fn fold_timeline(
        &mut self,
        session_id: String,
        load: TimelineLoad,
        cursor: u64,
        mut fold: Timeline,
        cx: &mut HostCx,
    ) {
        let mark_idle = load.mark_idle();
        cx.unblock_then(
            move || {
                if mark_idle {
                    fold.mark_idle();
                }
                fold
            },
            move |state, mut timeline, cx| {
                let generation_matches = state.timeline_load_generations.get(&session_id).copied()
                    == Some(load.generation);
                if !generation_matches {
                    return;
                }
                state.timeline_loads.remove(&session_id);
                if state.resident(&session_id).is_none() {
                    return;
                }
                if let Some(log) = state.event_records.get(&session_id) {
                    for record in log.records_from(cursor) {
                        timeline.apply_at(record.ts, &record.event);
                    }
                }
                if let Some(session) = state.resident_mut(&session_id) {
                    session.timeline = timeline;
                }
                state.repair_orphaned_turn(&session_id, cx);
                state.interrupt_unowned_process_work(&session_id, cx);
            },
        );
    }

    pub(super) fn repair_orphaned_turn(&mut self, id: &str, cx: &mut HostCx) {
        let Some(session) = self.resident(id) else {
            return;
        };
        let mirror_of = session.meta.native_subagent.clone();
        let running = match mirror_of {
            Some(_) => self.native_subagent_turns.get(id) == Some(&true),
            None => session.turn_in_flight,
        };
        let Some(turn) = session
            .timeline
            .turns
            .last()
            .filter(|turn| !running && turn.status.is_none())
        else {
            return;
        };
        let Some(turn_id) = turn.provider_turn_id.clone().or(mirror_of.clone()) else {
            return;
        };
        let ended = self
            .event_records
            .get(id)
            .and_then(|log| log.records().last()?.ts)
            .unwrap_or_else(|| cx.clock().unix_millis());
        if mirror_of.is_some() {
            self.native_subagent_turns.insert(id.to_string(), false);
        }
        self.record_event_at(
            id,
            ended,
            &AgentEvent::TurnCompleted {
                turn_id,
                status: TurnStatus::Interrupted,
                usage: None,
            },
            Vec::new(),
            cx,
        );
    }

    fn interrupt_unowned_process_work(&mut self, id: &str, cx: &mut HostCx) {
        if self.native_subagent_turns.get(id) == Some(&true) || self.owner_process_runs(id) {
            return;
        }
        self.interrupt_process_work(id, cx);
    }

    pub(super) fn interrupt_process_work(&mut self, id: &str, cx: &mut HostCx) {
        self.interrupt_items(id, |_| true, cx);
    }

    pub(super) fn interrupt_items(
        &mut self,
        id: &str,
        lost: impl Fn(&str) -> bool,
        cx: &mut HostCx,
    ) {
        let Some(items) = self
            .resident(id)
            .map(|session| session.timeline.interrupted_process_work())
        else {
            return;
        };
        let lost = |item: &ThreadItem| lost(item.run_id().unwrap_or(&item.id));
        for item in items.into_iter().filter(lost) {
            self.record_event(id, &AgentEvent::ItemCompleted(item), cx);
        }
    }

    pub fn select_session(&mut self, session_id: &str, cx: &mut HostCx) {
        if self.residents.live.contains_key(session_id) {
            return;
        }
        let Some(meta) = self.find_meta(session_id) else {
            return;
        };

        if let Some(mut parked) = self.residents.take_parked(session_id) {
            log::info!(
                "re-adopting parked session {} (turn in flight: {}, queued: {})",
                session_id,
                parked.turn_in_flight,
                parked.queue.len()
            );
            self.restore_terminal_workspace(&mut parked);
            let mark_idle = !parked.draft
                && matches!(parked.runtime, Runtime::Idle)
                && !parked.turn_in_flight
                && parked.delivery_in_flight.is_none()
                && (parked.queue.is_empty() || parked.queue_held)
                && parked.background_work() == 0
                && !self.rewind_requests.contains_key(session_id);
            let needs_restart = matches!(parked.runtime, Runtime::Idle)
                && !parked.queue.is_empty()
                && !parked.queue_held;
            if parked.draft && self.archived_sharing_affected(&parked.meta) {
                self.archived_revision += 1;
            }
            self.residents.live.insert(session_id.to_string(), parked);
            self.schedule_timeline_load(
                session_id.to_string(),
                TimelineLoadTarget::Active { mark_idle },
                cx,
            );
            if self.dispatch_next_queued(session_id, cx).is_err() {
                self.report_error(RuntimeError::ProcessGone, cx);
            }
            if needs_restart {
                self.ensure_started(session_id, cx);
            }
            self.refresh_git_status(session_id, cx);
            self.reschedule_scheduled_wake(cx);
            return;
        }

        log::info!(
            "opening session {} (resume cursor: {})",
            meta.id,
            meta.resume_cursor.is_some()
        );
        let session_id = meta.id.clone();
        let provider_commands = self.cached_provider_commands_for(&meta);
        let mut active = ActiveSession::new(meta, false, provider_commands);
        self.adopt_stored_queue(&mut active, cx);
        self.restore_terminal_workspace(&mut active);
        self.residents.live.insert(session_id.clone(), active);
        self.schedule_timeline_load(
            session_id.clone(),
            TimelineLoadTarget::Active { mark_idle: true },
            cx,
        );
        self.refresh_git_status(&session_id, cx);
    }
}

fn move_meta(meta: &mut SessionMeta, cwd: PathBuf) -> Option<AgentEvent> {
    let from = std::mem::replace(&mut meta.cwd, cwd);
    let sessions_move = meta.provider.caps().session_move
        && meta.resume_cursor.is_some()
        && meta.moved_from.is_none();
    if let Some(dual) = &mut meta.dual {
        dual.directory_changed(sessions_move);
    }
    if sessions_move {
        return Some(AgentEvent::SessionMoved {
            from,
            to: meta.cwd.clone(),
            parent_item_id: None,
        });
    }
    meta.moved_from.get_or_insert(from);
    meta.resume_cursor = None;
    meta.pending_fork = None;
    None
}

fn project_root_error(error: std::io::Error) -> ProtocolError {
    let code = match error.kind() {
        std::io::ErrorKind::InvalidInput | std::io::ErrorKind::AlreadyExists => {
            "invalid_project_root"
        }
        _ => "move_project_failed",
    };
    ProtocolError::new(code, error.to_string())
}

pub(super) fn project_directory_error(error: std::io::Error) -> ProtocolError {
    let code = if error.kind() == std::io::ErrorKind::InvalidInput {
        "invalid_project_root"
    } else {
        "create_project_failed"
    };
    ProtocolError::new(code, error.to_string())
}

pub(super) fn read_attachments(paths: Vec<PathBuf>) -> Result<Vec<Attachment>, String> {
    paths
        .into_iter()
        .map(|path| {
            let bytes = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            Ok(Attachment {
                media_type: tcode_core::attachments::attachment_media_type(&path, &bytes),
                data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
                source_path: Some(path.to_string_lossy().into_owned()),
            })
        })
        .collect()
}

pub(super) fn fork_refusal(availability: ForkAvailability) -> Option<&'static str> {
    match availability {
        ForkAvailability::Unsupported => Some("This provider does not support conversation forks."),
        ForkAvailability::Empty => Some("This conversation is empty and cannot be forked."),
        ForkAvailability::Running => {
            Some("Wait for the running turn to finish before forking this conversation.")
        }
        ForkAvailability::Available => None,
    }
}

fn unknown_project() -> ProtocolError {
    ProtocolError::new("unknown_project", "This project is no longer available.")
}

fn project_directory(root: &Path, cwd: Option<PathBuf>) -> Result<PathBuf, ProtocolError> {
    let cwd = match cwd {
        None => root.to_path_buf(),
        Some(cwd) if cwd.is_relative() => root.join(cwd),
        Some(cwd) => cwd,
    };
    match directory_within(root, &cwd) {
        None => Err(ProtocolError::new(
            "invalid_cwd",
            format!("{} is not a directory on this host.", cwd.display()),
        )),
        Some(true) => Ok(cwd),
        Some(false) if within_repository_worktree(root, &cwd) => Ok(cwd),
        Some(false) => Err(ProtocolError::new(
            "cwd_outside_project",
            format!(
                "{} is not inside {} or a worktree of its repository.",
                cwd.display(),
                root.display()
            ),
        )),
    }
}

pub(super) fn directory_within(root: &Path, dir: &Path) -> Option<bool> {
    let dir = fs::canonicalize(dir).ok().filter(|dir| dir.is_dir())?;
    let root = fs::canonicalize(root).ok()?;
    Some(dir.starts_with(root))
}

#[cfg(test)]
#[path = "sessions_tests.rs"]
mod tests;

pub(super) fn history_dirs(
    settings: &Settings,
    kind: ProviderKind,
) -> Vec<(Option<String>, PathBuf)> {
    settings
        .profiles_for_kind(kind)
        .into_iter()
        .filter_map(|profile| {
            let env = super::providers::launch_env_for_profile(
                settings,
                &profile.id,
                Default::default(),
                Default::default(),
            );
            let dir = agent::harness::config_dir(kind, &env)?;
            let id = (profile.id != Settings::builtin_profile_id(kind)).then_some(profile.id);
            Some((id, dir))
        })
        .collect()
}
