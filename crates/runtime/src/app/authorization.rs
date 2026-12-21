use std::path::Component;

use super::space_policy::policy_error;
use super::*;
use tcode_protocol::{ClientPayload, Command, Principal, Query};

fn refusal(kind: &str) -> ProtocolError {
    ProtocolError::out_of_scope(format!("{kind} is outside this space"))
}

impl AppState {
    pub(crate) fn observe_principal(&mut self, principal: &Principal) -> bool {
        let mut changed = false;
        if let Principal::Space {
            space_id,
            project_ids,
            policy_revision,
            policy,
            ..
        } = principal
        {
            let revision = self
                .space_policy_revisions
                .entry(space_id.clone())
                .or_default();
            if *policy_revision < *revision {
                return false;
            }
            *revision = *policy_revision;
            if self.space_policies.get(space_id) != Some(policy) {
                self.space_policies.insert(space_id.clone(), policy.clone());
                changed = true;
            }
            let projects = project_ids.iter().cloned().collect();
            if self.space_scopes.get(space_id) != Some(&projects) {
                self.space_scopes.insert(space_id.clone(), projects);
                self.space_archives_revision = None;
            }
            self.refresh_space_archives();
        }
        changed
    }

    pub(crate) fn session_in_scope(&self, id: &str, principal: &Principal) -> bool {
        match principal {
            Principal::Full | Principal::Viewer { .. } => true,
            Principal::Machine { .. } => false,
            Principal::Space { project_ids, .. } => self.find_meta(id).is_some_and(|meta| {
                meta.project_id
                    .as_ref()
                    .is_some_and(|id| project_ids.contains(id))
            }),
        }
    }

