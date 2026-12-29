use control_mcp::params::{RunOp, ThreadOp};
use control_mcp::{
    BatchResponse, ControlOp, ControlThreadParams, ControlThreadResponse, ListMachinesParams,
    NotifyWhenParams, Outcome, RunResult, SendResponse, StartThreadOnMachineParams,
    StartThreadResponse, UpdateThreadsParams,
};
use tcode_client::machines::{MACHINE_UNREACHABLE, MachineInfo, MachineLink, NO_GROUP};
use tcode_core::control::{
    ControlWatch, Owed, OwedItem, OwedOp, RemoteChild, RemoteChildOp, RemoteChildState,
    RemoteDispatch,
};
use tcode_protocol::{Hidden, MachineCaller, MachineRequest, MachineResponse};

use super::owed::{Delivery, Heard, heard};
use crate::app::control::{Answer, Caller, finish_on_host, lean_start, update_answer};
use crate::app::*;

type Forwarded = Result<serde_json::Value, ProtocolError>;

fn from_machine(info: &MachineInfo, error: ProtocolError) -> String {
    format!(
        "machine \"{}\" ({}): {} ({})",
        info.title(),
        info.id,
        error.message,
        error.code
    )
}

fn naming_machine(answer: serde_json::Value, info: &MachineInfo) -> serde_json::Value {
    let machine = serde_json::json!({ "id": info.id, "name": info.title() });
    match answer {
        serde_json::Value::Object(mut fields) => {
            fields.insert("machine".into(), machine);
            serde_json::Value::Object(fields)
        }
        other => serde_json::json!({ "machine": machine, "answer": other }),
    }
}

impl AppState {
    fn may_reach_machines(&self, caller: &Caller) -> Result<MachineLink, String> {
        if !self.settings.control.machines {
            return Err(
                "refused: \"Let threads use the other machines of the group\" is off in \
                 Settings → Control on this machine"
                    .into(),
            );
        }
        if caller.space.is_some() {
            return Err("refused: a turn in a space reaches no other machine".into());
        }
        if caller.reach == Reach::Groups(Vec::new()) {
            return Err(
                "refused: this turn was started by someone who shares no other \
                        machine with this one, so it reaches none"
                    .into(),
            );
        }
        self.machine_link()
            .cloned()
            .map_err(|_| "refused: this machine is in no group".to_owned())
    }

    fn forward(
        &mut self,
        caller: &Caller,
        machine: String,
        op: ControlOp,
        attachments: Vec<Attachment>,
        cx: &mut HostCx,
        finish: impl FnOnce(
            &mut AppState,
            &MachineInfo,
            Forwarded,
            &mut HostCx,
        ) -> Result<serde_json::Value, String>
        + Send
        + 'static,
    ) -> Answer {
        self.forward_unless_refused(caller, machine, op, attachments, cx, finish, |_, _| {})
    }

    #[allow(clippy::too_many_arguments)]
    fn forward_unless_refused(
        &mut self,
        caller: &Caller,
        machine: String,
        op: ControlOp,
        attachments: Vec<Attachment>,
        cx: &mut HostCx,
        finish: impl FnOnce(
            &mut AppState,
            &MachineInfo,
            Forwarded,
            &mut HostCx,
        ) -> Result<serde_json::Value, String>
        + Send
        + 'static,
        not_sent: impl FnOnce(&mut AppState, &mut HostCx) + Send + 'static,
    ) -> Answer {
        let link = match self.may_reach_machines(caller) {
            Ok(link) => link,
            Err(refusal) => {
                not_sent(self, cx);
                return Answer::Now(Err(refusal));
            }
        };
        let mut args = op.args();
        let request_id = args["request_id"].as_str().map(str::to_owned);
        let sends_attachments = !attachments.is_empty();
        if sends_attachments {
            args[super::threads::SENT_ATTACHMENTS] = match serde_json::to_value(attachments) {
                Ok(attachments) => attachments,
                Err(error) => {
                    not_sent(self, cx);
                    return Answer::Now(Err(error.to_string()));
                }
            };
        }
        let request = MachineRequest::Control {
            caller: self.machine_caller(&caller.thread_id, request_id),
            tool: op.tool_name().to_owned(),
            args,
        };
        if sends_attachments
            && serde_json::to_vec(&request).map_or(0, |line| line.len())
                > tcode_protocol::MAX_LINE_BYTES
        {
            not_sent(self, cx);
            return Answer::Now(Err(format!(
                "refused: the attachments together are more than one request to another machine \
                 carries ({} MB once encoded); send fewer or smaller ones, in separate messages",
                tcode_protocol::MAX_LINE_BYTES / (1024 * 1024)
            )));
        }
        let written = matches!(op, ControlOp::StartThread(_)).then(|| self.store_write_barrier(cx));
        let reach = caller.reach.limit();
        let host_cx = cx.clone();
        let (sent, answer) = smol::channel::bounded(1);
        HostCx::spawn_detached(cx, async move {
            if let Some(written) = written
                && let Ok(Err(error)) | Err(error) = written
                    .recv()
                    .await
                    .map_err(|_| "the session store writer stopped".to_owned())
            {
                let _ = sent
                    .send(Err(format!(
                        "this machine could not record the dispatch before sending it: {error}"
                    )))
                    .await;
                return;
            }
            let info = match member(&link, &machine, reach.clone()).await {
                Ok(info) if sends_attachments && !takes_attachments(&info) => Err(format!(
                    "refused: machine \"{}\" runs an older Tcode, which takes no attachments \
                     from other machines",
                    info.title()
                )),
                found => found,
            };
            let info = match info {
                Ok(info) => info,
                Err(refusal) => {
                    let refusal = finish_on_host(host_cx, move |state, cx| {
                        not_sent(state, cx);
                        Err(refusal)
                    })
                    .await;
                    let _ = sent.send(refusal).await;
                    return;
                }
            };
            let answer = link.call(&info.id, request, reach).await;
            let finished = finish_on_host(host_cx, move |state, cx| {
                let reached = answer.is_ok();
                let left = answer
                    .as_ref()
                    .is_err_and(|error| error.code == tcode_client::machines::MACHINE_REMOVED);
                let answer = answer.and_then(|response| match response {
                    MachineResponse::Control(value) => Ok(value),
                    other => Err(ProtocolError {
                        code: "unexpected_reply".into(),
                        message: format!("the machine answered {other:?}"),
                    }),
                });
                let finished = finish(state, &info, answer, cx);
                state.machine_answered(&info.id, reached, left, true, cx);
                finished.map(|value| naming_machine(value, &info))
            })
            .await;
            let _ = sent.send(finished).await;
        });
        Answer::Later(cx.spawn_background(async move {
            answer
                .recv()
                .await
                .unwrap_or_else(|_| Err("the host stopped before the call finished".into()))
        }))
    }

