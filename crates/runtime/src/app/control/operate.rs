use std::pin::Pin;

use super::*;
use crate::app::active_session::Envelope;
use crate::app::orchestrate::{resolve_child_permission, resolve_child_worktree};
use crate::app::sessions::{directory_within, fork_refusal, read_attachments};
use control_mcp::{
    ActionResponse, BatchResult, ControlThreadParams, ControlThreadResponse, CreateProjectParams,
    CreateProjectResponse, GitOp, GitParams, MoveThreadParams, MoveThreadResponse,
    NotifyWhenParams, Outcome, PatchSettingsParams, PullRequestOp, PullRequestParams, RewindParams,
    RewindScope, RunChange, RunOp, RunResult, SendDelivery, SendMessageParams, SendMode,
    SendResponse, SendResult, SetModelGuideParams, StartThreadParams, StartThreadResponse,
    Workspace,
};
use tcode_core::control::{StartedBy, WatchEvent, action};
use tcode_core::mention::{AgentTarget, MentionRef};
use tcode_core::project::{ChildExpectation, OwnedWorktree};
use tcode_core::pull_request::PullRequestSource;
use tcode_core::settings::{provider_from_key, provider_key};
use tcode_protocol::{
    Command, CommandResponse, PullRequestAction, PullRequestActionResult, QueuedPending,
};
use tcode_services::worktree::ChildWorktree;

type ActionWork = Pin<Box<dyn Future<Output = Result<Option<serde_json::Value>, String>> + Send>>;

enum StartPlan {
    Started(serde_json::Value),
    Install {
        meta: Box<SessionMeta>,
        message: String,
        notify: Vec<WatchEvent>,
        attachments: Vec<Attachment>,
        isolate: bool,
    },
}

fn batch(target: &str, outcome: Outcome, reason: impl Into<String>) -> BatchResult {
    BatchResult {
        target: target.to_owned(),
        outcome,
        reason: Some(reason.into()),
        side_effects: None,
    }
}

fn request_key(caller: &Caller, tool: &str, request_id: &str) -> String {
    match &caller.machine {
        Some(remote) => format!(
            "{}@{}/{tool}/{request_id}",
            caller.thread_id, remote.peer.id
        ),
        None => format!("{}/{tool}/{request_id}", caller.thread_id),
    }
}

fn action_now(thread_id: &str, outcome: Outcome, reason: impl Into<String>) -> Answer {
    Answer::Now(to_json(&ActionResponse {
        thread_id: thread_id.to_owned(),
        outcome,
        reason: Some(reason.into()),
        output: None,
    }))
}

fn action_later(thread_id: String, work: ActionWork, cx: &HostCx) -> Answer {
    Answer::Later(cx.spawn_background(async move {
        let response = match work.await {
            Ok(output) => ActionResponse {
                thread_id,
                outcome: Outcome::Applied,
                reason: None,
                output,
            },
            Err(reason) => ActionResponse {
                thread_id,
                outcome: Outcome::Failed,
                reason: Some(reason),
                output: None,
            },
        };
        to_json(&response)
    }))
}

fn approval_option_refusal(provider: ProviderKind, id: &str) -> Option<String> {
    agent::option_governs_approvals(provider, id).then(|| {
        format!("refused: option {id} sets the permission mode, which only the user changes")
    })
}

pub(super) fn settings_patch_never_exposed(patch: &SettingsPatch) -> bool {
    !patch.is_display_preference()
}