    fn scoped_metas<'a>(
        &'a self,
        project_ids: &'a [String],
    ) -> impl Iterator<Item = &'a SessionMeta> {
        self.sessions
            .iter()
            .chain(self.residents.values().map(|session| &session.meta))
            .filter(|meta| {
                meta.project_id
                    .as_ref()
                    .is_some_and(|id| project_ids.contains(id))
            })
    }

    pub(super) fn terminal_owner(&self, terminal_id: u64) -> Option<&str> {
        self.residents
            .ids()
            .find(|id| {
                self.resident(id).is_some_and(|session| {
                    session.terminal_workspace.terminal(terminal_id).is_some()
                })
            })
            .or_else(|| {
                self.terminal_workspaces
                    .iter()
                    .find_map(|(destination, workspace)| {
                        workspace.terminal(terminal_id)?;
                        match destination {
                            ConversationDestination::Thread(id) => Some(id.as_str()),
                            ConversationDestination::ProjectDraft(_) => None,
                        }
                    })
            })
    }

    pub(crate) fn authorize(
        &self,
        principal: &Principal,
        payload: &ClientPayload,
        cx: &HostCx,
    ) -> Result<(), ProtocolError> {
        match principal {
            Principal::Full => match payload {
                ClientPayload::Query(Query::Machine(_)) => Err(ProtocolError::out_of_scope(
                    "only another machine of the group sends machine requests",
                )),
                _ => Ok(()),
            },
            Principal::Machine { .. } => match payload {
                ClientPayload::Query(Query::Machine(_) | Query::UpdateTo(_)) => Ok(()),
                _ => Err(ProtocolError::out_of_scope(
                    "a machine of the group sends only machine requests",
                )),
            },
            Principal::Viewer { .. } => authorize_viewer(payload),
            Principal::Space {
                project_ids,
                space_id,
                policy,
                ..
            } => self.authorize_space(principal, project_ids, space_id, policy, payload, cx),
        }
    }

    fn authorize_space(
        &self,
        principal: &Principal,
        project_ids: &[String],
        space_id: &str,
        policy: &tcode_protocol::SpacePolicy,
        payload: &ClientPayload,
        cx: &HostCx,
    ) -> Result<(), ProtocolError> {
        let policy = self.space_policies.get(space_id).unwrap_or(policy);
        let terminals = || {
            policy
                .terminals
                .then_some(())
                .ok_or_else(|| policy_error("this space does not allow terminals"))
        };
        let git_remote = || {
            policy.git_remote.then_some(()).ok_or_else(|| {
                policy_error("this space does not allow pushing, pulling or pull requests")
            })
        };
        let setup = |id: &str| self.session_setup_allowed(policy, id);
        let provider_of = |id: &str| {
            self.current_meta(id)
                .map(|meta| meta.provider)
                .ok_or_else(|| refusal("session"))
        };
        let session = |id: &str| {
            self.session_in_scope(id, principal)
                .then_some(())
                .ok_or_else(|| refusal("session"))
        };
        let terminal = |id| {
            self.terminal_owner(id)
                .filter(|owner| self.session_in_scope(owner, principal))
                .ok_or_else(|| refusal("terminal"))
        };
        macro_rules! space_topic_match {
            ($topic:expr, $space_id:expr, $policy:expr, $terminals:ident, $terminal:ident, $session:ident) => {
                match $topic {
                    Topic::Scope => Ok(()),
                    Topic::SpaceIndex { space_id: id } if id == $space_id => Ok(()),
                    Topic::Terminal { terminal_id } => {
                        $terminals()?;
                        $terminal(*terminal_id).map(|_| ())
                    }
                    Topic::DevServers { session_id } if $policy.preview => $session(session_id),
                    Topic::SessionEvents { session_id }
                    | Topic::SessionStatus { session_id }
                    | Topic::SessionPlan { session_id }
                    | Topic::GitStatus { session_id }
                    | Topic::CommandOutput { session_id, .. } => $session(session_id),
                    Topic::Index
                    | Topic::Settings
                    | Topic::Providers
                    | Topic::RuntimeEvents
                    | Topic::Hosting
                    | Topic::StorageMigration
                    | Topic::DiskUsage
                    | Topic::ProjectMoves
                    | Topic::SpeechModel
                    | Topic::Dictation { .. }
                    | Topic::SpaceIndex { .. }
                    | Topic::Preview { .. }
                    | Topic::PreviewSession { .. }
                    | Topic::DevServers { .. }
                    | Topic::ExternalImport { .. } => Err(refusal("subscription")),
                }
            };
        }

        macro_rules! space_command_match {
    (
        $command:expr, $session:ident, $git_remote:ident, $terminals:ident;
        unit_deny [$($ud:ident)*];
        fields_deny [$($fd:ident)*];
        session [$($s:ident)*];
        git_session [$($gs:ident)*];
        term_session [$($ts:ident)*];
        $($tail:tt)*
    ) => {
        match $command {
            $(Command::$ud => Err(refusal("command")),)*
            $(Command::$fd { .. } => Err(refusal("command")),)*
            $(Command::$s { session_id, .. } => $session(session_id),)*
            $(Command::$gs { session_id, .. } => { $git_remote()?; $session(session_id) })*
            $(Command::$ts { session_id, .. } => { $terminals()?; $session(session_id) })*
            $($tail)*
        }
    };
}

        macro_rules! space_query_match {
    (
        $query:expr, $session:ident;
        allow_unit [$($au:ident)*];
        allow_fields [$($af:ident)*];
        session [$($s:ident)*];
        deny_unit [$($du:ident)*];
        deny_fields [$($df:ident)*];
        $($tail:tt)*
    ) => {
        match $query {
            $(Query::$au => Ok(()),)*
            $(Query::$af { .. } => Ok(()),)*
            $(Query::$s { session_id, .. } => $session(session_id),)*
            $(Query::$du => Err(refusal("query")),)*
            $(Query::$df { .. } => Err(refusal("query")),)*
            $($tail)*
        }
    };
}

        match payload {
            ClientPayload::Unsubscribe(_) => Ok(()),
            ClientPayload::Subscribe(subscription) => space_topic_match!(
                &subscription.topic,
                space_id,
                policy,
                terminals,
                terminal,
                session
            ),
            ClientPayload::Command(command) => space_command_match! {
                command, session, git_remote, terminals;
                unit_deny [
                    StartScratchDraft OpenLatestSession ShutdownAllAndFlush ApplyPendingRelaunch
                    RefreshCollaborationTemplates ResetSettings CycleProjectSort ReloadProvider
                    RefreshHostCredentials RefreshProviderStatus RefreshProviderUsage
                    CheckProviderVersions MeasureDiskUsage CancelProviderUpdate RefreshAcpRegistry
                    DownloadTcodeUpdate OpenTcodeDownload DownloadSpeechModel
                    CancelSpeechModelDownload DeleteSpeechModel
                ];
                fields_deny [
                    ApplyTcodeUpdate DeleteSession ControlRemoteChild RestoreDraft MarkSessionRead MarkSessionUnread
                    DeleteProject MoveProject ResumeProjectMove CancelProjectMove CreateProject
                    CreateNewProject SetProjectIcon SetProjectRoot StartExternalImport
                    PatchSettings ResearchModel SetSidebarCollapsed
                    ToggleFavoriteModel ToggleProjectCollapsed PreviewReply ShowPreviewHere
                    ReportPreviewTabs ReportPreviewInput SetHostToken VerifyHostToken
                    SetProfileSecret UpdateProfileSettings CreateThirdPartyProfile
                    CreateAccountProfile DeleteProfile StartProviderLogin SubmitProviderLoginCode
                    CancelProviderLogin LogoutProvider UpdateProviders RefreshModels
                    RefreshAcpCatalog InstallAcpAgent CancelAcpInstall RemoveAcpAgent
                    AddCustomAcpAgent UpdateAcpAgent RefreshProviderPlugins InstallProviderPlugin
                    UninstallProviderPlugin SetProviderPluginEnabled UpdateProviderPlugin
                    AddProviderMarketplace RemoveProviderMarketplace ResolvePluginChallenge
                    CancelPluginOperation StopPluginListing DictationAudio FinishDictation
                    SuspendThreads
                ];
                session [
                    Interrupt StopBackgroundTask MoveToBackground ForceTerminate RenameSession
                    CancelTitleGeneration ArchiveSession UnarchiveSession SettleChildren
                    SettleSession SetFollowUp SetParked DismissSettleSuggestion RevokeSelfSettle
                    StopWatchingThreads CancelConditionWatches SetConditionWatchesPaused CancelAgent UnsettleSession SetAutoSettle PinSession
                    UnpinSession ReorderPinned RewindTurn PreviewRewind UndoRewind
                    OpenRewoundBranch AddReviewComment RemoveReviewComment LoadBranches
                    CheckoutBranch MergeWorktree SetDraftWorkspace SetDraftText
                ];
                git_session [
                    LinkPullRequest UnlinkPullRequest SetPullRequestFilesViewed
                    RefreshPullRequest RunPullRequestAction StopStackRebase
                    EditPullRequestReviewDraft WatchPullRequest SetPullRequestWatchesPaused
                ];
                term_session [
                    SetTerminalHeight ToggleTerminalPanel CloseTerminalPanel
                    RestartTerminal NewTerminal SplitTerminal
                ];
                Command::ClearRelaunchMarker => Ok(()),
                Command::WriteRelaunchMarker { session_id: Some(session_id), .. } => session(session_id),
                Command::WriteRelaunchMarker { session_id: None, .. } => Err(refusal("command")),
                Command::StartDraft { project_id, cwd } => {
                    let project = self.projects.iter().find(|p| &p.id == project_id && project_ids.contains(&p.id)).ok_or_else(|| refusal("project"))?;
                    (cwd == &project.root || self.scoped_metas(project_ids).any(|m| m.project_id.as_ref() == Some(project_id) && m.worktree.is_some() && &m.cwd == cwd)).then_some(()).ok_or_else(|| refusal("workspace"))
                }
                Command::TerminalInput { terminal_id, .. } | Command::ResizeTerminal { terminal_id, .. } | Command::ClearTerminal { terminal_id } => {
                    terminals()?;
                    terminal(*terminal_id).map(|_| ())
                }
                Command::ActivateTerminal { session_id, terminal_id } | Command::CloseTerminal { session_id, terminal_id } | Command::CaptureTerminalSelection { session_id, terminal_id, .. } => {
                    terminals()?;
                    session(session_id)?;
                    (terminal(*terminal_id)? == session_id).then_some(()).ok_or_else(|| refusal("terminal"))
                }
                Command::RespondApproval { session_id, request_id, .. } => {
                    session(session_id)?;
                    let request = self.approval_requests(session_id).iter().find(|r| &r.id == request_id).ok_or_else(|| refusal("approval request"))?;
                    if policy.approval == tcode_protocol::SpaceApproval::ReviewedOnly && !matches!(request.kind, agent::ApprovalKind::Plan { .. }) {
                        return Err(policy_error("in this space the agent's harness settles approvals itself"));
                    }
                    Ok(())
                }
                Command::RespondUserInput { session_id, request_id, .. } => {
                    session(session_id)?;
                    self.resident(session_id).and_then(|s| s.timeline.pending_user_input.as_ref()).is_some_and(|r| &r.request_id == request_id).then_some(()).ok_or_else(|| refusal("input request"))
                }
                Command::SteerQueued { session_id, id } => {
                    session(session_id)?;
                    setup(session_id)?;
                    let active = self.resident(session_id).ok_or_else(|| refusal("queued message"))?;
                    let message = active.queue.iter().find(|m| m.id == *id).ok_or_else(|| refusal("queued message"))?;
                    if self.queued_held(active, message) {
                        return Err(policy_error("this space does not allow the thread as it is now"));
                    }
                    Ok(())
                }
                Command::DropQueued { session_id, id } => {
                    session(session_id)?;
                    self.resident(session_id).is_some_and(|s| s.queue.iter().any(|m| m.id == *id)).then_some(()).ok_or_else(|| refusal("queued message"))
                }
                Command::MoveQueued { session_id, id, before } => {
                    session(session_id)?;
                    self.resident(session_id).is_some_and(|s| [Some(*id), *before].into_iter().flatten().all(|id| s.queue.iter().any(|m| m.id == id))).then_some(()).ok_or_else(|| refusal("queued message"))
                }
                Command::RemoveTerminalContext { session_id, context_id } => {
                    session(session_id)?;
                    self.resident(session_id).is_some_and(|s| s.terminal_workspace.contexts.iter().any(|c| c.id == *context_id)).then_some(()).ok_or_else(|| refusal("terminal context"))
                }
                Command::SendTurn { session_id, attachment_paths, .. } | Command::ScheduleTurn { session_id, attachment_paths, .. } | Command::ConfirmRelayAndSend { session_id, attachment_paths, .. } | Command::Steer { session_id, attachment_paths, .. } => {
                    session(session_id)?;
                    setup(session_id)?;
                    attachment_paths.iter().try_for_each(|path| self.authorize_attachment(path, project_ids, cx))
                }
                Command::RetryTurn { session_id, .. } | Command::CompactContext { session_id } | Command::AskSideQuestion { session_id, .. } | Command::SetGoal { session_id, .. } | Command::ClearGoal { session_id } => {
                    session(session_id)?;
                    setup(session_id)
                }
                Command::RegenerateSessionTitle { session_id } => {
                    session(session_id)?;
                    match self.sessions.iter().find(|m| &m.id == session_id) {
                        Some(thread) => self.setup_allowed(policy, &self.title_session_meta(thread, Some(policy))),
                        None => Err(refusal("session")),
                    }
                }
                Command::SetActiveModel { session_id, provider, model, profile_id } => {
                    session(session_id)?;
                    self.model_allowed(policy, *provider, profile_id.as_deref(), model.as_deref())
                }
                Command::SetActiveCollaboration { session_id, collaboration_id } => {
                    session(session_id)?;
                    match self.settings.collaboration(collaboration_id) {
                        Some(c) => self.model_allowed(policy, c.lead.provider, c.lead.profile_id.as_deref(), Some(&c.lead.model)),
                        None => Err(refusal("collaboration")),
                    }
                }
                Command::SetActiveOption { session_id, id, value, .. } => {
                    session(session_id)?;
                    self.option_allowed(policy, provider_of(session_id)?, id, value.as_ref())
                }
                Command::SetActiveAcpAgent { session_id, id, model } => {
                    session(session_id)?;
                    policy.agent(Settings::builtin_profile_id(ProviderKind::Acp)).is_some_and(|a| a.allows_acp_agent(Some(id))).then_some(()).ok_or_else(|| policy_error("this space does not allow that ACP agent"))?;
                    let model = model.as_deref()
                        .or_else(|| self.acp_selection_default(id))
                        .or_else(|| self.acp_default_model(id));
                    self.model_allowed(policy, ProviderKind::Acp, None, model)
                }
                Command::RunGitAction { session_id, action, .. } => {
                    session(session_id)?;
                    if action.remote() { git_remote()?; }
                    Ok(())
                }
                Command::ForkThread { id, .. } => session(id),
                Command::RestoreCutOff { session_ids } => session_ids.iter().try_for_each(|id| {
                    session(id)?;
                    setup(id)
                }),
                Command::DismissCutOff { session_ids } => session_ids.iter().try_for_each(|id| session(id)),
                Command::MoveSession { session_id, project_id, .. } => {
                    session(session_id)?;
                    project_ids.contains(project_id).then_some(()).ok_or_else(|| refusal("project"))
                }
            },
            ClientPayload::Query(query) => space_query_match! {
                query, session;
                allow_unit [Ping ArchivedSessions];
                allow_fields [SearchSessionContent SettledSessions FindSettledSessions ThreadFamily];
                session [
                    SessionHistoryPage ListActiveWorkspace RenderThreadExport ReadItemOutput
                    ThreadAnchorTurn ThreadTurnMarks ReadItemImage ReadItemImagePreview
                    BeginUpload WriteUpload DiscardUpload
                ];
                deny_unit [ComputerUsePermissions CollaborationTemplates ScanExternalHistory];
                deny_fields [Hosting ControlActivity NativeMcpServers ProjectMovePreview MovedThread BrowseDirectories];
                Query::Machine(_) | Query::UpdateTo(_) | Query::UpdateMachine { .. } => Err(refusal("query")),
                Query::GenerateCommitMessage { session_id, .. } => { session(session_id)?; setup(session_id) }
                Query::PullRequest { session_id, .. } => { git_remote()?; session(session_id) }
                Query::ReadProjectIcon { project_id, .. } => self.projects.iter().any(|p| &p.id == project_id && project_ids.contains(&p.id)).then_some(()).ok_or_else(|| refusal("project")),
                Query::LoadGitDiff { cwd, .. } => self.authorize_path(cwd, project_ids, PathAccess::Workspace, cx),
                Query::ReadFileBytes { path, .. } | Query::ReadImagePreview { path, .. } | Query::ReadFilePreview { path } | Query::ReadIconImage { path } | Query::BrowseIconImages { directory: path } => self.authorize_path(path, project_ids, PathAccess::Descendant, cx),
                Query::RemoveUserFile { path } => self.authorize_path(path, project_ids, PathAccess::AttachmentDescendant, cx),
                Query::SaveAttachment { dir, .. } => self.authorize_path(dir, project_ids, PathAccess::Attachment, cx),
            },
        }
    }

    pub(super) fn authorize_attachment(
        &self,
        path: &Path,
        projects: &[String],
        cx: &HostCx,
    ) -> Result<(), ProtocolError> {
        self.authorize_path(path, projects, PathAccess::AttachmentDescendant, cx)
            .or_else(|refused| {
                self.scoped_metas(projects)
                    .any(|meta| self.user_directories.is_upload_of(&meta.id, path))
                    .then_some(())
                    .ok_or(refused)
            })
    }

    fn authorize_path(
        &self,
        path: &Path,
        projects: &[String],
        access: PathAccess,
        cx: &HostCx,
    ) -> Result<(), ProtocolError> {
        let mut roots: Vec<PathBuf> =
            if matches!(access, PathAccess::Descendant | PathAccess::Workspace) {
                self.projects
                    .iter()
                    .filter(|p| projects.contains(&p.id))
                    .map(|p| p.root.clone())
                    .collect()
            } else {
                Vec::new()
            };
        for meta in self.scoped_metas(projects) {
            if matches!(access, PathAccess::Descendant | PathAccess::Workspace) {
                roots.push(meta.cwd.clone());
            }
            if !matches!(access, PathAccess::Workspace) {
                roots.push(self.attachments_dir_for(&meta.id));
            }
        }
        let path = path.to_path_buf();
        let allowed = smol::block_on(cx.unblock(move || {
            let canonical = if matches!(access, PathAccess::Attachment) {
                canonical_destination(&path)
            } else {
                fs::canonicalize(&path).ok()
            };
            canonical.is_some_and(|path| {
                roots.into_iter().any(|root| {
                    let root = if matches!(access, PathAccess::Attachment) {
                        canonical_destination(&root)
                    } else {
                        fs::canonicalize(root).ok()
                    };
                    root.is_some_and(|root| match access {
                        PathAccess::Descendant => path.starts_with(root),
                        PathAccess::AttachmentDescendant => path != root && path.starts_with(root),
                        PathAccess::Workspace | PathAccess::Attachment => path == root,
                    })
                })
            })
        }));
        allowed.then_some(()).ok_or_else(|| refusal("path"))
    }
}

