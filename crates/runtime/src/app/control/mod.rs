use super::*;
use control_mcp::{ControlOp, ThreadAccess};
use tcode_core::control::{ControlAction, ControlScope, SettlementAutomation};
use tcode_core::settings::SettingsPatch;
use tcode_protocol::{
    ControlActivityEntry, ControlActivityFilter, ControlActivityPage, ControlActivityThread,
    ControlStatus,
};

mod content;
mod inbound;
pub(super) use inbound::update_refusal;
mod observe;
mod operate;
mod organize;
mod respond;
mod start_options;
#[cfg(test)]
mod tests;
mod watches;

pub(in crate::app) use observe::tail;
pub(in crate::app) use operate::lean_start;
pub(in crate::app) use organize::update_answer;

const CONTROL_ACTIVITY_LIMIT: usize = 200;
pub(in crate::app) const RESPONSE_CAP: usize = 32 * 1024;

fn json_len<T: serde::Serialize>(value: &T) -> usize {
    serde_json::to_vec(value).map_or(0, |json| json.len())
}

pub(in crate::app) fn is_zero<T: Default + PartialEq>(count: &T) -> bool {
    *count == T::default()
}

fn strip_nulls(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(fields) => {
            fields.retain(|_, field| !field.is_null());
            fields.values_mut().for_each(strip_nulls);
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(strip_nulls),
        _ => {}
    }
}

pub(super) fn to_json<T: serde::Serialize>(value: &T) -> Result<serde_json::Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