fn cwd_inside(root: &Path, cwd: &str) -> Result<PathBuf, String> {
    let relative = Path::new(cwd);
    let outside = || "refused: cwd must be inside the project".to_string();
    if relative.is_absolute()
        || relative.components().any(|part| {
            !matches!(
                part,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
    {
        return Err(outside());
    }
    let joined = relative
        .components()
        .filter(|part| matches!(part, std::path::Component::Normal(_)))
        .fold(root.to_path_buf(), |path, part| path.join(part));
    match directory_within(root, &joined) {
        None => Err(format!(
            "invalid cwd: {} is not a directory on this host",
            joined.display()
        )),
        Some(false) => Err(outside()),
        Some(true) => Ok(joined),
    }
}

fn sent_by(caller: &Caller) -> &[Attachment] {
    caller
        .machine
        .as_ref()
        .map_or(&[], |remote| remote.attachments.as_slice())
}

struct SentFile {
    ext: String,
    bytes: Vec<u8>,
    data_base64: String,
}

fn sent_files(caller: &Caller) -> Result<Vec<SentFile>, String> {
    sent_by(caller)
        .iter()
        .map(|attachment| {
            let ext = attachment
                .source_path
                .as_deref()
                .and_then(|name| Path::new(name).extension())
                .and_then(|ext| ext.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !tcode_core::attachments::is_safe_extension(&ext) {
                return Err("refused: an attachment came without a file type".to_owned());
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(&attachment.data_base64)
                .map_err(|error| format!("invalid attachment: {error}"))?;
            if bytes.len() as u64 > tcode_core::attachments::MAX_BYTES {
                return Err("refused: an attachment is larger than 10 MB".to_owned());
            }
            Ok(SentFile {
                ext,
                bytes,
                data_base64: attachment.data_base64.clone(),
            })
        })
        .collect()
}

impl AppState {
    fn keep_sent_attachments(
        &self,
        thread_id: &str,
        sent: &[SentFile],
    ) -> Result<Vec<Attachment>, String> {
        let dir = self.attachments_dir_for(thread_id);
        let mut kept = Vec::new();
        for file in sent {
            match tcode_services::user_files::save_attachment(&dir, None, &file.ext, &file.bytes) {
                Ok(path) => kept.push(Attachment {
                    media_type: tcode_core::attachments::attachment_media_type(&path, &file.bytes),
                    data_base64: file.data_base64.clone(),
                    source_path: Some(path.to_string_lossy().into_owned()),
                }),
                Err(error) => {
                    for written in kept.iter().filter_map(|kept| kept.source_path.as_ref()) {
                        let _ = std::fs::remove_file(written);
                    }
                    return Err(format!("could not keep an attachment: {error}"));
                }
            }
        }
        Ok(kept)
    }

    pub(in crate::app) fn attachments_to_send(
        &self,
        caller: &Caller,
        paths: Option<Vec<String>>,
        cx: &HostCx,
    ) -> Result<Vec<Attachment>, String> {
        let mut read = read_attachments(self.agent_attachments(caller, paths, cx)?)?;
        for attachment in &mut read {
            attachment.source_path = attachment
                .source_path
                .as_deref()
                .and_then(|path| Path::new(path).file_name())
                .map(|name| name.to_string_lossy().into_owned());
        }
        Ok(read)
    }

    fn agent_attachments(
        &self,
        caller: &Caller,
        paths: Option<Vec<String>>,
        cx: &HostCx,
    ) -> Result<Vec<PathBuf>, String> {
        let projects: Vec<String> = self
            .projects
            .iter()
            .filter(|project| caller.holds_project(&project.id))
            .map(|project| project.id.clone())
            .collect();
        paths
            .unwrap_or_default()
            .into_iter()
            .map(PathBuf::from)
            .map(|path| {
                self.authorize_attachment(&path, &projects, cx)
                    .map(|()| path.clone())
                    .map_err(|_| {
                        format!(
                            "refused: attachment {} is not in a thread's attachments folder",
                            path.display()
                        )
                    })
            })
            .collect()
    }

    fn agent_write_refusal(&self, target: &str) -> Option<String> {
        let Some(meta) = self.find_meta(target) else {
            return Some("unknown thread".into());
        };
        if meta.archived_at.is_some() {
            return Some("archived: unarchive the thread first".into());
        }
        if Self::conversation_read_only(&meta) {
            return Some("read-only: a native subagent's mirror takes no writes".into());
        }
        if self.resident(target).is_some_and(|session| session.draft) {
            return Some("draft: an unsent draft belongs to its composer".into());
        }
        None
    }

    fn ensure_resident(&mut self, target: &str, cx: &mut HostCx) {
        if self.resident(target).is_none()
            && let Some(meta) = self.find_meta(target)
        {
            self.load_background_session(meta, cx);
        }
    }

    fn idempotent(
        &mut self,
        caller: &Caller,
        tool: &str,
        request_id: Option<&str>,
        build: impl FnOnce(&mut Self) -> Result<serde_json::Value, String>,
    ) -> Result<serde_json::Value, String> {
        let key = request_id.map(|id| request_key(caller, tool, id));
        if let Some(mut answer) = key.as_deref().and_then(|key| self.answered(key)) {
            self.withhold_unreached(caller, &mut answer);
            return Ok(answer);
        }
        let answer = build(self)?;
        if let Some(key) = key {
            self.remember_answer(key, answer.clone());
        }
        Ok(answer)
    }

    pub(super) fn op_start_thread(
        &mut self,
        caller: &Caller,
        params: StartThreadParams,
        cx: &mut HostCx,
    ) -> Answer {
        match self.prepare_start_thread(caller, params, cx) {
            Err(error) => Answer::Now(Err(error)),
            Ok(StartPlan::Started(answer)) => Answer::Now(Ok(answer)),
            Ok(StartPlan::Install {
                meta,
                message,
                notify,
                attachments,
                isolate: false,
            }) => Answer::Now(self.finish_start_thread(
                caller,
                *meta,
                message,
                notify,
                attachments,
                cx,
            )),
            Ok(StartPlan::Install {
                mut meta,
                message,
                notify,
                attachments,
                isolate: true,
            }) => {
                let caller = caller.clone();
                let host_cx = cx.clone();
                let data_dir = self.store.root().clone();
                let (started, start) = smol::channel::bounded(1);
                HostCx::spawn_detached(cx, async move {
                    let (path, child_id) = (meta.cwd.clone(), meta.id.clone());
                    let installed = match host_cx
                        .unblock(move || resolve_child_worktree(path, &child_id, &data_dir))
                        .await
                    {
                        Ok((cwd, worktree)) => {
                            meta.cwd = cwd;
                            meta.worktree = Some(worktree);
                            finish_on_host(host_cx, move |state, cx| {
                                state.finish_start_thread(
                                    &caller,
                                    *meta,
                                    message,
                                    notify,
                                    attachments,
                                    cx,
                                )
                            })
                            .await
                        }
                        Err(error) => Err(error),
                    };
                    let _ = started.send(installed).await;
                });
                Answer::Later(cx.spawn_background(async move {
                    start
                        .recv()
                        .await
                        .unwrap_or_else(|_| Err("the host stopped before the call finished".into()))
                }))
            }
        }
    }

    fn prepare_start_thread(
        &mut self,
        caller: &Caller,
        mut params: StartThreadParams,
        cx: &mut HostCx,
    ) -> Result<StartPlan, String> {
        if params.request_id.trim().is_empty() {
            return Err("request_id must not be empty".into());
        }
        if let Some(started) = self.started_by_request(caller, &params.request_id) {
            return Ok(StartPlan::Started(started));
        }
        let subagent = params.subagent.unwrap_or(false);
        let attachment_paths = self.agent_attachments(caller, params.attachments, cx)?;
        let sent = sent_files(caller)?;
        if params.message.trim().is_empty()
            && attachment_paths.is_empty()
            && sent_by(caller).is_empty()
        {
            return Err("message is empty".into());
        }
        let project_id = params
            .project_id
            .or_else(|| caller.project_id.clone())
            .ok_or_else(|| "project_id is required: this thread has no project".to_string())?;
        let project = self
            .projects
            .iter()
            .find(|project| project.id == project_id)
            .cloned()
            .ok_or_else(|| format!("unknown project: {project_id}"))?;
        if !caller.holds_project(&project.id) {
            return Err(format!(
                "refused: project {} is outside the space this turn runs in",
                project.id
            ));
        }
        if self.project_moving(&project.id) {
            return Err(crate::app::machines::moves::project_moving().message);
        }
        let isolate = match params.workspace {
            Some(Workspace::Worktree) if !subagent => {
                return Err(
                    "refused: workspace worktree is only for a subagent; Tcode makes \
                            an ordinary thread's worktree only from a draft's first send. Use \
                            local, or subagent: true."
                        .into(),
                );
            }
            Some(workspace) => workspace == Workspace::Worktree,
            None => subagent && self.settings.subagents.child_worktrees,
        };
        let collaboration = params
            .collaboration
            .take()
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty());
        if let Some(id) = &collaboration {
            if subagent {
                return Err(
                    "refused: a collaboration runs in an ordinary thread, not in a subagent; pass \
                     subagent: false"
                        .into(),
                );
            }
            if let Some(name) = self
                .current_meta(&caller.thread_id)
                .filter(|meta| meta.dual.is_none())
                .and_then(|meta| meta.collaboration_id.as_deref())
                .map(|under| self.collaboration_name(under))
            {
                return Err(format!(
                    "refused: this thread already runs under the collaboration \"{name}\", which \
                     starts as subagents only its collaborators"
                ));
            }
            let Some(collaboration) = self.settings.collaboration(id) else {
                return Err(format!(
                    "unknown collaboration: {id}; get_settings lists them under collaborations"
                ));
            };
            if let Some((_, executor)) = collaboration.dual_models() {
                let effort_given = params
                    .options
                    .as_ref()
                    .is_some_and(|options| options.contains_key(agent::EFFORT_OPTION_ID));
                if effort_given {
                    return Err(format!(
                        "refused: the collaboration \"{}\" is of kind dual; its two models and their \
                         effort are set in Settings → Collaboration",
                        collaboration.name
                    ));
                }
                self.control_agents_allow(
                    executor.provider,
                    executor.profile_id.as_deref(),
                    None,
                    Some(&executor.model),
                )?;
            }
            let lead = collaboration.lead.clone();
            if params.provider.is_some() || params.model.is_some() || params.profile.is_some() {
                return Err(format!(
                    "refused: the collaboration \"{}\" leads with {}; omit provider, model and \
                     profile with collaboration",
                    collaboration.name,
                    start_thread_hint(&AgentTarget::Model(lead))
                ));
            }
            params.provider = Some(provider_key(lead.provider).to_owned());
            params.profile = lead.profile_id;
            params.model = Some(lead.model);
        }
        let provider_given = params.provider.unwrap_or_default();
        let provider = provider_from_key(&provider_given).ok_or_else(|| {
            match mentioned_agent(&provider_given) {
                Some(target) => format!(
                    "unknown provider: {}; split the tcode-agent:// link into {}",
                    provider_given.trim(),
                    start_thread_hint(&target)
                ),
                None => format!(
                    "unknown provider: {}; start_thread starts any provider list_providers lists",
                    provider_given.trim()
                ),
            }
        })?;
        let acp_agent_id = params
            .acp_agent
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty());
        if provider == ProviderKind::Acp {
            let Some(id) = acp_agent_id.as_deref() else {
                return Err(
                    "acp_agent is required when provider is acp; pass an installed agent id from list_providers"
                        .into(),
                );
            };
            let Some(agent) = self.settings.acp_agent(id) else {
                return Err(format!("unknown acp_agent: {id}"));
            };
            if !agent.enabled {
                return Err(format!("acp_agent {id} is disabled"));
            }
            if !agent.offered_for_new_sessions() {
                return Err(format!(
                    "acp_agent {id} duplicates a native provider; use that native provider instead"
                ));
            }
        } else if acp_agent_id.is_some() {
            return Err("acp_agent is only valid when provider is acp".into());
        }
        let profile_id = params
            .profile
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty() && !Settings::is_builtin_profile_id(id));
        if let Some(id) = &profile_id {
            if provider == ProviderKind::Acp {
                return Err("profile is not valid when provider is acp".into());
            }
            match self.settings.resolved_profile(id) {
                None => return Err(format!("unknown profile: {id}")),
                Some(profile) if profile.kind != provider => {
                    return Err(format!("profile {id} belongs to another provider"));
                }
                Some(_) => {}
            }
        }
        let caller_cwd = self
            .find_meta(&caller.thread_id)
            .filter(|meta| {
                caller.machine.is_none() && meta.project_id.as_deref() == Some(project.id.as_str())
            })
            .map(|meta| meta.cwd);
        let cwd = match params.cwd {
            None => caller_cwd
                .filter(|_| subagent)
                .unwrap_or_else(|| project.root.clone()),
            Some(cwd) => cwd_inside(&project.root, &cwd)?,
        };
        if !cwd.is_dir() {
            return Err(format!(
                "invalid cwd: {} is not a directory on this host",
                cwd.display()
            ));
        }
        let mut options = params.options.unwrap_or_default();
        if let Some(refusal) = options
            .keys()
            .find_map(|id| approval_option_refusal(provider, id))
        {
            return Err(refusal);
        }
        let model = params
            .model
            .map(|model| model.trim().to_owned())
            .filter(|model| !model.is_empty());
        if let Some(target) = model.as_deref().and_then(mentioned_agent) {
            return Err(format!(
                "invalid model: pass split fields instead of a tcode-agent:// link ({})",
                start_thread_hint(&target)
            ));
        }
        if provider == ProviderKind::Acp && model.is_some() {
            return Err(
                "model is not supported for acp; pass options: {\"acp:model\": \"...\"} instead"
                    .into(),
            );
        }
        self.control_agents_allow(
            provider,
            profile_id.as_deref(),
            acp_agent_id.as_deref(),
            model.as_deref(),
        )?;
        self.check_start_options(
            provider,
            acp_agent_id.as_deref(),
            model.as_deref(),
            &options,
        )?;
        if subagent && caller.machine.is_none() {
            self.collaboration_allows_collaborator(
                caller,
                provider,
                profile_id.as_deref(),
                model.as_deref(),
                &mut options,
            )?;
        }
        let mut meta = SessionMeta::new(provider, cwd, model);
        meta.collaboration_id = collaboration;
        meta.project_id = Some(project.id.clone());
        meta.profile_id = profile_id;
        meta.acp_agent_id = acp_agent_id;
        if let Some(title) = params
            .title
            .map(|title| title.trim().to_owned())
            .filter(|title| !title.is_empty())
        {
            meta.title = title;
            meta.title_origin = Some(TitleOrigin::Given);
        }
        meta.option_selections = options
            .into_iter()
            .map(|(id, value)| OptionSelection { id, value })
            .collect();
        if subagent {
            match &caller.machine {
                Some(remote) => {
                    meta.remote_parent = Some(tcode_core::control::RemoteParent {
                        machine: remote.peer.id.clone(),
                        thread_id: caller.thread_id.clone(),
                        title: remote.title.clone(),
                    });
                }
                None => meta.parent_session_id = Some(caller.thread_id.clone()),
            }
            meta.option_selections.extend(resolve_child_permission(
                permission_control(provider),
                self.settings.subagents.child_approval,
            ));
        } else {
            meta.option_selections
                .extend(self.initial_permission_selection(Some(&project.id), provider, None));
        }
        if let Some(collaboration) = meta
            .collaboration_id
            .as_deref()
            .and_then(|id| self.settings.collaboration(id))
            .cloned()
        {
            self.form_pair(&mut meta, &collaboration);
        }
        if let Some(space) = &caller.space {
            self.fit_to_policy(&space.policy, &mut meta)
                .map_err(refusal)?;
        }
        meta.started_by = Some(StartedBy {
            thread_id: caller.thread_id.clone(),
            request_id: params.request_id,
            machine: caller.machine.as_ref().map(|remote| remote.peer.id.clone()),
        });
        let mut attachments = read_attachments(attachment_paths)?;
        attachments.extend(self.keep_sent_attachments(&meta.id, &sent)?);
        Ok(StartPlan::Install {
            meta: Box::new(meta),
            message: params.message,
            notify: params.notify.unwrap_or_default(),
            attachments,
            isolate,
        })
    }

    fn collaboration_allows_collaborator(
        &self,
        caller: &Caller,
        provider: ProviderKind,
        profile_id: Option<&str>,
        model: Option<&str>,
        options: &mut serde_json::Map<String, serde_json::Value>,
    ) -> Result<(), String> {
        let Some(collaboration) = self
            .current_meta(&caller.thread_id)
            .filter(|meta| meta.dual.is_none())
            .and_then(|meta| meta.collaboration_id.as_deref())
            .and_then(|id| self.settings.collaboration(id))
        else {
            return Ok(());
        };
        if let Some(member) = model.and_then(|model| {
            collaboration
                .members
                .iter()
                .find(|member| member.model.is(provider, profile_id, model))
        }) {
            let asked = options
                .get(agent::EFFORT_OPTION_ID)
                .and_then(serde_json::Value::as_str);
            return match member.effort(asked) {
                Ok(Some(effort)) if asked.is_none() => {
                    options.insert(agent::EFFORT_OPTION_ID.to_owned(), effort.into());
                    Ok(())
                }
                Ok(_) => Ok(()),
                Err(allowed) => Err(format!(
                    "refused: the collaboration \"{}\" starts {} with options {{\"{}\": …}} set to \
                     one of: {}. The user changes them in Settings → Collaboration.",
                    collaboration.name,
                    member.model.model,
                    agent::EFFORT_OPTION_ID,
                    allowed.join(", ")
                )),
            };
        }
        let collaborators: Vec<String> = collaboration
            .members
            .iter()
            .map(|member| {
                let profile = match &member.model.profile_id {
                    Some(profile) => format!(", profile {profile}"),
                    None => String::new(),
                };
                format!(
                    "provider {}{profile}, model {}",
                    provider_key(member.model.provider),
                    member.model.model
                )
            })
            .collect();
        Err(format!(
            "refused: this thread runs under the collaboration \"{}\", which starts as subagents only \
             its collaborators, with provider, profile and model exactly as listed: {}. The user \
             changes them in Settings → Collaboration.",
            collaboration.name,
            if collaborators.is_empty() {
                "none yet".to_owned()
            } else {
                collaborators.join("; ")
            }
        ))
    }

    fn started_by_request(&self, caller: &Caller, request_id: &str) -> Option<serde_json::Value> {
        let machine = caller.machine.as_ref().map(|remote| &remote.peer.id);
        let meta = self.sessions.iter().find(|meta| {
            meta.started_by.as_ref().is_some_and(|by| {
                by.thread_id == caller.thread_id
                    && by.request_id == request_id
                    && by.machine.as_ref() == machine
            })
        })?;
        start_answer(caller, meta, false, None).ok()
    }

    fn finish_start_thread(
        &mut self,
        caller: &Caller,
        meta: SessionMeta,
        message: String,
        notify: Vec<WatchEvent>,
        attachments: Vec<Attachment>,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        if let Some(by) = &meta.started_by
            && let Some(started) = self.started_by_request(caller, &by.request_id)
        {
            return Ok(started);
        }
        if caller.machine.is_none()
            && !self
                .find_meta(&caller.thread_id)
                .is_some_and(|meta| meta.archived_at.is_none())
        {
            return Err("this thread was archived before its subagent could start".into());
        }
        let envelope = Envelope {
            sender: Some(self.caller_ref(caller)),
            sent_at: Some(cx.clock().unix_millis()),
            message_id: Some(uuid::Uuid::new_v4().to_string()),
            ..Envelope::default()
        };
        let mut started = self.control_action(caller, action::START_THREAD, None);
        started.message_id = envelope.message_id.clone();
        let leads_collaboration = meta.collaboration_id.is_some();
        let id = if meta.has_lead() {
            self.install_subagent(meta, message, attachments, envelope, cx)
        } else {
            self.install_background_thread(meta, message, attachments, envelope, cx)
        };
        if leads_collaboration {
            self.refresh_collaboration_briefs();
        }
        self.audit_action(&id, started, cx);
        let mut watch = None;
        if !notify.is_empty() {
            let params = NotifyWhenParams {
                thread_ids: vec![id.clone()],
                events: notify,
                request_id: None,
            };
            let answer = self.op_notify_when(caller, params, cx)?;
            watch = answer["id"].as_str().map(str::to_owned);
        }
        let meta = self.find_meta(&id).ok_or("unknown thread")?;
        start_answer(caller, &meta, true, watch)
    }

    pub(super) fn op_send_message(
        &mut self,
        caller: &Caller,
        params: SendMessageParams,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        self.idempotent(
            caller,
            "send_message",
            params.request_id.as_deref(),
            |this| {
                let attachment_paths = this.agent_attachments(caller, params.attachments, cx)?;
                if params.text.trim().is_empty()
                    && attachment_paths.is_empty()
                    && sent_by(caller).is_empty()
                {
                    return Err("text is empty".into());
                }
                let attachments = read_attachments(attachment_paths)?;
                let sent = sent_files(caller)?;
                let mut results = Vec::new();
                for target in &params.thread_ids {
                    results.push(this.send_agent_message(
                        caller,
                        target,
                        params.text.clone(),
                        (attachments.clone(), &sent),
                        params.mode.as_ref(),
                        cx,
                    ));
                }
                to_json(&SendResponse { results })
            },
        )
    }

    fn send_agent_message(
        &mut self,
        caller: &Caller,
        target: &str,
        text: String,
        (attachments, sent): (Vec<Attachment>, &[SentFile]),
        mode: Option<&SendMode>,
        cx: &mut HostCx,
    ) -> SendResult {
        let skipped = |reason: String| SendResult {
            result: batch(target, Outcome::Skipped, reason),
            delivery: None,
            title: None,
            machine: None,
            message_id: None,
            due: None,
        };
        if let Some(reason) = self
            .batch_target(caller, target)
            .err()
            .or_else(|| self.agent_write_refusal(target))
        {
            return skipped(reason);
        }
        self.ensure_resident(target, cx);
        let due = match mode {
            Some(SendMode::Schedule { at }) => Some(*at),
            _ => None,
        };
        let deliver_now = !matches!(mode, Some(SendMode::Queue | SendMode::Schedule { .. }));
        let command = match due {
            Some(at) => Command::ScheduleTurn {
                session_id: target.to_owned(),
                text: text.clone(),
                attachment_paths: Vec::new(),
                due: tcode_protocol::TurnDue::AtUnixSecs(at),
            },
            None => Command::SendTurn {
                session_id: target.to_owned(),
                text: text.clone(),
                attachment_paths: Vec::new(),
            },
        };
        if let Err(error) = self.validate_command_target(&command) {
            return skipped(error.message);
        }
        if deliver_now
            && let Some(space) = &caller.space
            && let Err(error) = self.session_setup_allowed(&space.policy, target)
        {
            return skipped(refusal(error));
        }
        let mut attachments = attachments;
        match self.keep_sent_attachments(target, sent) {
            Ok(kept) => attachments.extend(kept),
            Err(reason) => return skipped(reason),
        }
        let mut side_effects = Vec::new();
        if self.find_meta(target).is_some_and(|meta| meta.is_settled()) {
            side_effects.push("unsettled: a message reopens a settled thread".to_owned());
        }
        if due.is_none()
            && let Some(superseded) = self.open_subagent_expectation(caller, target, cx)
        {
            side_effects.push(
                if superseded {
                    "the report it owed for your previous message is replaced by one for this"
                } else {
                    "it owes you a report for this message"
                }
                .to_owned(),
            );
        }
        let steering = due.is_none()
            && deliver_now
            && self.resident(target).is_some_and(ActiveSession::steers_now);
        let (key, reason) = match (due, steering) {
            (Some(_), _) => (action::SEND_SCHEDULED, "scheduled"),
            (None, true) => (action::SEND_STEERED, "steered"),
            (None, false) => (action::SEND_QUEUED, "queued"),
        };
        let message_id = uuid::Uuid::new_v4().to_string();
        let envelope = Envelope {
            sender: Some(self.caller_ref(caller)),
            sent_at: Some(cx.clock().unix_millis()),
            message_id: Some(message_id.clone()),
            due: None,
            steer_when_running: deliver_now,
        };
        let mut sent = self.control_action(caller, key, None);
        sent.message_id = Some(message_id.clone());
        sent.due = due;
        self.audit_action(target, sent, cx);
        let delivery = match due {
            Some(at) => {
                self.schedule_agent_message(target, text, attachments, at, envelope, cx);
                SendDelivery::Scheduled
            }
            None if steering => {
                let default_window = self.default_context_window(target);
                if let Some(session) = self.resident_mut(target) {
                    let mut message = session.stamped(text, attachments, default_window, cx);
                    message.envelope = envelope;
                    self.steer_now_or_send(target, message, cx);
                }
                SendDelivery::Steering
            }
            None => {
                self.queue_agent_message(target, text, attachments, envelope, cx);
                self.resident(target)
                    .and_then(|session| {
                        let queued = session.queue.iter().find(|queued| {
                            queued.envelope.message_id.as_deref() == Some(message_id.as_str())
                        })?;
                        Some(match session.pending_of(queued) {
                            Some(QueuedPending::Joining) => SendDelivery::Joining,
                            Some(QueuedPending::Unsupported) => SendDelivery::QueuedUnsupported,
                            Some(QueuedPending::AfterTurn) => SendDelivery::Queued,
                            None if session.delivery_in_flight == Some(queued.id)
                                || !(session.queue_held || self.queued_held(session, queued)) =>
                            {
                                SendDelivery::Starting
                            }
                            None => SendDelivery::Queued,
                        })
                    })
                    .unwrap_or(SendDelivery::Queued)
            }
        };
        let reason = match delivery {
            SendDelivery::Starting => "started",
            _ => reason,
        };
        if delivery == SendDelivery::QueuedUnsupported {
            side_effects
                .push("the provider cannot steer this running turn; queued instead".to_owned());
        }
        SendResult {
            result: BatchResult {
                target: target.to_owned(),
                outcome: Outcome::Applied,
                reason: Some(reason.to_owned()),
                side_effects: (!side_effects.is_empty()).then_some(side_effects),
            },
            delivery: Some(delivery),
            title: self.find_meta(target).map(|meta| meta.title),
            machine: None,
            message_id: Some(message_id),
            due,
        }
    }

    fn open_subagent_expectation(
        &mut self,
        caller: &Caller,
        target: &str,
        cx: &mut HostCx,
    ) -> Option<bool> {
        let meta = self.find_meta(target)?;
        if !self.own_subagent(caller, &meta) {
            return None;
        }
        let superseded = meta.report().pending();
        self.owe_report_held_by(target, true, cx);
        let mut expectation = ChildExpectation::opened(cx.clock().unix_secs());
        expectation.delivered_item = self
            .loaded_child_timeline(target)
            .and_then(Timeline::last_report)
            .map(|(item, _)| item.to_owned());
        self.set_child_expectation(target, Some(expectation), cx);
        Some(superseded)
    }

    fn queue_agent_message(
        &mut self,
        target: &str,
        text: String,
        attachments: Vec<Attachment>,
        envelope: Envelope,
        cx: &mut HostCx,
    ) {
        self.reactivate_session(target, cx);
        let default_window = self.default_context_window(target);
        let space = cx.space.clone();
        self.queue_turn(
            target,
            |session| {
                if session.meta.cut_off.is_some() {
                    session.queue_held = false;
                }
                session.push_queued(text, attachments);
                session.stamp_origin(default_window, MessageOrigin::Agent, space);
                session.seal_last(envelope);
            },
            cx,
        );
    }

    fn schedule_agent_message(
        &mut self,
        target: &str,
        text: String,
        attachments: Vec<Attachment>,
        at: u64,
        envelope: Envelope,
        cx: &mut HostCx,
    ) {
        let default_window = self.default_context_window(target);
        let Some(session) = self.resident_mut(target) else {
            return;
        };
        session.push_scheduled(text, attachments, UNIX_EPOCH + Duration::from_secs(at));
        session.stamp_origin(default_window, MessageOrigin::Agent, cx.space.clone());
        session.seal_last(Envelope {
            steer_when_running: false,
            ..envelope
        });
        let idle = matches!(session.runtime, Runtime::Idle);
        self.reactivate_session(target, cx);
        if idle {
            self.ensure_started(target, cx);
        }
        self.reschedule_scheduled_wake(cx);
    }

    pub(super) fn op_control_thread(
        &mut self,
        caller: &Caller,
        params: ControlThreadParams,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        self.idempotent(
            caller,
            "control_thread",
            params.request_id.as_deref(),
            |this| {
                let mut results = Vec::new();
                for change in params.changes {
                    results.push(this.run_change(caller, change, cx));
                }
                to_json(&ControlThreadResponse { results })
            },
        )
    }

    fn run_change(&mut self, caller: &Caller, change: RunChange, cx: &mut HostCx) -> RunResult {
        let target = change.thread_id;
        let (result, new_thread_id) = match self.apply_run_op(caller, &target, change.op, cx) {
            Ok((done, new_thread_id)) => (batch(&target, Outcome::Applied, done), new_thread_id),
            Err((outcome, reason)) => (batch(&target, outcome, reason), None),
        };
        RunResult {
            result,
            new_thread_id,
        }
    }

    fn apply_run_op(
        &mut self,
        caller: &Caller,
        target: &str,
        op: RunOp,
        cx: &mut HostCx,
    ) -> Result<(&'static str, Option<String>), (Outcome, String)> {
        let skipped = |reason: String| (Outcome::Skipped, reason);
        let failed = |reason: String| (Outcome::Failed, reason);
        if let Some(reason) = self
            .batch_target(caller, target)
            .err()
            .or_else(|| self.inbound_run_refusal(caller, &op))
            .or_else(|| self.agent_write_refusal(target))
        {
            return Err(skipped(reason));
        }
        self.ensure_resident(target, cx);
        let meta = self
            .find_meta(target)
            .ok_or_else(|| skipped("unknown thread".into()))?;
        let of_the_scheme = match &op {
            RunOp::SetModel { .. } => true,
            RunOp::SetOption { id, .. } => id == agent::EFFORT_OPTION_ID,
            _ => false,
        };
        if of_the_scheme && meta.dual.is_some() {
            return Err(failed(
                "this thread runs a Dual collaboration; its two models and their effort are set in Settings → Collaboration".into(),
            ));
        }
        let session_id = target.to_owned();
        if let RunOp::Cancel = op {
            if !self.own_subagent(caller, &meta) {
                return Err(skipped(
                    "not your subagent: cancel stops only your own".into(),
                ));
            }
            if caller.machine.is_none() {
                self.validate_command_target(&Command::CancelAgent { session_id })
                    .map_err(|error| skipped(error.message))?;
            }
            self.cancel_child(target, cx);
            self.audit(caller, target, action::CANCEL, None, cx);
            return Ok(("cancelled; its result is not delivered", None));
        }
        let validate = |state: &Self, command: &Command| {
            state
                .validate_command_target(command)
                .map_err(|error| skipped(error.message))
        };
        let mut new_thread_id = None;
        let (done, key, detail) = match op {
            RunOp::Interrupt => {
                validate(self, &Command::Interrupt { session_id })?;
                let running = self
                    .resident(target)
                    .is_some_and(|session| session.turn_in_flight || session.timeline.turn_running);
                let preparing = !running
                    && self
                        .resident(target)
                        .is_some_and(|session| session.preparing_turn());
                self.interrupt(target, false, cx)
                    .map_err(|error| failed(error.message))?;
                let msg = if running {
                    "interrupted"
                } else if preparing {
                    "the provider is still getting ready; its queued messages stay queued"
                } else {
                    "nothing was running"
                };
                (msg, action::INTERRUPT, None)
            }
            RunOp::Retry { turn } => {
                validate(
                    self,
                    &Command::RetryTurn {
                        session_id,
                        turn_id: turn.clone(),
                    },
                )?;
                self.retry_turn(target, turn.clone(), cx)
                    .map_err(|error| failed(error.message))?;
                ("retrying", action::RETRY, Some(turn))
            }
            RunOp::Compact => {
                if !meta.provider.caps().manual_compaction {
                    return Err(skipped(format!(
                        "{} has no manual compaction",
                        meta.provider.display_name()
                    )));
                }
                validate(self, &Command::CompactContext { session_id })?;
                self.compact_context(target, cx)
                    .map_err(|error| failed(error.message))?;
                ("compacting", action::COMPACT, None)
            }
            RunOp::SetModel { model } => {
                validate(
                    self,
                    &Command::SetActiveModel {
                        session_id,
                        provider: meta.provider,
                        model: Some(model.clone()),
                        profile_id: meta.profile_id.clone(),
                    },
                )?;
                self.control_agents_allow(
                    meta.provider,
                    meta.profile_id.as_deref(),
                    None,
                    Some(&model),
                )
                .map_err(skipped)?;
                self.set_active_model(
                    target,
                    meta.provider,
                    Some(model.clone()),
                    meta.profile_id.clone(),
                    cx,
                );
                self.release_policy_holds(target, cx);
                (
                    "model set; it takes effect from the next turn",
                    action::SET_MODEL,
                    Some(model),
                )
            }
            RunOp::SetOption { id, value } => {
                if let Some(refusal) = approval_option_refusal(meta.provider, &id) {
                    return Err(failed(refusal));
                }
                validate(
                    self,
                    &Command::SetActiveOption {
                        session_id,
                        id: id.clone(),
                        value: Some(value.clone()),
                    },
                )?;
                self.set_active_option(target, &id, Some(value), cx);
                self.release_policy_holds(target, cx);
                ("option set", action::SET_OPTION, Some(id))
            }
            RunOp::Fork | RunOp::ForkAt { .. } => {
                let (at, detail) = match op {
                    RunOp::Fork => {
                        if let Some(refusal) = fork_refusal(Self::session_fork_availability(
                            &meta,
                            self.resident(target),
                        )) {
                            return Err(failed(refusal.into()));
                        }
                        (None, None)
                    }
                    RunOp::ForkAt { turn } => {
                        let active = self.resident(target).ok_or_else(|| {
                            failed("this thread's history is not loaded on the host".into())
                        })?;
                        let checkpoint_id = active
                            .timeline
                            .turns
                            .get(turn)
                            .ok_or_else(|| failed(format!("there is no turn {turn}")))?
                            .provider_checkpoint_id
                            .clone();
                        let at = tcode_protocol::ForkAt {
                            turn,
                            checkpoint_id,
                        };
                        if self.fork_plan(active, &at).is_none() {
                            return Err(failed(format!(
                                "this thread cannot fork through turn {turn}"
                            )));
                        }
                        (Some(at), Some(turn.to_string()))
                    }
                    _ => unreachable!(),
                };
                validate(
                    self,
                    &Command::ForkThread {
                        id: session_id,
                        at: at.clone(),
                    },
                )?;
                let fork = match at {
                    Some(at) => self
                        .fork_thread_at(target, &at, cx)
                        .ok_or_else(|| failed("the fork could not be made".into())),
                    None => self
                        .fork_thread(target, cx)
                        .map_err(|refusal| failed(refusal.into())),
                };
                new_thread_id = Some(fork?);
                ("forked", action::FORK, detail)
            }
            RunOp::SteerQueued { id } | RunOp::DropQueued { id } => {
                let drop_msg = matches!(op, RunOp::DropQueued { .. });
                let editable = self
                    .resident(target)
                    .and_then(|session| {
                        session.queue.iter().find(|message| message.id == id)?;
                        Some(Self::queued_message_editable(session, id))
                    })
                    .ok_or_else(|| skipped(format!("no queued message {id}")))?;
                if !editable {
                    return Err(skipped(format!(
                        "queued message {id} is being delivered or is the host's own"
                    )));
                }
                if drop_msg {
                    validate(self, &Command::DropQueued { session_id, id })?;
                    self.drop_queued(target, id, cx);
                    ("dropped", action::DROP_QUEUED, Some(id.to_string()))
                } else {
                    validate(self, &Command::SteerQueued { session_id, id })?;
                    self.steer_queued(target, id, cx);
                    ("steered", action::STEER_QUEUED, Some(id.to_string()))
                }
            }
            RunOp::Cancel => unreachable!("cancel is answered above"),
        };
        self.audit(caller, target, key, detail, cx);
        Ok((done, new_thread_id))
    }

    pub(super) fn op_pull_request(
        &mut self,
        caller: &Caller,
        params: PullRequestParams,
        cx: &mut HostCx,
    ) -> Answer {
        let thread = params.thread_id;
        if let Some(reason) = self.agent_write_refusal(&thread) {
            return action_now(&thread, Outcome::Skipped, reason);
        }
        let Some(meta) = self.find_meta(&thread) else {
            return action_now(&thread, Outcome::Skipped, "unknown thread");
        };
        let name = params.reference.or(params.key);
        if let PullRequestOp::Link = params.op {
            let Some(reference) = name else {
                return Answer::Now(Err(
                    "link needs reference: a pull request URL or owner/repo#number".into(),
                ));
            };
            let command = Command::LinkPullRequest {
                session_id: thread.clone(),
                reference: reference.clone(),
            };
            if let Err(error) = self.validate_command_target(&command) {
                return action_now(&thread, Outcome::Skipped, error.message);
            }
            self.audit(
                caller,
                &thread,
                action::PR_LINK,
                Some(reference.clone()),
                cx,
            );
            let linking = self.link_pull_request(&thread, reference, PullRequestSource::Agent, cx);
            return action_later(
                thread,
                Box::pin(async move {
                    let response = linking.await.map_err(|error| error.message)?;
                    Ok(Some(to_json(&response)?))
                }),
                cx,
            );
        }
        let Some(key) = (name.as_deref())
            .and_then(|name| observe::find_pull_request(&meta, name))
            .map(|link| link.key.clone())
        else {
            return Answer::Now(Err(format!(
                "no pull request linked to thread {thread} matches {}; pass its URL or \
                 owner/repo#number",
                name.as_deref().unwrap_or("nothing")
            )));
        };
        let label = Some(format!("{}#{}", key.repository, key.number));
        let audit_key = match &params.op {
            PullRequestOp::Link => action::PR_LINK,
            PullRequestOp::Unlink => action::PR_UNLINK,
            PullRequestOp::Watch => action::PR_WATCH,
            PullRequestOp::Unwatch => action::PR_UNWATCH,
            PullRequestOp::Refresh => action::PR_REFRESH,
            PullRequestOp::Comment { .. } => action::PR_COMMENT,
            PullRequestOp::Reply { .. } => action::PR_REPLY,
            PullRequestOp::Resolve { .. } => action::PR_RESOLVE,
        };
        let action = match params.op {
            PullRequestOp::Link => unreachable!("linking is answered above"),
            op @ (PullRequestOp::Unlink | PullRequestOp::Watch | PullRequestOp::Unwatch) => {
                let command = match op {
                    PullRequestOp::Unlink => Command::UnlinkPullRequest {
                        session_id: thread.clone(),
                        key: key.clone(),
                    },
                    _ => Command::WatchPullRequest {
                        session_id: thread.clone(),
                        key: key.clone(),
                        watching: op == PullRequestOp::Watch,
                    },
                };
                if let Err(error) = self.validate_command_target(&command) {
                    return action_now(&thread, Outcome::Skipped, error.message);
                }
                let result = match command {
                    Command::WatchPullRequest { watching, .. } => self
                        .watch_pull_request(&thread, &key, watching, cx)
                        .map(|_| ()),
                    _ => {
                        self.unlink_pull_request(&thread, &key, cx);
                        Ok(())
                    }
                };
                return match result {
                    Ok(()) => {
                        self.audit(caller, &thread, audit_key, label, cx);
                        Answer::Now(to_json(&ActionResponse {
                            thread_id: thread,
                            outcome: Outcome::Applied,
                            reason: None,
                            output: None,
                        }))
                    }
                    Err(error) => action_now(&thread, Outcome::Failed, error.message),
                };
            }
            PullRequestOp::Refresh => {
                let command = Command::RefreshPullRequest {
                    session_id: thread.clone(),
                    key: key.clone(),
                };
                if let Err(error) = self.validate_command_target(&command) {
                    return action_now(&thread, Outcome::Skipped, error.message);
                }
                return match self.refresh_pull_request(&thread, key, cx) {
                    Ok(()) => action_now(&thread, Outcome::Applied, "refresh requested"),
                    Err(error) => action_now(&thread, Outcome::Failed, error.message),
                };
            }
            PullRequestOp::Comment { body } => PullRequestAction::Comment { body },
            PullRequestOp::Reply {
                review_thread_id,
                body,
            } => PullRequestAction::ReplyToThread {
                thread_id: review_thread_id,
                body,
            },
            PullRequestOp::Resolve { review_thread_id } => PullRequestAction::ResolveThread {
                thread_id: review_thread_id,
                resolved: true,
            },
        };
        let command = Command::RunPullRequestAction {
            session_id: thread.clone(),
            key: key.clone(),
            action: action.clone(),
        };
        if let Err(error) = self.validate_command_target(&command) {
            return action_now(&thread, Outcome::Skipped, error.message);
        }
        self.audit(caller, &thread, audit_key, label, cx);
        let writing = self.run_pull_request_action(&thread, key, action, cx);
        action_later(
            thread,
            Box::pin(async move {
                let response = writing.await.map_err(|error| error.message)?;
                if let CommandResponse::PullRequestAction(PullRequestActionResult::Rejected(
                    rejection,
                )) = &response
                {
                    return Err(format!("rejected: {}", to_json(rejection)?));
                }
                Ok(Some(to_json(&response)?))
            }),
            cx,
        )
    }

    fn release_target(
        &self,
        caller: &Caller,
        id: &str,
    ) -> Result<(&SessionMeta, &PathBuf, &WorktreeInfo), String> {
        let meta = self.current_meta(id).ok_or("unknown thread")?;
        if !self.own_subagent(caller, meta) || !self.open_to(caller, meta) {
            return Err("only the lead can release its own subagent's worktree".into());
        }
        if let Some(reason) = self.agent_write_refusal(id) {
            return Err(reason);
        }
        let (path, info) = match &meta.worktree {
            Some(info) => (&meta.cwd, info),
            None => {
                let mut pending = meta.other_worktrees.iter().filter(|owned| {
                    owned.path.ends_with(id) && owned.info.root_project_path == meta.cwd
                });
                let owned = pending.next().ok_or("no dedicated worktree")?;
                if pending.next().is_some() {
                    return Err("cannot identify a unique dedicated worktree".into());
                }
                (&owned.path, &owned.info)
            }
        };
        if self.thread_moving(id) || self.settle_thread_busy(id) || self.git_busy.contains(id) {
            return Err("the subagent is busy".into());
        }
        if !meta.is_settled() {
            return Err("settle the subagent before releasing its worktree".into());
        }
        if self
            .worktree_sharing()
            .is_used_elsewhere(meta, path, &info.branch)
        {
            return Err("another thread uses this worktree".into());
        }
        if self.pending_terminal_spawns.contains_key(id)
            || self.terminals_of(id).is_some_and(|w| {
                w.terminals
                    .iter()
                    .any(|entry| entry.terminal.exit().is_none())
            })
        {
            return Err("a terminal may still be using this worktree".into());
        }
        Ok((meta, path, info))
    }

    fn checkout_users(&self, checkout: &ChildWorktree) -> HashSet<PathBuf> {
        let mut paths = HashSet::new();
        for meta in self
            .sessions
            .iter()
            .chain(self.residents.values().map(|session| &session.meta))
        {
            if meta.id != checkout.id || meta.worktree.is_none() || meta.cwd != checkout.path {
                paths.insert(meta.cwd.clone());
            }
            if let Some(info) = &meta.worktree {
                paths.insert(info.root_project_path.clone());
            }
            for other in &meta.other_worktrees {
                if meta.id != checkout.id
                    || other.path != checkout.path
                    || other.info != checkout.info
                {
                    paths.insert(other.path.clone());
                }
                paths.insert(other.info.root_project_path.clone());
            }
        }
        paths.extend(self.projects.iter().map(|project| project.root.clone()));
        for workspace in self
            .residents
            .values()
            .map(|s| &s.terminal_workspace)
            .chain(self.terminal_workspaces.values())
        {
            for entry in &workspace.terminals {
                if entry.terminal.exit().is_none() {
                    paths.insert(entry.terminal.working_directory());
                }
            }
        }
        paths
    }

    fn release_worktree(&mut self, caller: &Caller, id: String, cx: &mut HostCx) -> Answer {
        let (meta, path, info) = match self.release_target(caller, &id) {
            Ok(target) => target,
            Err(reason) => return action_now(&id, Outcome::Skipped, reason),
        };
        let checkout = ChildWorktree {
            id: id.clone(),
            path: path.clone(),
            info: info.clone(),
            data_dir: self.store.root().clone(),
        };
        let users = meta
            .worktree
            .as_ref()
            .map(|_| self.checkout_users(&checkout));
        let caller = caller.clone();
        let host = cx.clone();
        action_later(
            id,
            Box::pin(async move {
                let moving = users.is_some();
                let checkout = if let Some(users) = users {
                    host.unblock(move || checkout.check(&users).map(|()| checkout))
                        .await
                        .map_err(|err| err.to_string())?
                } else {
                    checkout
                };
                let (barrier, checkout, caller) = host
                    .enqueue_and_wait(move |state, cx| {
                        let (meta, path, current) = state.release_target(&caller, &checkout.id)?;
                        if meta.worktree.is_some() != moving
                            || path != &checkout.path
                            || current != &checkout.info
                        {
                            return Err("the subagent's worktree changed".to_owned());
                        }
                        let mut meta = meta.clone();
                        state.audit(
                            &caller,
                            &meta.id,
                            action::GIT_RELEASE_WORKTREE,
                            Some(checkout.info.branch.clone()),
                            cx,
                        );
                        if let Some(info) = meta.worktree.take() {
                            meta.other_worktrees.push(OwnedWorktree {
                                path: meta.cwd.clone(),
                                info,
                            });
                            state.apply_session_move(
                                meta,
                                checkout.info.root_project_path.clone(),
                                false,
                                cx,
                            );
                        } else {
                            state.persist_meta(&meta, cx);
                        }
                        Ok((state.store_write_barrier(cx), checkout, caller))
                    })
                    .await
                    .map_err(|()| "the host stopped before release")??;
                barrier
                    .recv()
                    .await
                    .map_err(|_| "the host stopped before saving the new working directory")??;

                let (users, checkout) = host
                    .enqueue_and_wait(move |state, _| {
                        let (meta, path, info) = state.release_target(&caller, &checkout.id)?;
                        if meta.worktree.is_some()
                            || path != &checkout.path
                            || info != &checkout.info
                        {
                            return Err("the subagent's worktree changed".to_owned());
                        }
                        Ok((state.checkout_users(&checkout), checkout))
                    })
                    .await
                    .map_err(|()| "the host stopped before release")??;
                let checkout = host
                    .unblock(move || {
                        checkout.release(&users).map_err(|err| {
                            let path = checkout.path.display();
                            format!("worktree retained at {path}: {err}. Retry release_worktree once resolved.")
                        })?;
                        Ok::<_, String>(checkout)
                    })
                    .await?;
                let (barrier, cwd) = host
                    .enqueue_and_wait(move |state, cx| {
                        state.mutate_meta(&checkout.id, false, false, cx, |meta| {
                            let before = meta.other_worktrees.len();
                            meta.other_worktrees.retain(|owned| {
                                owned.path != checkout.path || owned.info != checkout.info
                            });
                            meta.other_worktrees.len() != before
                        });
                        (
                            state.store_write_barrier(cx),
                            checkout.info.root_project_path,
                        )
                    })
                    .await
                    .map_err(|()| "the host stopped after release")?;
                barrier
                    .recv()
                    .await
                    .map_err(|_| "the host stopped before saving the release")??;
                to_json(&cwd).map(Some)
            }),
            cx,
        )
    }

    pub(super) fn op_git(&mut self, caller: &Caller, params: GitParams, cx: &mut HostCx) -> Answer {
        let thread = params.thread_id;
        if let Some(reason) = self.agent_write_refusal(&thread) {
            return action_now(&thread, Outcome::Skipped, reason);
        }
        self.ensure_resident(&thread, cx);
        let (action, message, included) = match params.op {
            GitOp::CheckoutBranch { branch } => {
                let command = Command::CheckoutBranch {
                    session_id: thread.clone(),
                    branch: branch.clone(),
                };
                if let Err(error) = self.validate_command_target(&command) {
                    return action_now(&thread, Outcome::Skipped, error.message);
                }
                self.audit(
                    caller,
                    &thread,
                    action::GIT_CHECKOUT,
                    Some(branch.clone()),
                    cx,
                );
                let checkout = self.checkout_branch(&thread, branch, cx);
                return action_later(
                    thread,
                    Box::pin(async move {
                        checkout
                            .recv()
                            .await
                            .map_err(|_| "the checkout was dropped".to_owned())?
                            .map(|()| None)
                    }),
                    cx,
                );
            }
            GitOp::ReleaseWorktree => return self.release_worktree(caller, thread, cx),
            GitOp::MergeWorktree => {
                let command = Command::MergeWorktree {
                    session_id: thread.clone(),
                };
                if let Err(error) = self.validate_command_target(&command) {
                    return action_now(&thread, Outcome::Skipped, error.message);
                }
                self.audit(caller, &thread, action::GIT_MERGE_WORKTREE, None, cx);
                let merge = self.merge_worktree(&thread, cx);
                return action_later(
                    thread,
                    Box::pin(async move {
                        let notice = merge
                            .recv()
                            .await
                            .map_err(|_| "the merge was dropped".to_owned())?;
                        match notice {
                            RuntimeNotice::WorktreeMergeFailed { .. } => {
                                Err(to_json(&notice)?.to_string())
                            }
                            notice => Ok(Some(to_json(&notice)?)),
                        }
                    }),
                    cx,
                );
            }
            GitOp::Commit { message, included } => (GitAction::Commit, Some(message), included),
            GitOp::CommitPush { message, included } => {
                (GitAction::CommitPush, Some(message), included)
            }
            GitOp::Push => (GitAction::Push, None, None),
            GitOp::Pull => (GitAction::Pull, None, None),
            GitOp::PublishBranch => (GitAction::PublishBranch, None, None),
        };
        let command = Command::RunGitAction {
            session_id: thread.clone(),
            action,
            message: message.clone(),
            included: included.clone(),
            feature_branch: None,
        };
        if let Err(error) = self.validate_command_target(&command) {
            return action_now(&thread, Outcome::Skipped, error.message);
        }
        let key = match action {
            GitAction::Commit => action::GIT_COMMIT,
            GitAction::CommitPush => action::GIT_COMMIT_PUSH,
            GitAction::Push => action::GIT_PUSH,
            GitAction::Pull => action::GIT_PULL,
            GitAction::PublishBranch => action::GIT_PUBLISH_BRANCH,
            GitAction::InitializeGit => action::GIT_INITIALIZE,
        };
        self.audit(caller, &thread, key, None, cx);
        let running = self.run_git_action(&thread, action, message, included, None, cx);
        action_later(
            thread,
            Box::pin(async move {
                let output = running
                    .recv()
                    .await
                    .map_err(|_| "the git action was dropped".to_owned())??;
                Ok(Some(serde_json::Value::String(output)))
            }),
            cx,
        )
    }

    pub(super) fn op_create_project(
        &mut self,
        caller: &Caller,
        params: CreateProjectParams,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        let root = PathBuf::from(params.root);
        let command = Command::CreateProject { root: root.clone() };
        self.validate_command_target(&command)
            .map_err(|error| error.message)?;
        let known = self.projects.len();
        let id = self
            .create_project(root, cx)
            .map_err(|error| error.message)?;
        let existed = self.projects.len() == known;
        let project = self
            .projects
            .iter()
            .find(|project| project.id == id)
            .cloned()
            .ok_or("the project disappeared")?;
        if !existed {
            self.audit(
                caller,
                &caller.thread_id,
                action::CREATE_PROJECT,
                Some(project.root.display().to_string()),
                cx,
            );
        }
        to_json(&CreateProjectResponse {
            project_id: project.id,
            name: project.name,
            root: project.root.display().to_string(),
            created: !existed,
        })
    }

    pub(super) fn op_move_thread(
        &mut self,
        caller: &Caller,
        params: MoveThreadParams,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        self.idempotent(
            caller,
            "move_thread",
            params.request_id.as_deref(),
            |this| {
                let project = this
                    .projects
                    .iter()
                    .find(|project| project.id == params.project_id)
                    .cloned()
                    .ok_or_else(|| format!("unknown project: {}", params.project_id))?;
                let cwd = cwd_inside(&project.root, params.cwd.as_deref().unwrap_or("."))?;
                let before = this
                    .find_meta(&params.thread_id)
                    .map(|meta| (meta.project_id, meta.cwd));
                let by_own_turn = params.thread_id == caller.thread_id;
                this.move_session_by(&params.thread_id, &project.id, cwd, by_own_turn, cx)
                    .map_err(refusal)?;
                let meta = this
                    .find_meta(&params.thread_id)
                    .ok_or("the thread disappeared")?;
                if before != Some((meta.project_id.clone(), meta.cwd.clone())) {
                    this.audit(
                        caller,
                        &params.thread_id,
                        action::MOVE,
                        Some(format!("{} ({})", project.name, project.root.display())),
                        cx,
                    );
                }
                to_json(&MoveThreadResponse {
                    thread_id: meta.id,
                    project_id: project.id,
                    project_name: project.name,
                    cwd: meta.cwd.display().to_string(),
                })
            },
        )
    }

    pub(super) fn op_rewind(
        &mut self,
        caller: &Caller,
        params: RewindParams,
        cx: &mut HostCx,
    ) -> Answer {
        let target = params.thread_id;
        if self
            .find_meta(&target)
            .is_some_and(|meta| meta.provider.caps().rewind.is_none() && meta.dual.is_none())
            && !self
                .resident(&target)
                .is_some_and(|active| active.timeline.has_relays())
        {
            return Answer::Now(Err(format!(
                "refused: thread {target}'s provider has no native rewind"
            )));
        }
        let Some(active) = self.resident(&target) else {
            return Answer::Now(Err(format!(
                "refused: thread {target}'s history is not loaded on the host; send it a message or open it first"
            )));
        };
        let mode = match params.mode {
            RewindScope::Files => RewindMode::Files,
            RewindScope::Conversation => RewindMode::Conversation,
            RewindScope::FilesAndConversation => RewindMode::FilesAndConversation,
        };
        let Some(status) = self.rewind_status(active) else {
            return Answer::Now(Err(format!(
                "refused: thread {target}'s session cannot be rewound"
            )));
        };
        if let Some(blocked) = status.blocked {
            return Answer::Now(Err(format!("refused: {blocked:?}")));
        }
        let at = super::super::rewind::RewindAt {
            turn: params.turn,
            steer: None,
            checkpoint: None,
        };
        let Some(answer) = self.rewind_turn(&target, at, mode, None, cx) else {
            return Answer::Now(Err(format!(
                "refused: turn {} of thread {target} cannot be restored as {:?}",
                params.turn, params.mode
            )));
        };
        self.audit(
            caller,
            &target,
            action::REWIND,
            Some(params.turn.to_string()),
            cx,
        );
        let turn = params.turn;
        Answer::Later(cx.spawn_background(async move {
            let outcome = answer
                .recv()
                .await
                .map_err(|_| "the rewind was abandoned before the harness answered".to_owned())?;
            Ok(match outcome {
                AgentEvent::RewindCompleted {
                    mode,
                    prefill,
                    later_history,
                    files,
                    incomplete,
                    undo_token,
                    ..
                } => serde_json::json!({
                    "thread_id": target,
                    "turn": turn,
                    "status": if incomplete.is_some() { "partial" } else { "completed" },
                    "restored": mode,
                    "later_history": later_history,
                    "files": files,
                    "incomplete": incomplete,
                    "undoable": undo_token.is_some(),
                    "restored_prompt": prefill,
                }),
                AgentEvent::RewindFailed { failure, .. } => serde_json::json!({
                    "thread_id": target,
                    "turn": turn,
                    "status": "failed",
                    "reason": failure.reason,
                    "detail": failure.detail,
                }),
                AgentEvent::RelayUndone { .. } => serde_json::json!({
                    "thread_id": target,
                    "turn": turn,
                    "status": "completed",
                    "restored": tcode_core::session::RewindReturn::MODE,
                    "later_history": agent::LaterHistory::Truncated,
                    "undoable": false,
                }),
                other => serde_json::json!({
                    "thread_id": target,
                    "turn": turn,
                    "status": "unexpected",
                    "event": other,
                }),
            })
        }))
    }

    pub(super) fn op_patch_settings(
        &mut self,
        caller: &Caller,
        params: PatchSettingsParams,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        let name = params
            .patch
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let patch: SettingsPatch = serde_json::from_value(params.patch)
            .map_err(|error| format!("invalid settings patch: {error}"))?;
        self.validate_command_target(&Command::PatchSettings {
            patch: patch.clone(),
        })
        .map_err(refusal)?;
        self.patch_settings(patch, cx);
        self.audit(
            caller,
            &caller.thread_id,
            action::PATCH_SETTINGS,
            Some(name.clone()),
            cx,
        );
        Ok(serde_json::json!({ "applied": name }))
    }

    pub(super) fn op_set_model_guide(
        &mut self,
        caller: &Caller,
        params: SetModelGuideParams,
        cx: &mut HostCx,
    ) -> Result<serde_json::Value, String> {
        let model = self
            .current_meta(&caller.thread_id)
            .and_then(|meta| meta.guide_for.clone())
            .ok_or("refused: this thread was not opened to research a model's guide")?;
        let guide = params.guide.trim().to_owned();
        if guide.is_empty() {
            return Err("guide must not be empty".into());
        }
        let stored = model.model.clone();
        self.patch_settings(
            SettingsPatch::ModelGuide(tcode_core::collaboration::ModelGuide {
                model,
                text: guide,
                thread_id: Some(caller.thread_id.clone()),
                researched_at: Some(cx.clock().unix_secs()),
            }),
            cx,
        );
        self.audit(
            caller,
            &caller.thread_id,
            action::SET_MODEL_GUIDE,
            Some(stored.clone()),
            cx,
        );
        Ok(serde_json::json!({ "stored": stored }))
    }
}

control_dtos! {
    struct StartAnswer {
        thread_id: String, ?created: bool, ?title: String, cwd: String,
        ?worktree_branch: String, ?watch: String,
    }
}

pub(in crate::app) fn lean_start(
    started: StartThreadResponse,
    title_given: bool,
) -> Result<serde_json::Value, String> {
    to_json(&StartAnswer {
        thread_id: started.thread_id,
        created: (!started.created).then_some(false),
        title: (!title_given).then_some(started.title),
        cwd: started.cwd,
        worktree_branch: started.worktree_branch,
        watch: started.watch,
    })
}

fn start_answer(
    caller: &Caller,
    meta: &SessionMeta,
    created: bool,
    watch: Option<String>,
) -> Result<serde_json::Value, String> {
    let started = StartThreadResponse {
        thread_id: meta.id.clone(),
        created,
        title: meta.title.clone(),
        cwd: meta.cwd.display().to_string(),
        subagent: meta.has_lead(),
        worktree_branch: meta
            .worktree
            .as_ref()
            .map(|worktree| worktree.branch.clone()),
        watch,
    };
    if caller.machine.is_some() {
        return to_json(&started);
    }
    lean_start(started, meta.title_origin == Some(TitleOrigin::Given))
}

#[cfg(test)]
#[path = "operate_tests.rs"]
mod tests;

fn mentioned_agent(field: &str) -> Option<AgentTarget> {
    match MentionRef::parse(field.trim())? {
        MentionRef::Agent { target, .. } => Some(target),
        _ => None,
    }
}

fn start_thread_hint(target: &AgentTarget) -> String {
    if let AgentTarget::Collaboration(id) = target {
        return format!("collaboration: \"{id}\"");
    }
    let mut parts = vec![format!("provider: \"{}\"", provider_key(target.provider()))];
    match target {
        AgentTarget::Acp { agent_id, model } => {
            parts.push(format!("acp_agent: \"{agent_id}\""));
            if let Some(model) = model {
                parts.push(format!("options: {{\"acp:model\": \"{model}\"}}"));
            }
        }
        _ => {
            if let Some(profile) = target.profile_id() {
                parts.push(format!("profile: \"{profile}\""));
            }
            if let Some(model) = target.model() {
                parts.push(format!("model: \"{model}\""));
            }
        }
    }
    parts.join(", ")
}