    pub(in crate::app) fn forward_control_op(
        &mut self,
        caller: &Caller,
        machine: String,
        op: ControlOp,
        cx: &mut HostCx,
    ) -> Answer {
        if let Some(answer) = self.owed_op_call(caller, &machine, &op, cx) {
            return answer;
        }
        let thread = caller.thread_id.clone();
        let reach = caller.reach.clone();
        match op {
            ControlOp::SendMessage(mut params) => {
                let attachments =
                    match self.attachments_to_send(caller, params.attachments.take(), cx) {
                        Ok(attachments) => attachments,
                        Err(refusal) => return Answer::Now(Err(refusal)),
                    };
                let mode = params.mode.take().unwrap_or(control_mcp::SendMode::Steer);
                let opens = !matches!(mode, control_mcp::SendMode::Schedule { .. });
                params.mode = Some(mode);
                self.forward(
                    caller,
                    machine,
                    ControlOp::SendMessage(params),
                    attachments,
                    cx,
                    move |state, info, answer, cx| {
                        let mut value = answer.map_err(|error| from_machine(info, error))?;
                        let Ok(response) = serde_json::from_value::<SendResponse>(value.clone())
                        else {
                            return Ok(value);
                        };
                        for result in &response.results {
                            if opens && result.result.outcome == Outcome::Applied {
                                state.remote_child_heard(
                                    &thread,
                                    &info.id,
                                    &result.result.target,
                                    &reach,
                                    cx,
                                );
                            }
                        }
                        if let Some(results) = value["results"].as_array_mut() {
                            for result in results.iter_mut().filter_map(|r| r.as_object_mut()) {
                                result.insert("machine".into(), info.id.clone().into());
                            }
                        }
                        Ok(value)
                    },
                )
            }
            ControlOp::ControlThread(params) => {
                self.route_control_thread(caller, machine, params, cx)
            }
            ControlOp::UpdateThreads(params) => {
                self.route_update_threads(caller, machine, params, cx)
            }
            ControlOp::NotifyWhen(mut params) => {
                let id = params
                    .request_id
                    .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
                    .clone();
                let expected = self.expect_watch_elsewhere(caller, &machine, &id, &params, cx);
                let (lead, there, watch) = (thread.clone(), machine.clone(), id.clone());
                let answer = self.forward(
                    caller,
                    machine,
                    ControlOp::NotifyWhen(params),
                    Vec::new(),
                    cx,
                    move |state, info, answer, cx| {
                        let value = answer.as_ref().ok();
                        state.watching_elsewhere(&thread, &info.id, &id, value, expected, cx);
                        let mut value = answer.map_err(|error| from_machine(info, error))?;
                        if let Some(fields) = value.as_object_mut() {
                            fields.retain(|key, _| matches!(key.as_str(), "id" | "skipped"));
                        }
                        Ok(value)
                    },
                );
                if expected && matches!(answer, Answer::Now(Err(_))) {
                    self.watching_elsewhere(&lead, &there, &watch, None, true, cx);
                }
                answer
            }
            ControlOp::CancelNotify(params) => self.forward(
                caller,
                machine,
                ControlOp::CancelNotify(params),
                Vec::new(),
                cx,
                move |state, info, answer, cx| {
                    let value = answer.map_err(|error| from_machine(info, error))?;
                    let removed: Vec<String> = value["removed"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|id| id.as_str().map(str::to_owned))
                        .collect();
                    if !removed.is_empty() {
                        state.change_meta(&thread, cx, |meta| {
                            meta.control_watches.retain(|watch| {
                                watch.machine.as_deref() != Some(info.id.as_str())
                                    || !removed.contains(&watch.id)
                            });
                        });
                    }
                    Ok(value)
                },
            ),
            op => self.forward(caller, machine, op, Vec::new(), cx, |_, info, answer, _| {
                answer.map_err(|error| from_machine(info, error))
            }),
        }
    }