macro_rules! control_dtos {
    () => {};
    ($v:vis struct $n:ident <$lt:lifetime> $(@$f:ident)* { $($b:tt)* } $($r:tt)*) => {
        crate::app::control::control_dtos!(@flags [$lt] $v $n [] ($($f)*) { $($b)* });
        crate::app::control::control_dtos!($($r)*);
    };
    ($v:vis struct $n:ident $(@$f:ident)* { $($b:tt)* } $($r:tt)*) => {
        crate::app::control::control_dtos!(@flags [] $v $n [] ($($f)*) { $($b)* });
        crate::app::control::control_dtos!($($r)*);
    };
    (@flags $lt:tt $v:vis $n:ident [$($d:ident,)*] (debug $($f:ident)*) $b:tt) => {
        crate::app::control::control_dtos!(@flags $lt $v $n [$($d,)* Debug,] ($($f)*) $b);
    };
    (@flags $lt:tt $v:vis $n:ident [$($d:ident,)*] (clone $($f:ident)*) $b:tt) => {
        crate::app::control::control_dtos!(@flags $lt $v $n [$($d,)* Clone,] ($($f)*) $b);
    };
    (@flags $lt:tt $v:vis $n:ident [$($d:ident,)*] (default $($f:ident)*) $b:tt) => {
        crate::app::control::control_dtos!(@flags $lt $v $n [$($d,)* Default,] ($($f)*) $b);
    };
    (@flags [$($lt:lifetime)?] $v:vis $n:ident [$($d:ident,)*] () { $($b:tt)* }) => {
        crate::app::control::control_dtos!(@fields [#[derive($($d,)* ::serde::Serialize)]] [$($lt)?] $v $n [] $($b)*);
    };
    (@fields [$(#[$der:meta])*] [$($lt:lifetime)?] $v:vis $n:ident [$($acc:tt)*]) => {
        $(#[$der])* $v struct $n $(<$lt>)? { $($acc)* }
    };
    (@fields $der:tt $lt:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* ? $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::app::control::control_dtos!(@fields $der $lt $v $n [$($acc)* $(#[$fm])* #[serde(skip_serializing_if = "Option::is_none")] $fn: Option<$ft>,] $($($r)*)?);
    };
    (@fields $der:tt $lt:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* * $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::app::control::control_dtos!(@fields $der $lt $v $n [$($acc)* $(#[$fm])* #[serde(skip_serializing_if = "Vec::is_empty")] $fn: Vec<$ft>,] $($($r)*)?);
    };
    (@fields $der:tt $lt:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* ~ $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::app::control::control_dtos!(@fields $der $lt $v $n [$($acc)* $(#[$fm])* #[serde(skip_serializing_if = "<[_]>::is_empty")] $fn: $ft,] $($($r)*)?);
    };
    (@fields $der:tt $lt:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* % $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::app::control::control_dtos!(@fields $der $lt $v $n [$($acc)* $(#[$fm])* #[serde(skip_serializing_if = "crate::app::control::is_zero")] $fn: $ft,] $($($r)*)?);
    };
    (@fields $der:tt $lt:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* ! $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::app::control::control_dtos!(@fields $der $lt $v $n [$($acc)* $(#[$fm])* #[serde(skip_serializing_if = "std::ops::Not::not")] $fn: $ft,] $($($r)*)?);
    };
    (@fields $der:tt $lt:tt $v:vis $n:ident [$($acc:tt)*] $(#[$fm:meta])* $fn:ident : $ft:ty $(, $($r:tt)*)?) => {
        crate::app::control::control_dtos!(@fields $der $lt $v $n [$($acc)* $(#[$fm])* $fn: $ft,] $($($r)*)?);
    };
}
pub(super) use control_dtos;

pub(super) struct ControlState {
    activity: VecDeque<ControlActivityEntry>,
    activity_unreadable: Option<UnreadableFile>,
    answered: VecDeque<(String, serde_json::Value)>,
}

impl ControlState {
    pub(super) fn new(
        mut activity: Vec<ControlActivityEntry>,
        activity_unreadable: Option<UnreadableFile>,
    ) -> Self {
        activity.truncate(CONTROL_ACTIVITY_LIMIT);
        Self {
            activity: activity.into(),
            activity_unreadable,
            answered: VecDeque::new(),
        }
    }
}

pub(in crate::app) enum Answer {
    Now(Result<serde_json::Value, String>),
    Later(HostTask<Result<serde_json::Value, String>>),
}

pub(in crate::app) async fn finish_on_host(
    call_cx: HostCx,
    finish: impl FnOnce(&mut AppState, &mut HostCx) -> Result<serde_json::Value, String>
    + Send
    + 'static,
) -> Result<serde_json::Value, String> {
    let (answered, answer) = smol::channel::bounded(1);
    let mut cx = call_cx.clone();
    call_cx.enqueue(move |state, _| {
        let _ = answered.try_send(finish(state, &mut cx));
    });
    answer
        .recv()
        .await
        .unwrap_or_else(|_| Err("the host stopped before the call finished".into()))
}

fn refusal(error: tcode_protocol::ProtocolError) -> String {
    format!("refused: {}", error.message)
}

#[derive(Clone)]
pub(in crate::app) struct Caller {
    pub(in crate::app) thread_id: String,
    pub(in crate::app) project_id: Option<String>,
    pub(in crate::app) space: Option<CallerSpace>,
    pub(in crate::app) reach: Reach,
    pub(in crate::app) machine: Option<RemoteCaller>,
}

#[derive(Clone)]
pub(in crate::app) struct RemoteCaller {
    pub(in crate::app) peer: super::machines::MachinePeer,
    pub(in crate::app) title: String,
    pub(in crate::app) attachments: Vec<Attachment>,
}

#[derive(Clone)]
pub(in crate::app) struct CallerSpace {
    pub(super) projects: BTreeSet<String>,
    pub(super) policy: tcode_protocol::SpacePolicy,
}

impl CallerSpace {
    pub(super) fn holds(&self, project_id: Option<&str>) -> bool {
        project_id.is_some_and(|id| self.projects.contains(id))
    }
}

impl Caller {
    pub(super) fn holds_project(&self, project_id: &str) -> bool {
        self.space
            .as_ref()
            .is_none_or(|space| space.holds(Some(project_id)))
    }

    pub(super) fn scope(&self, asked: Option<ControlScope>) -> Result<ControlScope, String> {
        match (asked, &self.machine) {
            (Some(ControlScope::Project), Some(_)) => Err(
                "refused: scope project is your thread's project, which is on your machine; \
                 pass \"host\" or {\"projects\": [ids]}"
                    .into(),
            ),
            (Some(scope), _) => Ok(scope),
            (None, Some(_)) => Ok(ControlScope::Host),
            (None, None) => Ok(ControlScope::Project),
        }
    }

    pub(super) fn covers_project(&self, scope: &ControlScope, project_id: &str) -> bool {
        scope.reaches(self.project_id.as_deref(), Some(project_id))
            && self.holds_project(project_id)
    }
}

impl AppState {
    pub fn attach_control_mcp(&mut self, server: control_mcp::ControlMcpServer) {
        self.mcp.control.attach(server.url, server.tokens);
        self.mcp.control_requests = Some(server.requests);
        let access = self.mcp.control_thread_access.clone();
        self.mcp.control_source = Some(server.access.clone());
        server.access.set(Arc::new(move |thread_id| {
            access.lock().unwrap().get(thread_id).copied()
        }));
    }

    pub fn pump_control_requests(&mut self, cx: &mut HostCx) {
        crate::app::orchestrate::pump_channel(
            self.mcp.control_requests.take(),
            cx,
            |state, request, cx| {
                state.handle_control_call(
                    request.thread_id,
                    request.op,
                    request.machine,
                    request.reply,
                    cx,
                );
            },
        );
    }

    pub(super) fn control_access(&self, meta: &SessionMeta) -> ThreadAccess {
        ThreadAccess {
            enabled: self.settings.control.enabled,
            subagent: meta.has_lead(),
            model_guide: meta.guide_for.is_some(),
            machines: self.settings.control.machines
                && (self.machine_link()).is_ok_and(|link| link.standing().grouped()),
            title: self.settings.agent_titles && !meta.has_lead(),
            hand_over: meta.dual.is_some(),
            settles_finished: self.settings.settlement_automation != SettlementAutomation::Off,
        }
    }

    pub(in crate::app) fn own_subagent(&self, caller: &Caller, target: &SessionMeta) -> bool {
        match &caller.machine {
            None => {
                target.is_dispatched()
                    && target.parent_session_id.as_deref() == Some(&caller.thread_id)
            }
            Some(remote) => target.remote_parent.as_ref().is_some_and(|parent| {
                parent.machine == remote.peer.id && parent.thread_id == caller.thread_id
            }),
        }
    }

    pub(super) fn control_offered(&self, meta: &SessionMeta) -> bool {
        self.settings.control.enabled && self.control_reachable(meta)
    }

    pub(super) fn control_server_offered(&self, meta: &SessionMeta) -> bool {
        let access = self.control_access(meta);
        (access.enabled || access.title || access.hand_over) && self.control_reachable(meta)
    }

    fn control_reachable(&self, meta: &SessionMeta) -> bool {
        self.mcp.control.url.is_some() && meta.provider.caps().mcp_servers
    }

    pub(in crate::app) fn control_offering(&self, meta: &SessionMeta) -> control_mcp::Offered {
        self.mcp
            .control_source
            .as_ref()
            .and_then(|source| source.offered(&meta.id))
            .unwrap_or_else(|| {
                let access = self.control_access(meta);
                control_mcp::Offered {
                    tools: control_mcp::tool_descriptions(&access),
                    instructions: control_mcp::instructions(&access),
                }
            })
    }

    pub(in crate::app) fn names_itself(&self, meta: &SessionMeta) -> bool {
        self.control_access(meta).title
            && self.mcp.control.registrations.contains_key(&meta.id)
            && self
                .resident(&meta.id)
                .is_some_and(|session| session.mcp_servers_attached)
            && self
                .control_offering(meta)
                .tools
                .iter()
                .any(|(name, _)| name == control_mcp::SET_TITLE)
    }

    pub(super) fn control_registration_for(
        &mut self,
        meta: &SessionMeta,
    ) -> Option<agent::McpRegistration> {
        if !self.control_server_offered(meta) {
            return None;
        }
        if let Some(source) = &self.mcp.control_source {
            source.forget(&meta.id);
        }
        let registration = self
            .mcp
            .control
            .register(agent::McpRegistration::SERVER_NAME_CONTROL, &meta.id)?;
        let mut table = self.mcp.control_thread_access.lock().unwrap();
        table
            .entry(meta.id.clone())
            .or_insert_with(|| self.control_access(meta));
        Some(registration)
    }

    pub(in crate::app) fn refresh_control_access(&mut self) {
        let registered: Vec<String> = self.mcp.control.registrations.keys().cloned().collect();
        let access: Vec<(String, ThreadAccess)> = registered
            .into_iter()
            .filter_map(|id| {
                let meta = self.find_meta(&id)?;
                Some((id, self.control_access(&meta)))
            })
            .collect();
        let mut table = self.mcp.control_thread_access.lock().unwrap();
        for (id, access) in access {
            table.insert(id, access);
        }
    }

    pub(super) fn control_status(&self, meta: &SessionMeta) -> Option<ControlStatus> {
        if !meta.provider.caps().mcp_servers {
            return None;
        }
        Some(ControlStatus {
            self_settle: meta.self_settle.clone(),
            tools_offered: self.control_offered(meta),
        })
    }

    pub(super) fn caller_of(&self, meta: &SessionMeta) -> Caller {
        let space = self.turn_space_of(&meta.id).map(|id| CallerSpace {
            projects: self.space_scopes.get(&id).cloned().unwrap_or_default(),
            policy: self
                .turn_policy(&meta.id)
                .cloned()
                .unwrap_or_else(tcode_protocol::SpacePolicy::new_space),
        });
        Caller {
            thread_id: meta.id.clone(),
            project_id: meta.project_id.clone(),
            space,
            reach: self.turn_reach_of(&meta.id),
            machine: None,
        }
    }

    pub(super) fn open_to(&self, caller: &Caller, target: &SessionMeta) -> bool {
        caller
            .space
            .as_ref()
            .is_none_or(|space| space.holds(target.project_id.as_deref()))
            && caller
                .machine
                .as_ref()
                .is_none_or(|remote| self.inbound_reaches(&remote.peer, target))
    }

    pub(super) fn covered(
        &self,
        caller: &Caller,
        scope: &ControlScope,
        target: &SessionMeta,
    ) -> bool {
        scope.reaches(caller.project_id.as_deref(), target.project_id.as_deref())
            && self.open_to(caller, target)
    }

    pub(crate) fn handle_control_call(
        &mut self,
        thread_id: String,
        mut op: ControlOp,
        machine: Option<String>,
        reply: smol::channel::Sender<Result<serde_json::Value, String>>,
        cx: &mut HostCx,
    ) {
        let mut authored_cx = cx.clone();
        authored_cx.origin = Some(MessageOrigin::Agent);
        authored_cx.author = None;
        authored_cx.space = self.turn_space_of(&thread_id);
        authored_cx.reach = Some(self.turn_reach_of(&thread_id));
        let cx = &mut authored_cx;
        let turned_off = match &op {
            ControlOp::SetTitle(_) => (!self.settings.agent_titles)
                .then_some("set_title is turned off in Settings → Threads"),
            ControlOp::HandOver(_) => None,
            _ => (!self.settings.control.enabled)
                .then_some("tcode_control is turned off in Settings → Control"),
        };
        let settings_asked = matches!(op, ControlOp::GetSettings(_));
        let answer = match (turned_off, self.find_meta(&thread_id)) {
            (Some(refusal), _) => Answer::Now(Err(refusal.into())),
            (None, Some(meta)) if meta.archived_at.is_some() => {
                Answer::Now(Err("this thread is archived".into()))
            }
            (None, Some(meta)) => {
                let caller = self.caller_of(&meta);
                match machine {
                    Some(machine) => self.forward_control_op(&caller, machine, op, cx),
                    None => {
                        self.name_moved_projects(&mut op);
                        op.name_in_full(|id| self.id_in_full(&caller, id));
                        match self.authorize_control(&caller, &op) {
                            Ok(()) => self.dispatch_control_op(&caller, op, cx),
                            Err(refusal) => Answer::Now(Err(refusal)),
                        }
                    }
                }
            }
            (None, None) => Answer::Now(Err("unknown thread".into())),
        };
        self.answer_control_call(answer, !settings_asked, reply, cx);
    }

    fn answer_control_call(
        &mut self,
        answer: Answer,
        lean: bool,
        reply: smol::channel::Sender<Result<serde_json::Value, String>>,
        cx: &mut HostCx,
    ) {
        let lean = move |mut result: Result<serde_json::Value, String>| {
            if let (true, Ok(value)) = (lean, &mut result) {
                strip_nulls(value);
            }
            result
        };
        match answer {
            Answer::Now(result) => {
                let _ = reply.try_send(lean(result));
            }
            Answer::Later(task) => HostCx::spawn_detached(cx, async move {
                let answered = smol::future::or(async { Some(task.await) }, async {
                    reply.closed().await;
                    None
                })
                .await;
                if let Some(answer) = answered {
                    let _ = reply.send(lean(answer)).await;
                }
            }),
        }
    }

    pub(in crate::app) fn answered(&self, key: &str) -> Option<serde_json::Value> {
        self.control
            .answered
            .iter()
            .find(|(answered, _)| answered == key)
            .map(|(_, value)| value.clone())
    }

    pub(in crate::app) fn remember_answer(&mut self, key: String, value: serde_json::Value) {
        self.control.answered.push_front((key, value));
        self.control.answered.truncate(CONTROL_ACTIVITY_LIMIT);
    }

    pub(in crate::app) fn name_moved_projects(&self, op: &mut ControlOp) {
        for id in op.project_ids_mut() {
            if let Some(project) = tcode_core::project::mentioned_project(&self.projects, id) {
                *id = project.id.clone();
            }
        }
    }

    pub(in crate::app) fn authorize_control(
        &self,
        caller: &Caller,
        op: &ControlOp,
    ) -> Result<(), String> {
        if let Some(space) = &caller.space {
            self.authorize_space_control(space, op)?;
        }
        if let ControlOp::PatchSettings(params) = op {
            let patch: SettingsPatch = serde_json::from_value(params.patch.clone())
                .map_err(|error| format!("invalid settings patch: {error}"))?;
            if operate::settings_patch_never_exposed(&patch) {
                let key = params
                    .patch
                    .get("type")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                return Err(format!(
                    "refused: `patch_settings` never changes {key}: an agent may change only \
                     display preferences (language, theme, diff word wrap, the live command \
                     panel, frame throttling, scrolling to the latest on send, shortening long \
                     commands)"
                ));
            }
        }
        if op.answers_per_target() {
            return Ok(());
        }
        for target in op.target_thread_ids() {
            self.check_target(caller, target)
                .map_err(|refusal| refusal.whole_call(target))?;
        }
        Ok(())
    }

    fn id_in_full(&self, caller: &Caller, id: &str) -> Option<String> {
        if !cut_id(id) || self.find_meta(id).is_some() {
            return None;
        }
        let mut named = self
            .sessions
            .iter()
            .filter(|meta| meta.id.starts_with(id) && self.open_to(caller, meta));
        let found = named.next()?;
        named.next().is_none().then(|| found.id.clone())
    }

    fn check_target(&self, caller: &Caller, target: &str) -> Result<SessionMeta, TargetRefusal> {
        let Some(meta) = self.find_meta(target) else {
            return Err(match self.moved_thread_machine(target) {
                Some(machine) => TargetRefusal::Moved(machine.to_owned()),
                None => TargetRefusal::Unknown(self.caller_lived_on(caller)),
            });
        };
        if !self.open_to(caller, &meta) {
            return Err(match &caller.machine {
                Some(remote) => {
                    TargetRefusal::NotReached(self.inbound_target_refusal(&remote.peer))
                }
                None => TargetRefusal::OutsideSpace,
            });
        }
        Ok(meta)
    }

    fn caller_lived_on(&self, caller: &Caller) -> Vec<String> {
        if caller.machine.is_some() {
            return Vec::new();
        }
        let mut machines = self
            .find_meta(&caller.thread_id)
            .map(|meta| meta.lived_on)
            .unwrap_or_default();
        machines.reverse();
        let mut seen = HashSet::new();
        machines.retain(|machine| seen.insert(machine.clone()));
        machines
    }

    pub(super) fn withhold_unreached(&self, caller: &Caller, answer: &mut serde_json::Value) {
        let Some(results) = answer
            .get_mut("results")
            .and_then(serde_json::Value::as_array_mut)
        else {
            return;
        };
        for item in results {
            let Some(meta) = item
                .get("target")
                .and_then(serde_json::Value::as_str)
                .and_then(|target| self.find_meta(target))
            else {
                continue;
            };
            if self.open_to(caller, &meta) {
                continue;
            }
            let refusal = match &caller.machine {
                Some(remote) => {
                    TargetRefusal::NotReached(self.inbound_target_refusal(&remote.peer))
                }
                None => TargetRefusal::OutsideSpace,
            };
            *item = serde_json::json!({
                "target": meta.id,
                "outcome": item["outcome"],
                "reason": refusal.per_item(&meta.id),
            });
        }
    }

    pub(super) fn reaches_thread(&self, caller: &Caller, thread: &str) -> bool {
        self.find_meta(thread)
            .is_none_or(|meta| self.open_to(caller, &meta))
    }

    pub(super) fn batch_target(
        &self,
        caller: &Caller,
        target: &str,
    ) -> Result<SessionMeta, String> {
        self.check_target(caller, target)
            .map_err(|refusal| refusal.per_item(target))
    }

    pub(in crate::app) fn dispatch_control_op(
        &mut self,
        caller: &Caller,
        op: ControlOp,
        cx: &mut HostCx,
    ) -> Answer {
        let now = match op {
            ControlOp::ListThreads(p) => return self.op_list_threads(caller, p, cx),
            ControlOp::Search(p) => return self.op_search(caller, p, cx),
            ControlOp::GetGit(p) => return self.op_get_git(caller, p, cx),
            ControlOp::ReviewCandidates(p) => return self.op_review_candidates(caller, p, cx),
            ControlOp::UpdateThreads(p) => return self.op_update_threads(caller, p, cx),
            ControlOp::ListProjects(p) => self.op_list_projects(caller, p, cx),
            ControlOp::GetThread(p) => return self.op_get_thread(caller, p, cx),
            ControlOp::Outline(p) => return self.op_outline(caller, p, cx),
            ControlOp::Read(p) => return self.op_read(caller, p, cx),
            ControlOp::SearchInItem(p) => return self.op_search_in_item(caller, p, cx),
            ControlOp::FileHistory(p) => return self.op_file_history(caller, p, cx),
            ControlOp::GetPullRequest(p) => self.op_get_pull_request(caller, p, cx),
            ControlOp::ListProviders(p) => self.op_list_providers(caller, p, cx),
            ControlOp::GetSettings(p) => self.op_get_settings(caller, p, cx),
            ControlOp::SettleSelf(p) => self.op_settle_self(caller, p, cx),
            ControlOp::StartThread(p) => return self.op_start_thread(caller, p, cx),
            ControlOp::SendMessage(p) => self.op_send_message(caller, p, cx),
            ControlOp::ControlThread(p) => self.op_control_thread(caller, p, cx),
            ControlOp::PullRequest(p) => return self.op_pull_request(caller, p, cx),
            ControlOp::Git(p) => return self.op_git(caller, p, cx),
            ControlOp::CreateProject(p) => self.op_create_project(caller, p, cx),
            ControlOp::MoveThread(p) => self.op_move_thread(caller, p, cx),
            ControlOp::NotifyWhen(p) => self.op_notify_when(caller, p, cx),
            ControlOp::CancelNotify(p) => self.op_cancel_notify(caller, p, cx),
            ControlOp::RespondInput(p) => self.op_respond_input(caller, p, cx),
            ControlOp::RespondApproval(p) => self.op_respond_approval(caller, p, cx),
            ControlOp::ReportResult(p) => self.op_report_result(caller, p),
            ControlOp::DeleteThreads(p) => return self.op_delete_threads(caller, p, cx),
            ControlOp::Rewind(p) => return self.op_rewind(caller, p, cx),
            ControlOp::PatchSettings(p) => self.op_patch_settings(caller, p, cx),
            ControlOp::SetTitle(p) => self.op_set_title(caller, p, cx),
            ControlOp::HandOver(p) => self.op_hand_over(caller, p),
            ControlOp::SetModelGuide(p) => self.op_set_model_guide(caller, p, cx),
            ControlOp::ListMachines(p) => return self.op_list_machines(caller, p, cx),
            ControlOp::StartThreadOnMachine(p) => {
                return self.op_start_thread_on_machine(caller, p, cx);
            }
        };
        Answer::Now(now)
    }

    pub(in crate::app) fn caller_ref(&self, caller: &Caller) -> ThreadRef {
        ThreadRef {
            thread_id: caller.thread_id.clone(),
            title: match &caller.machine {
                Some(remote) => remote.title.clone(),
                None => self
                    .find_meta(&caller.thread_id)
                    .map(|meta| meta.title)
                    .unwrap_or_default(),
            },
            machine: caller.machine.as_ref().map(|remote| remote.peer.id.clone()),
        }
    }

    pub(in crate::app) fn control_action(
        &self,
        caller: &Caller,
        action: &str,
        detail: Option<String>,
    ) -> ControlAction {
        let actor = self.caller_ref(caller);
        ControlAction {
            actor_thread_id: actor.thread_id,
            actor_title: actor.title,
            actor_machine: actor.machine,
            action: action.to_owned(),
            detail,
            message_id: None,
            due: None,
            delivery: None,
            terminal: None,
            text: None,
            command: None,
            cut: None,
        }
    }

    pub(in crate::app) fn audit(
        &mut self,
        caller: &Caller,
        target: &str,
        action: &str,
        detail: Option<String>,
        cx: &mut HostCx,
    ) {
        let action = self.control_action(caller, action, detail);
        if caller.machine.is_some() && target == caller.thread_id {
            self.record_activity(target, action, cx);
        } else {
            self.audit_action(target, action, cx);
        }
    }

    pub(in crate::app) fn audit_action(
        &mut self,
        target: &str,
        action: ControlAction,
        cx: &mut HostCx,
    ) {
        self.record_event(target, &AgentEvent::ControlAction(action.clone()), cx);
        self.record_activity(target, action, cx);
    }

    fn record_activity(&mut self, target: &str, action: ControlAction, cx: &mut HostCx) {
        let target_title = self
            .find_meta(target)
            .map(|meta| meta.title)
            .unwrap_or_default();
        let at = cx.clock().unix_millis();
        self.control.activity.push_front(ControlActivityEntry {
            target_thread_id: target.to_owned(),
            target_title,
            at,
            action,
        });
        self.control.activity.truncate(CONTROL_ACTIVITY_LIMIT);
        if let Some(unreadable) = &mut self.control.activity_unreadable {
            if let Some(error) = unreadable.first_refusal() {
                self.report_error(RuntimeError::FileUnreadable { error }, cx);
            }
            return;
        }
        let entries = self.control.activity.iter().cloned().collect();
        self.enqueue_store_write(StoreWrite::WriteControlActivity(entries), cx);
    }

    pub(crate) fn control_activity(
        &self,
        filter: &ControlActivityFilter,
        limit: usize,
    ) -> ControlActivityPage {
        let log = &self.control.activity;
        let matching = || log.iter().filter(|entry| filter.matches(entry));
        let mut threads = Vec::<ControlActivityThread>::new();
        let mut actions = Vec::<String>::new();
        for entry in log {
            for (id, title) in [
                (&entry.target_thread_id, &entry.target_title),
                (&entry.action.actor_thread_id, &entry.action.actor_title),
            ] {
                if !threads.iter().any(|thread| thread.id == *id) {
                    threads.push(ControlActivityThread {
                        id: id.clone(),
                        title: title.clone(),
                    });
                }
            }
            if !actions.contains(&entry.action.action) {
                actions.push(entry.action.action.clone());
            }
        }
        ControlActivityPage {
            entries: matching().take(limit).cloned().collect(),
            total: matching().count() as u32,
            threads,
            actions,
        }
    }

    pub(in crate::app) fn child_session_ids(&self, parent_id: &str) -> Vec<String> {
        self.sessions
            .iter()
            .filter(|child| child.parent_session_id.as_deref() == Some(parent_id))
            .map(|child| child.id.clone())
            .collect()
    }

    pub(in crate::app) fn store_meta(&mut self, meta: SessionMeta, cx: &mut HostCx) {
        if let Some(live) = self.meta_mut(&meta.id) {
            *live = meta.clone();
        }
        self.persist_meta(&meta, cx);
    }
}

const CUT_ID_BYTES: std::ops::Range<usize> = 8..36;

fn cut_id(id: &str) -> bool {
    CUT_ID_BYTES.contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
}

fn unix_ms(secs: u64) -> u64 {
    secs.saturating_mul(1000)
}

enum TargetRefusal {
    Unknown(Vec<String>),
    OutsideSpace,
    NotReached(String),
    Moved(String),
}

impl TargetRefusal {
    fn whole_call(&self, target: &str) -> String {
        match self {
            Self::Unknown(lived_on) if !lived_on.is_empty() => {
                format!("unknown thread: {target}; {}", lived_before(lived_on))
            }
            Self::Unknown(_) if cut_id(target) => {
                format!("unknown thread: {target}; pass the thread's id in full")
            }
            Self::Unknown(_) => format!("unknown thread: {target}"),
            Self::Moved(machine) => {
                format!("thread {target} moved to machine {machine}")
            }
            Self::OutsideSpace => {
                format!("refused: thread {target} is outside the space this turn runs in")
            }
            Self::NotReached(reason) => format!("refused: thread {target}: {reason}"),
        }
    }

    fn per_item(&self, target: &str) -> String {
        match self {
            Self::Unknown(lived_on) if !lived_on.is_empty() => {
                format!("unknown_thread: {}", lived_before(lived_on))
            }
            Self::Unknown(_) if cut_id(target) => {
                "unknown_thread: pass the thread's id in full".to_owned()
            }
            Self::Unknown(_) => "unknown_thread".to_owned(),
            Self::Moved(machine) => format!("thread_moved: to machine {machine}"),
            Self::OutsideSpace => "outside_space: this turn runs in a space".to_owned(),
            Self::NotReached(reason) => {
                format!("{}: {reason}", tcode_client::machines::MACHINE_REFUSES)
            }
        }
    }
}

fn lived_before(machines: &[String]) -> String {
    format!(
        "this thread's project moved here from machine {}, where a thread its history names may \
         still be: pass that machine to reach it there",
        machines.join(", then before that from ")
    )
}

impl AppState {
    fn authorize_space_control(&self, space: &CallerSpace, op: &ControlOp) -> Result<(), String> {
        let policy = &space.policy;
        let name = op.tool_name();
        let refused = |why: &str| Err(super::space_policy::refused_in_space(name, why));
        match op {
            ControlOp::GetSettings(_)
            | ControlOp::PatchSettings(_)
            | ControlOp::SetModelGuide(_)
            | ControlOp::CreateProject(_)
            | ControlOp::DeleteThreads(_) => refused("is not available"),
            ControlOp::ListMachines(_) | ControlOp::StartThreadOnMachine(_) => {
                refused("reaches no other machine")
            }
            ControlOp::PullRequest(_) | ControlOp::GetPullRequest(_) if !policy.git_remote => {
                refused("needs pull requests, which the space does not allow")
            }
            ControlOp::Git(params)
                if git_action(&params.op).is_some_and(GitAction::remote) && !policy.git_remote =>
            {
                refused("needs pushing and pulling, which the space does not allow")
            }
            ControlOp::MoveThread(params) if !space.holds(Some(&params.project_id)) => {
                refused("cannot move a thread out of the space's projects")
            }
            ControlOp::StartThread(params)
                if params
                    .project_id
                    .as_deref()
                    .is_some_and(|project| !space.holds(Some(project))) =>
            {
                refused("cannot start a thread outside the space's projects")
            }
            ControlOp::StartThread(params) => {
                let collaboration = params
                    .collaboration
                    .as_deref()
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(|id| self.settings.collaboration(id));
                match collaboration {
                    Some(None) => Ok(()),
                    Some(Some(collaboration)) => self
                        .collaboration_allowed(policy, collaboration)
                        .map_err(refusal),
                    None => {
                        let key = params.provider.as_deref().unwrap_or_default();
                        let provider = tcode_core::settings::provider_from_key(key)
                            .ok_or_else(|| format!("unknown provider: {}", key.trim()))?;
                        let profile = params
                            .profile
                            .as_deref()
                            .map(str::trim)
                            .filter(|id| !id.is_empty());
                        self.model_allowed(policy, provider, profile, params.model.as_deref())
                            .map_err(refusal)
                    }
                }
            }
            ControlOp::RespondApproval(params)
                if policy.approval == tcode_protocol::SpaceApproval::ReviewedOnly =>
            {
                let plan = params.approval_id.as_deref().is_some_and(|id| {
                    self.approval_requests(&params.thread_id)
                        .iter()
                        .any(|request| {
                            request.id == id
                                && matches!(request.kind, agent::ApprovalKind::Plan { .. })
                        })
                });
                if plan {
                    Ok(())
                } else {
                    refused("cannot answer an approval: the agent's harness settles them itself")
                }
            }
            ControlOp::ControlThread(params) => {
                use control_mcp::params::RunOp;
                for change in &params.changes {
                    match &change.op {
                        RunOp::SetModel { model } => {
                            if let Some(meta) = self.current_meta(&change.thread_id) {
                                self.model_allowed(
                                    policy,
                                    meta.provider,
                                    meta.profile_id.as_deref(),
                                    Some(model),
                                )
                                .map_err(refusal)?;
                            }
                        }
                        RunOp::Retry { .. } | RunOp::Compact | RunOp::SteerQueued { .. } => self
                            .session_setup_allowed(policy, &change.thread_id)
                            .map_err(refusal)?,
                        _ => {}
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

fn git_action(op: &control_mcp::GitOp) -> Option<GitAction> {
    use control_mcp::GitOp;
    match op {
        GitOp::Commit { .. } => Some(GitAction::Commit),
        GitOp::CommitPush { .. } => Some(GitAction::CommitPush),
        GitOp::Push => Some(GitAction::Push),
        GitOp::Pull => Some(GitAction::Pull),
        GitOp::PublishBranch => Some(GitAction::PublishBranch),
        GitOp::CheckoutBranch { .. } | GitOp::MergeWorktree | GitOp::ReleaseWorktree => None,
    }
}