fn view_only(kind: &str) -> ProtocolError {
    ProtocolError::out_of_scope(format!(
        "this machine lets the group's devices only view; {kind} is refused"
    ))
}

macro_rules! viewer_match {
    ($enum:ident, $val:expr, $err:expr; au [$($au:ident)*]; af [$($af:ident)*]; du [$($du:ident)*]; df [$($df:ident)*]; $($tail:tt)*) => {
        match $val {
            $($enum::$au => Ok(()),)*
            $($enum::$af { .. } => Ok(()),)*
            $($enum::$du => Err(view_only($err)),)*
            $($enum::$df { .. } => Err(view_only($err)),)*
            $($tail)*
        }
    };
}

fn authorize_viewer(payload: &ClientPayload) -> Result<(), ProtocolError> {
    match payload {
        ClientPayload::Unsubscribe(_) => Ok(()),
        ClientPayload::Command(_) => Err(view_only("every command")),
        ClientPayload::Subscribe(sub) => viewer_match! {
            Topic, &sub.topic, "this subscription";
            au [Index Scope Settings Providers RuntimeEvents StorageMigration ProjectMoves];
            af [SessionEvents SessionStatus SessionPlan GitStatus CommandOutput PreviewSession DevServers];
            du [DiskUsage Hosting SpeechModel];
            df [Terminal ExternalImport Preview SpaceIndex Dictation];
        },
        ClientPayload::Query(query) => viewer_match! {
            Query, query, "this query";
            au [Ping ComputerUsePermissions ArchivedSessions CollaborationTemplates];
            af [
                SessionHistoryPage ListActiveWorkspace LoadGitDiff ReadIconImage ReadImagePreview
                ReadProjectIcon ReadFileBytes ReadFilePreview RenderThreadExport
                SearchSessionContent ReadItemOutput ThreadAnchorTurn ThreadTurnMarks
                ReadItemImage ReadItemImagePreview SettledSessions FindSettledSessions
                ThreadFamily ControlActivity NativeMcpServers MovedThread PullRequest
            ];
            du [ScanExternalHistory];
            df [
                Hosting BrowseIconImages BrowseDirectories GenerateCommitMessage
                SaveAttachment RemoveUserFile BeginUpload WriteUpload DiscardUpload
                ProjectMovePreview
            ];
            Query::Machine(_) | Query::UpdateTo(_) | Query::UpdateMachine { .. } => {
                Err(view_only("this query"))
            }
        },
    }
}

#[derive(Clone, Copy)]
enum PathAccess {
    Descendant,
    Workspace,
    Attachment,
    AttachmentDescendant,
}

fn canonical_destination(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let mut ancestor = path;
    let mut missing = Vec::new();
    loop {
        if let Ok(mut canonical) = fs::canonicalize(ancestor) {
            for name in missing.into_iter().rev() {
                canonical.push(name);
            }
            return Some(canonical);
        }
        missing.push(ancestor.file_name()?.to_os_string());
        ancestor = ancestor.parent()?;
    }
}