    fn forward_control_thread(
        &mut self,
        caller: &Caller,
        machine: String,
        params: ControlThreadParams,
        cx: &mut HostCx,
    ) -> Answer {
        self.forward(
            caller,
            machine,
            ControlOp::ControlThread(params),
            Vec::new(),
            cx,
            |_, info, answer, _| answer.map_err(|error| from_machine(info, error)),
        )
    }

    fn own_remote_child(&self, lead: &str, machine: &str, thread: &str) -> Option<RemoteChild> {
        self.find_meta(lead)?
            .remote_children
            .into_iter()
            .find(|child| {
                child.subagent
                    && child.machine == machine
                    && child.thread_id == thread
                    && child.state != RemoteChildState::MachineLeft
            })
    }

    fn owes_children_there(&self, caller: &Caller, machine: &str) -> bool {
        caller.space.is_none()
            && self.settings.control.machines
            && self.reaches_machine(&caller.reach, machine)
    }

    fn owed_op_call(
        &mut self,
        caller: &Caller,
        machine: &str,
        op: &ControlOp,
        cx: &mut HostCx,
    ) -> Option<Answer> {
        if !self.owes_children_there(caller, machine) {
            return None;
        }
        let lead = caller.thread_id.clone();
        let own =
            |state: &Self, thread: &str| state.own_remote_child(&lead, machine, thread).is_some();
        match op {
            ControlOp::RespondInput(params) if own(self, &params.thread_id) => {
                let Some(asked) = &params.question_id else {
                    return Some(Answer::Now(Err(format!(
                        "refused: name question_id: an answer to your subagent {} on machine \
                         {machine} is bound to the question it answers",
                        params.thread_id
                    ))));
                };
                let args = serde_json::to_value(params).ok()?;
                let key = format!("answer:{lead}:{machine}:{}:{asked}", params.thread_id);
                Some(self.owe_answer(caller, machine, &params.thread_id, false, key, args, cx))
            }
            ControlOp::RespondApproval(params) if own(self, &params.thread_id) => {
                let Some(asked) = &params.approval_id else {
                    return Some(Answer::Now(Err(format!(
                        "refused: name approval_id: an answer to your subagent {} on machine \
                         {machine} is bound to the approval it answers",
                        params.thread_id
                    ))));
                };
                let args = serde_json::to_value(params).ok()?;
                let key = format!("answer:{lead}:{machine}:{}:{asked}", params.thread_id);
                Some(self.owe_answer(caller, machine, &params.thread_id, true, key, args, cx))
            }
            _ => None,
        }
    }

    fn route_control_thread(
        &mut self,
        caller: &Caller,
        machine: String,
        params: ControlThreadParams,
        cx: &mut HostCx,
    ) -> Answer {
        let lead = caller.thread_id.clone();
        let owed: Vec<Option<RemoteChildOp>> = params
            .changes
            .iter()
            .map(|change| {
                let op = match change.op {
                    RunOp::Cancel => RemoteChildOp::Cancel,
                    RunOp::Interrupt => RemoteChildOp::Interrupt,
                    _ => return None,
                };
                self.own_remote_child(&lead, &machine, &change.thread_id)
                    .map(|_| op)
            })
            .collect();
        if !self.owes_children_there(caller, &machine) || owed.iter().all(Option::is_none) {
            return self.forward_control_thread(caller, machine, params, cx);
        }
        let ControlThreadParams {
            changes,
            request_id,
        } = params;
        let remember = request_id
            .as_ref()
            .map(|id| format!("{lead}/control_thread@{machine}/{id}"));
        if let Some(answer) = remember.as_deref().and_then(|key| self.answered(key)) {
            return Answer::Now(Ok(answer));
        }
        let (gather, answer) = Gather::new(
            changes.len(),
            remember,
            |results| {
                serde_json::to_value(ControlThreadResponse { results }).map_err(|e| e.to_string())
            },
            cx,
        );
        let mut rest = Vec::new();
        for (at, (change, op)) in changes.into_iter().zip(owed).enumerate() {
            match op {
                Some(op) => self.owe_item(
                    caller,
                    &machine,
                    at,
                    change.thread_id,
                    op,
                    &gather,
                    cx,
                    |result| RunResult {
                        result,
                        new_thread_id: None,
                    },
                ),
                None => rest.push((at, change)),
            }
        }
        if !rest.is_empty() {
            let (at, changes): (Vec<usize>, Vec<_>) = rest.into_iter().unzip();
            let targets = changes.iter().map(|c| c.thread_id.clone()).collect();
            let forwarded = self.forward_control_thread(
                caller,
                machine,
                ControlThreadParams {
                    changes,
                    request_id,
                },
                cx,
            );
            gather.forwarded(
                forwarded,
                at,
                targets,
                cx,
                |value| {
                    serde_json::from_value::<ControlThreadResponse>(value)
                        .ok()
                        .map(|response| response.results)
                },
                |result| RunResult {
                    result,
                    new_thread_id: None,
                },
            );
        }
        answer
    }

    fn route_update_threads(
        &mut self,
        caller: &Caller,
        machine: String,
        params: UpdateThreadsParams,
        cx: &mut HostCx,
    ) -> Answer {
        let lead = caller.thread_id.clone();
        let owed: Vec<bool> = params
            .changes
            .iter()
            .map(|change| {
                matches!(change.op, ThreadOp::Settle)
                    && self
                        .own_remote_child(&lead, &machine, &change.thread_id)
                        .is_some()
            })
            .collect();
        if !self.owes_children_there(caller, &machine)
            || params.dry_run == Some(true)
            || !owed.contains(&true)
        {
            let dry_run = params.dry_run == Some(true);
            return self.forward(
                caller,
                machine,
                ControlOp::UpdateThreads(params),
                Vec::new(),
                cx,
                move |_, info, answer, _| {
                    let value = answer.map_err(|error| from_machine(info, error))?;
                    match serde_json::from_value::<BatchResponse>(value.clone()) {
                        Ok(BatchResponse { results }) if !dry_run => update_answer(results),
                        _ => Ok(value),
                    }
                },
            );
        }
        let UpdateThreadsParams { changes, dry_run } = params;
        let (gather, answer) = Gather::new(changes.len(), None, update_answer, cx);
        let mut rest = Vec::new();
        for (at, (change, owed)) in changes.into_iter().zip(owed).enumerate() {
            if owed {
                self.owe_item(
                    caller,
                    &machine,
                    at,
                    change.thread_id,
                    RemoteChildOp::Settle,
                    &gather,
                    cx,
                    |result| result,
                );
            } else {
                rest.push((at, change));
            }
        }
        if !rest.is_empty() {
            let (at, changes): (Vec<usize>, Vec<_>) = rest.into_iter().unzip();
            let targets = changes.iter().map(|c| c.thread_id.clone()).collect();
            let forwarded = self.forward(
                caller,
                machine,
                ControlOp::UpdateThreads(UpdateThreadsParams { changes, dry_run }),
                Vec::new(),
                cx,
                |_, info, answer, _| answer.map_err(|error| from_machine(info, error)),
            );
            gather.forwarded(
                forwarded,
                at,
                targets,
                cx,
                |value| {
                    serde_json::from_value::<BatchResponse>(value)
                        .ok()
                        .map(|response| response.results)
                },
                |result| result,
            );
        }
        answer
    }

    #[allow(clippy::too_many_arguments)]
    fn owe_item<T: Send + 'static>(
        &mut self,
        caller: &Caller,
        machine: &str,
        at: usize,
        thread: String,
        op: RemoteChildOp,
        gather: &Gather<T>,
        cx: &mut HostCx,
        wrap: fn(control_mcp::BatchResult) -> T,
    ) {
        let (kept, target, machine_id) = (gather.clone(), thread.clone(), machine.to_owned());
        let refused = self.owe_child_op(
            &caller.thread_id,
            machine,
            &thread,
            op,
            Some(caller.reach.clone()),
            cx,
            Box::new(move |state, delivery, _| {
                kept.put(
                    state,
                    at,
                    wrap(run_result(&target, &machine_id, delivery).result),
                );
            }),
        );
        if let Err(error) = refused {
            let result = run_result(&thread, machine, Delivery::Refused(error.message)).result;
            gather.put(self, at, wrap(result));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn owe_answer(
        &mut self,
        caller: &Caller,
        machine: &str,
        thread: &str,
        approval: bool,
        id: String,
        args: serde_json::Value,
        cx: &mut HostCx,
    ) -> Answer {
        let (sent, answer) = smol::channel::bounded(1);
        let (target, machine_id) = (thread.to_owned(), machine.to_owned());
        let owed = Owed {
            id,
            machine: machine.to_owned(),
            to_thread: thread.to_owned(),
            from_thread: caller.thread_id.clone(),
            item: OwedItem::Op {
                op: OwedOp::Answer { approval, args },
            },
            reach: Some(caller.reach.clone()),
        };
        self.owe(
            owed,
            cx,
            Some(Box::new(move |_, delivery, _| {
                let answered = match delivery {
                    Delivery::Applied => Ok(serde_json::json!({
                        "thread_id": target, "machine": machine_id, "answered": true,
                    })),
                    Delivery::Queued(error) => Ok(serde_json::json!({
                        "thread_id": target, "machine": machine_id, "answered": false,
                        "queued": format!("{} ({}); the answer is sent when it can be", error.message, error.code),
                    })),
                    Delivery::Lapsed(reason) => Err(format!(
                        "refused: that request is no longer pending in thread {target}{}",
                        reason.map(|reason| format!(": {reason}")).unwrap_or_default()
                    )),
                    Delivery::Refused(reason) => Err(format!("refused: {reason}")),
                };
                let _ = sent.try_send(answered);
            })),
        );
        Answer::Later(cx.spawn_background(async move {
            answer
                .recv()
                .await
                .unwrap_or_else(|_| Err("the host stopped before the call finished".into()))
        }))
    }

    pub(in crate::app) fn op_list_machines(
        &mut self,
        caller: &Caller,
        _params: ListMachinesParams,
        cx: &mut HostCx,
    ) -> Answer {
        let link = match self.may_reach_machines(caller) {
            Ok(link) => link,
            Err(refusal) => return Answer::Now(Err(refusal)),
        };
        let reach = caller.reach.limit();
        Answer::Later(cx.spawn_background(async move {
            let machines = link.machines(true, reach).await.map_err(no_group)?;
            let machines: Vec<serde_json::Value> = machines
                .iter()
                .filter(|info| info.this_machine || info.hidden != Some(Hidden::FromGroup))
                .map(|info| {
                    let mut listed = serde_json::json!({
                        "id": info.id,
                        "name": info.title(),
                        "host_name": info.name,
                        "this_machine": info.this_machine,
                        "reachable": info.reachable,
                        "accepts_projects": info.accepts_projects,
                        "same_version": info.protocol_ok,
                    });
                    match info.inbound {
                        Some(inbound) => listed["inbound"] = serde_json::json!(inbound),
                        None => listed["accepts_threads"] = serde_json::json!(info.accepts_threads),
                    }
                    listed
                })
                .collect();
            Ok(serde_json::json!({ "machines": machines }))
        }))
    }

    pub(in crate::app) fn op_start_thread_on_machine(
        &mut self,
        caller: &Caller,
        mut params: StartThreadOnMachineParams,
        cx: &mut HostCx,
    ) -> Answer {
        if params.request_id.trim().is_empty() {
            return Answer::Now(Err("request_id must not be empty".into()));
        }
        let attachments = match self.attachments_to_send(caller, params.attachments.take(), cx) {
            Ok(attachments) => attachments,
            Err(refusal) => return Answer::Now(Err(refusal)),
        };
        let subagent = params.subagent.unwrap_or(false);
        if subagent
            && self
                .find_meta(&caller.thread_id)
                .is_some_and(|meta| meta.collaboration_id.is_some() && meta.dual.is_none())
        {
            return Answer::Now(Err(
                "refused: this thread runs under a collaboration, whose members are all on \
                 this machine; start its subagents here with start_thread"
                    .into(),
            ));
        }
        let thread = caller.thread_id.clone();
        let request_id = params.request_id.clone();
        let machine = params.machine.clone();
        let title = params.title.clone().unwrap_or_default();
        let title_given = !title.trim().is_empty();
        let reach = Some(caller.reach.clone());
        let start = params.start_thread();
        if subagent {
            let now = cx.clock().unix_secs();
            let reach = reach.clone();
            self.change_meta(&thread, cx, |meta| {
                if !meta.remote_dispatches.iter().any(|dispatch| {
                    dispatch.machine == machine && dispatch.request_id == request_id
                }) {
                    meta.remote_dispatches.push(RemoteDispatch {
                        machine: machine.clone(),
                        request_id: request_id.clone(),
                        title,
                        sent_at: now,
                        reach,
                    });
                }
            });
        }
        let forget_dispatch = {
            let (thread, machine, request_id) =
                (thread.clone(), machine.clone(), request_id.clone());
            move |state: &mut AppState, cx: &mut HostCx| {
                state.change_meta(&thread, cx, |meta| {
                    meta.remote_dispatches.retain(|dispatch| {
                        !(dispatch.machine == machine && dispatch.request_id == request_id)
                    });
                });
            }
        };
        let not_sent = forget_dispatch.clone();
        self.forward_unless_refused(
            caller,
            machine.clone(),
            ControlOp::StartThread(start),
            attachments,
            cx,
            move |state, info, answer, cx| {
                if let Err(error) = &answer
                    && error.code != MACHINE_UNREACHABLE
                {
                    forget_dispatch(state, cx);
                }
                let value = answer.map_err(|error| from_machine(info, error))?;
                let started: StartThreadResponse = serde_json::from_value(value)
                    .map_err(|error| format!("the machine's answer was not understood: {error}"))?;
                if subagent {
                    state.remember_remote_child(
                        &thread,
                        &info.id,
                        &started.thread_id,
                        &started.title,
                        &request_id,
                        reach,
                        cx,
                    );
                }
                let link = tcode_core::notice::thread_ref(&started.thread_id, Some(&info.id));
                let mut answer = lean_start(started, title_given)?;
                answer["link"] = format!("tcode-thread://{link}").into();
                Ok(answer)
            },
            move |state, cx| {
                if subagent {
                    not_sent(state, cx);
                }
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn remember_remote_child(
        &mut self,
        lead: &str,
        machine: &str,
        thread: &str,
        title: &str,
        request_id: &str,
        reach: Option<Reach>,
        cx: &mut HostCx,
    ) {
        let now = cx.clock().unix_secs();
        self.change_meta(lead, cx, |meta| {
            meta.remote_dispatches.retain(|dispatch| {
                !(dispatch.machine == machine && dispatch.request_id == request_id)
            });
            if meta.remote_children.iter().any(|child| {
                child.machine == machine
                    && (child.request_id == request_id || child.thread_id == thread)
            }) {
                return;
            }
            meta.remote_children.push(RemoteChild {
                machine: machine.to_owned(),
                thread_id: thread.to_owned(),
                title: title.to_owned(),
                request_id: request_id.to_owned(),
                subagent: true,
                state: RemoteChildState::Running,
                updated_at: now,
                pending: None,
                report_taken: None,
                report_taken_unsent: false,
                turn: None,
                heard: Vec::new(),
                reach,
            });
        });
    }

    pub(super) fn mutate_remote_child(
        &mut self,
        lead: &str,
        machine: &str,
        thread: &str,
        cx: &mut HostCx,
        f: impl FnOnce(&mut RemoteChild),
    ) {
        let mut f = Some(f);
        self.change_meta(lead, cx, |meta| {
            for child in &mut meta.remote_children {
                if child.machine == machine
                    && child.thread_id == thread
                    && let Some(apply) = f.take()
                {
                    apply(child);
                }
            }
        });
    }

    fn remote_child_heard(
        &mut self,
        lead: &str,
        machine: &str,
        thread: &str,
        reach: &Reach,
        cx: &mut HostCx,
    ) {
        let now = cx.clock().unix_secs();
        self.mutate_remote_child(lead, machine, thread, cx, |child| {
            if child.subagent && child.state != RemoteChildState::MachineLeft {
                child.state = RemoteChildState::Running;
                child.updated_at = now;
                child.reach = Some(reach.clone());
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn owe_child_op(
        &mut self,
        lead: &str,
        machine: &str,
        thread: &str,
        op: RemoteChildOp,
        reach: Option<Reach>,
        cx: &mut HostCx,
        delivered: super::owed::Delivered,
    ) -> Result<(), ProtocolError> {
        let refused = |message: &str| ProtocolError::new("remote_child_state", message);
        let Some(child) = self.own_remote_child(lead, machine, thread) else {
            return Err(refused(
                "This thread did not start that thread on that machine.",
            ));
        };
        if reach
            .as_ref()
            .is_some_and(|reach| !self.reaches_machine(reach, machine))
        {
            return Err(refused(&out_of_reach(machine)));
        }
        let owed = self.owed_ops_to(lead, machine, thread);
        let pending = |kind: fn(&OwedOp) -> bool| {
            owed.iter()
                .any(|owed| matches!(&owed.item, OwedItem::Op { op } if kind(op)))
        };
        let cancelling = pending(|op| matches!(op, OwedOp::Cancel { .. }));
        let open = matches!(
            child.state,
            RemoteChildState::Reported | RemoteChildState::Failed
        );
        let fits = match op {
            RemoteChildOp::Interrupt => child.state == RemoteChildState::Running,
            RemoteChildOp::Cancel => {
                matches!(
                    child.state,
                    RemoteChildState::Running | RemoteChildState::Interrupted
                ) || open
            }
            RemoteChildOp::Settle => open,
        };
        match op {
            RemoteChildOp::Cancel | RemoteChildOp::Interrupt if cancelling => {
                delivered(
                    self,
                    Delivery::Queued(ProtocolError::new(
                        "queued",
                        "a cancel of that thread is already on its way",
                    )),
                    cx,
                );
                return Ok(());
            }
            RemoteChildOp::Settle if cancelling => {
                return Err(refused("A cancel of that thread is still to be sent."));
            }
            _ if !fits => {
                return Err(refused("That thread is not in a state this asks of it."));
            }
            _ => {}
        }
        if op == RemoteChildOp::Cancel {
            for superseded in owed
                .iter()
                .filter(|owed| matches!(&owed.item, OwedItem::Op { op } if !matches!(op, OwedOp::Answer { .. })))
            {
                self.forget_owed(&superseded.id, cx);
            }
        } else if pending(match op {
            RemoteChildOp::Interrupt => |held| matches!(held, OwedOp::Interrupt { .. }),
            _ => |held| matches!(held, OwedOp::Settle { .. }),
        }) {
            delivered(
                self,
                Delivery::Queued(ProtocolError::new("queued", "already on its way")),
                cx,
            );
            return Ok(());
        }
        let turn = child.turn.clone();
        let op = match op {
            RemoteChildOp::Interrupt => OwedOp::Interrupt { turn },
            RemoteChildOp::Cancel => OwedOp::Cancel { turn },
            RemoteChildOp::Settle => OwedOp::Settle { turn },
        };
        let owed = Owed {
            id: uuid::Uuid::new_v4().to_string(),
            machine: machine.to_owned(),
            to_thread: thread.to_owned(),
            from_thread: lead.to_owned(),
            item: OwedItem::Op { op },
            reach,
        };
        self.owe(owed, cx, Some(delivered));
        Ok(())
    }

    pub(in crate::app) fn settle_remote_children(&mut self, lead: &str, cx: &mut HostCx) {
        if cx.space.is_some() {
            return;
        }
        let open: Vec<RemoteChild> = self
            .find_meta(lead)
            .into_iter()
            .flat_map(|meta| meta.remote_children)
            .filter(|child| {
                child.subagent
                    && matches!(
                        child.state,
                        RemoteChildState::Reported | RemoteChildState::Failed
                    )
                    && child.pending.is_none()
            })
            .collect();
        for child in open {
            let _ = self.owe_child_op(
                lead,
                &child.machine,
                &child.thread_id,
                RemoteChildOp::Settle,
                cx.reach.clone(),
                cx,
                Box::new(|_, _, _| {}),
            );
        }
    }

    pub(crate) fn control_remote_child(
        &mut self,
        lead: &str,
        machine: &str,
        thread: &str,
        op: RemoteChildOp,
        cx: &mut HostCx,
    ) -> HostTask<Result<(), ProtocolError>> {
        let (sent, answer) = smol::channel::bounded(1);
        let refused = self.owe_child_op(
            lead,
            machine,
            thread,
            op,
            cx.reach.clone(),
            cx,
            Box::new(move |_, delivery, _| {
                let _ = sent.try_send(match delivery {
                    Delivery::Refused(message) => Err(ProtocolError::new("refused", message)),
                    _ => Ok(()),
                });
            }),
        );
        if let Err(error) = refused {
            return cx.spawn_background(async move { Err(error) });
        }
        cx.spawn_background(async move { answer.recv().await.unwrap_or(Ok(())) })
    }

    pub(super) fn send_report_taken_to(&mut self, machine: Option<&str>, cx: &mut HostCx) {
        let due: Vec<(String, RemoteChild)> = self
            .sessions
            .iter()
            .flat_map(|meta| {
                meta.remote_children
                    .iter()
                    .filter(|child| {
                        machine.is_none_or(|machine| child.machine == machine)
                            && child.state != RemoteChildState::MachineLeft
                            && child.report_taken_unsent
                    })
                    .map(|child| (meta.id.clone(), child.clone()))
            })
            .collect();
        for (lead, child) in due {
            let Some(report) = child.report_taken.clone() else {
                continue;
            };
            let (machine, thread) = (child.machine.clone(), child.thread_id.clone());
            self.call_machine(
                &child.machine,
                None,
                Some(format!("taken:{machine}:{thread}:{report}")),
                MachineRequest::ReportTaken {
                    child_thread_id: thread.clone(),
                    report: Some(report.clone()),
                },
                false,
                cx,
                move |state, answer, cx| match heard(&answer) {
                    Heard::Taken | Heard::Lapsed(_) | Heard::Ended => {
                        state.mutate_remote_child(&lead, &machine, &thread, cx, |child| {
                            if child.report_taken.as_deref() == Some(report.as_str()) {
                                child.report_taken_unsent = false;
                            }
                        });
                    }
                    Heard::Moved(machine) => state.thread_moved(&thread, &machine, cx),
                    Heard::Removed | Heard::Older | Heard::Kept(_) => {}
                },
            );
        }
    }

    fn expect_watch_elsewhere(
        &mut self,
        caller: &Caller,
        machine: &str,
        id: &str,
        params: &NotifyWhenParams,
        cx: &mut HostCx,
    ) -> bool {
        let lead = &caller.thread_id;
        let held = self.find_meta(lead).is_some_and(|meta| {
            meta.control_watches
                .iter()
                .any(|held| held.id == id && held.machine.as_deref() == Some(machine))
        });
        if held {
            return false;
        }
        let watch = ControlWatch {
            id: id.to_owned(),
            thread_ids: params.thread_ids.clone(),
            events: params.events.iter().copied().collect(),
            space: None,
            reach: Some(caller.reach.clone()),
            machine: Some(machine.to_owned()),
        };
        self.change_meta(lead, cx, |meta| meta.control_watches.push(watch));
        true
    }

    fn watching_elsewhere(
        &mut self,
        lead: &str,
        machine: &str,
        id: &str,
        answer: Option<&serde_json::Value>,
        expected: bool,
        cx: &mut HostCx,
    ) {
        if !expected {
            return;
        }
        let watched: Vec<&str> = answer
            .filter(|answer| answer["id"].as_str() == Some(id))
            .and_then(|answer| answer["thread_ids"].as_array())
            .map(|threads| threads.iter().filter_map(|id| id.as_str()).collect())
            .unwrap_or_default();
        self.change_meta(lead, cx, |meta| {
            for held in &mut meta.control_watches {
                if held.id == id && held.machine.as_deref() == Some(machine) {
                    held.thread_ids
                        .retain(|thread| watched.contains(&thread.as_str()));
                }
            }
            meta.control_watches
                .retain(|held| !held.thread_ids.is_empty());
        });
    }

    pub(in crate::app) fn unwatch_on_machine(
        &mut self,
        caller: &Caller,
        watch: ControlWatch,
        cx: &mut HostCx,
    ) {
        let Some(machine) = watch.machine.clone() else {
            return;
        };
        let request = MachineRequest::Control {
            caller: self.machine_caller(&caller.thread_id, None),
            tool: "cancel_notify".into(),
            args: serde_json::json!({ "ids": [watch.id] }),
        };
        let reach = caller.reach.limit();
        self.call_machine(&machine, reach, None, request, true, cx, |_, _, _| {});
    }

    pub(super) fn machine_caller(&self, thread: &str, request_id: Option<String>) -> MachineCaller {
        let meta = self.current_meta(thread);
        MachineCaller {
            thread_id: thread.to_owned(),
            title: meta.map(|meta| meta.title.clone()).unwrap_or_default(),
            request_id,
        }
    }

    pub(in crate::app) fn reports_taken(&mut self, reports: &[ReportHandover], cx: &mut HostCx) {
        let machines: BTreeSet<String> = reports
            .iter()
            .filter_map(|report| report.remote.as_ref().map(|(machine, _)| machine.clone()))
            .collect();
        for machine in machines {
            self.send_report_taken_to(Some(&machine), cx);
        }
    }
}

fn run_result(target: &str, machine: &str, delivery: Delivery) -> RunResult {
    let (outcome, reason) = match delivery {
        Delivery::Applied => (Outcome::Applied, None),
        Delivery::Lapsed(reason) => (
            Outcome::Skipped,
            Some(format!(
                "lapsed: the turn it was meant for is over{}",
                reason
                    .map(|reason| format!(" ({reason})"))
                    .unwrap_or_default()
            )),
        ),
        Delivery::Queued(error) => (
            Outcome::Applied,
            Some(format!(
                "queued: machine {machine} cannot take it now ({}); it is sent when it can",
                error.message
            )),
        ),
        Delivery::Refused(reason) => (Outcome::Failed, Some(reason)),
    };
    RunResult {
        result: control_mcp::BatchResult {
            target: target.to_owned(),
            outcome,
            reason,
            side_effects: None,
        },
        new_thread_id: None,
    }
}

fn out_of_reach(machine: &str) -> String {
    format!("{machine} is not a machine this thread can use")
}

async fn member(
    link: &MachineLink,
    machine: &str,
    reach: Option<Vec<String>>,
) -> Result<MachineInfo, String> {
    let machines = link.machines(false, reach).await.map_err(no_group)?;
    let info = machines
        .into_iter()
        .find(|info| info.id == machine)
        .ok_or_else(|| {
            format!(
                "refused: {}; list_machines lists those it can",
                out_of_reach(machine)
            )
        })?;
    if info.this_machine {
        return Err(format!(
            "{machine} is this machine: omit machine to run the call here"
        ));
    }
    Ok(info)
}

const SENT_ATTACHMENTS_SINCE: u32 = 45;

fn takes_attachments(info: &MachineInfo) -> bool {
    info.version
        .as_ref()
        .is_some_and(|version| version.protocol_version >= SENT_ATTACHMENTS_SINCE)
}

fn no_group(error: ProtocolError) -> String {
    if error.code == NO_GROUP {
        "refused: this machine is in no group".into()
    } else {
        error.message
    }
}

type Respond<T> = fn(Vec<T>) -> Result<serde_json::Value, String>;

struct Gathered<T> {
    results: Vec<Option<T>>,
    remember: Option<String>,
    sent: Option<smol::channel::Sender<Result<serde_json::Value, String>>>,
    respond: Respond<T>,
}

struct Gather<T>(std::sync::Arc<std::sync::Mutex<Gathered<T>>>);

impl<T> Clone for Gather<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Send + 'static> Gather<T> {
    fn new(
        items: usize,
        remember: Option<String>,
        respond: Respond<T>,
        cx: &HostCx,
    ) -> (Self, Answer) {
        let (sent, answer) = smol::channel::bounded(1);
        let gather = Self(std::sync::Arc::new(std::sync::Mutex::new(Gathered {
            results: (0..items).map(|_| None).collect(),
            remember,
            sent: Some(sent),
            respond,
        })));
        let answer = Answer::Later(cx.spawn_background(async move {
            answer
                .recv()
                .await
                .unwrap_or_else(|_| Err("the host stopped before the call finished".into()))
        }));
        (gather, answer)
    }

    fn put(&self, state: &mut AppState, at: usize, result: T) {
        let mut held = self.0.lock().unwrap();
        held.results[at] = Some(result);
        if !held.results.iter().all(Option::is_some) {
            return;
        }
        let Some(sent) = held.sent.take() else {
            return;
        };
        let results = held.results.drain(..).flatten().collect();
        let value = (held.respond)(results);
        if let (Some(key), Ok(value)) = (held.remember.take(), &value) {
            state.remember_answer(key, value.clone());
        }
        let _ = sent.try_send(value);
    }

    fn forwarded(
        &self,
        forwarded: Answer,
        at: Vec<usize>,
        targets: Vec<String>,
        cx: &mut HostCx,
        read: fn(serde_json::Value) -> Option<Vec<T>>,
        wrap: fn(control_mcp::BatchResult) -> T,
    ) {
        let gather = self.clone();
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let answer = match forwarded {
                Answer::Now(answer) => answer,
                Answer::Later(task) => task.await,
            };
            host_cx.enqueue(move |state, _| {
                let failed = |reason: String| -> Vec<T> {
                    targets
                        .iter()
                        .map(|target| {
                            wrap(control_mcp::BatchResult {
                                target: target.clone(),
                                outcome: Outcome::Failed,
                                reason: Some(reason.clone()),
                                side_effects: None,
                            })
                        })
                        .collect()
                };
                let results = match answer.map(read) {
                    Ok(Some(results)) if results.len() == at.len() => results,
                    Ok(_) => failed("the machine's answer was not understood".into()),
                    Err(error) => failed(error),
                };
                for (at, result) in at.into_iter().zip(results) {
                    gather.put(state, at, result);
                }
            });
        });
    }
}
