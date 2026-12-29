use control_mcp::{RespondApprovalParams, RespondInputParams};
use tcode_client::machines::{RELATION_ENDED, RETRY_LATER};
use tcode_core::control::{OwedOp, RemoteChildState, RemoteParent, TurnRef, action};
use tcode_protocol::{MachineRequest, MachineResponse};

use super::MachinePeer;
use super::owed::REFUSED;
use super::threads::agent_cx;
use crate::app::control::{Caller, RemoteCaller};
use crate::app::*;

type Replied = Result<MachineResponse, ProtocolError>;

fn ended(message: &str) -> Replied {
    Err(ProtocolError::new(RELATION_ENDED, message))
}

fn earlier(turn: &TurnRef, than: &TurnRef) -> bool {
    match (turn.started_at, than.started_at) {
        (Some(turn), Some(than)) => turn < than,
        _ => turn.index < than.index,
    }
}

struct Callback {
    thread_id: String,
    from_thread_id: String,
    from_title: String,
    text: String,
    report: Option<String>,
    state: Option<RemoteChildState>,
    watch: Option<String>,
    id: Option<String>,
    request_id: Option<String>,
    turn: Option<TurnRef>,
}

impl AppState {
    pub(super) fn machine_reply(
        &mut self,
        peer: &MachinePeer,
        request: MachineRequest,
        cx: &mut HostCx,
    ) -> HostTask<Replied> {
        let host_cx = cx;
        let thread = match &request {
            MachineRequest::Callback { thread_id, .. }
            | MachineRequest::ChildOp { thread_id, .. }
            | MachineRequest::Moved { thread_id, .. } => Some(thread_id),
            MachineRequest::ReportTaken {
                child_thread_id, ..
            } => Some(child_thread_id),
            _ => None,
        };
        if thread.is_some_and(|id| self.current_meta(id).is_some() && self.thread_moving(id)) {
            return host_cx.ready(Err(ProtocolError::new(
                RETRY_LATER,
                "that thread is moving to another machine; send it again later",
            )));
        }
        let cx = &mut agent_cx(host_cx);
        let answer = match request {
            MachineRequest::Callback {
                thread_id,
                from_thread_id,
                from_title,
                text,
                report,
                state,
                watch,
                id,
                request_id,
                asks: _,
                turn,
            } => self.receive_callback(
                peer,
                Callback {
                    thread_id,
                    from_thread_id,
                    from_title,
                    text,
                    report,
                    state,
                    watch,
                    id,
                    request_id,
                    turn,
                },
                cx,
            ),
            MachineRequest::ReportTaken {
                child_thread_id,
                report,
            } => self.report_taken_by_lead(peer, &child_thread_id, report, cx),
            MachineRequest::ChildOp {
                id,
                thread_id,
                lead_thread_id,
                op,
            } => {
                return self.child_op_once_loaded(
                    peer.clone(),
                    id,
                    thread_id,
                    lead_thread_id,
                    op,
                    host_cx,
                );
            }
            MachineRequest::Moved { thread_id, machine } => {
                if machine == peer.id {
                    self.thread_moved(&thread_id, &machine, cx);
                    Ok(MachineResponse::Done)
                } else {
                    ended("only the machine a thread moved to says where it lives")
                }
            }
            other => Err(ProtocolError::out_of_scope(format!(
                "{:?} is not a reply",
                other.kind()
            ))),
        };
        let written = self.store_write_barrier(host_cx);
        host_cx.spawn_background(async move {
            match written.recv().await {
                Ok(Ok(())) => answer,
                Ok(Err(error)) => Err(ProtocolError::new(RETRY_LATER, error)),
                Err(_) => Err(ProtocolError::new(
                    RETRY_LATER,
                    "this machine's session store has stopped",
                )),
            }
        })
    }

    fn moved_from_here(&self, thread: &str) -> Option<Replied> {
        if self.current_meta(thread).is_some() {
            return None;
        }
        let machine = self.moves.moved_threads.get(thread)?;
        Some(Ok(MachineResponse::Moved {
            machine: machine.clone(),
        }))
    }

    fn receive_callback(
        &mut self,
        peer: &MachinePeer,
        callback: Callback,
        cx: &mut HostCx,
    ) -> Replied {
        if let Some(moved) = self.moved_from_here(&callback.thread_id) {
            return moved;
        }
        let Some(lead) = self.find_meta(&callback.thread_id) else {
            return ended("no thread here waits on that thread of yours");
        };
        if lead.archived_at.is_some() {
            return ended("the thread that waited on that thread of yours is archived");
        }
        let text =
            tcode_core::notice::on_machine(&callback.text, &callback.from_thread_id, &peer.id);
        if let Some(id) = &callback.watch {
            let Some(watch) = lead
                .control_watches
                .iter()
                .find(|watch| {
                    watch.id == *id
                        && watch.machine.is_some()
                        && watch.thread_ids.contains(&callback.from_thread_id)
                })
                .cloned()
            else {
                return ended("no thread here watches that thread of yours any more");
            };
            self.change_meta(&lead.id, cx, |meta| {
                for held in &mut meta.control_watches {
                    if held.id == *id && held.machine == watch.machine {
                        held.thread_ids
                            .retain(|thread| *thread != callback.from_thread_id);
                    }
                }
                meta.control_watches
                    .retain(|watch| !watch.thread_ids.is_empty());
            });
            if !callback.text.is_empty() {
                let mut watch_cx = cx.clone();
                watch_cx.space = watch.space;
                watch_cx.reach = watch.reach;
                self.deliver_orchestrate_callback_to_parent(&lead.id, text, &mut watch_cx);
            }
            return Ok(MachineResponse::Done);
        }
        let matches = |child: &tcode_core::control::RemoteChild| {
            child.thread_id == callback.from_thread_id
                && child.state != RemoteChildState::MachineLeft
                && (child.machine == peer.id
                    || callback.request_id.as_ref() == Some(&child.request_id))
        };
        let mut child = lead.remote_children.iter().find(|c| matches(c)).cloned();
        let dispatched = callback.request_id.as_ref().and_then(|request_id| {
            let sent = |dispatch: &&tcode_core::control::RemoteDispatch| {
                dispatch.request_id == *request_id
            };
            let mut sent_there = lead.remote_dispatches.iter().filter(sent);
            sent_there
                .clone()
                .find(|dispatch| dispatch.machine == peer.id)
                .or_else(|| sent_there.next())
                .cloned()
        });
        if child.is_none()
            && !lead
                .remote_children
                .iter()
                .any(|child| child.thread_id == callback.from_thread_id)
            && let Some(dispatch) = dispatched
        {
            self.change_meta(&lead.id, cx, |meta| {
                meta.remote_dispatches.retain(|held| *held != dispatch);
            });
            self.remember_remote_child(
                &lead.id,
                &peer.id,
                &callback.from_thread_id,
                &callback.from_title,
                &dispatch.request_id,
                dispatch.reach.clone(),
                cx,
            );
            child = self
                .find_meta(&lead.id)
                .and_then(|lead| lead.remote_children.into_iter().find(|c| matches(c)));
        }
        let Some(child) = child else {
            return Err(ProtocolError::new(
                RETRY_LATER,
                "no thread here knows that thread of yours yet; send it again later",
            ));
        };
        cx.reach = child.reach.clone();
        let heard_key = callback.id.as_ref().map(|id| match &callback.turn {
            Some(turn) => format!(
                "{id}@{}:{}",
                turn.index,
                turn.started_at.map(|at| at.to_string()).unwrap_or_default()
            ),
            None => id.clone(),
        });
        if callback.report.is_none()
            && heard_key
                .as_ref()
                .is_some_and(|key| child.heard.contains(key))
        {
            return Ok(MachineResponse::Done);
        }
        let machine = child.machine.clone();
        if let Some(turn) = callback.turn.clone() {
            self.mutate_remote_child(&lead.id, &machine, &child.thread_id, cx, |kept| {
                if kept.turn.as_ref().is_none_or(|kept| !earlier(&turn, kept)) {
                    kept.turn = Some(turn);
                }
            });
        }
        let Some(report) = callback.report else {
            if let Some(state) = callback.state {
                let now = cx.clock().unix_secs();
                self.mutate_remote_child(&lead.id, &machine, &child.thread_id, cx, |kept| {
                    kept.state = state;
                    kept.updated_at = now;
                });
                self.subagent_changed(&lead.id, cx);
            }
            if !callback.text.is_empty() {
                self.deliver_orchestrate_callback_to_parent(&lead.id, text, cx);
            }
            if let Some(key) = heard_key {
                self.mutate_remote_child(&lead.id, &machine, &child.thread_id, cx, |kept| {
                    kept.heard.push(key);
                });
            }
            return Ok(MachineResponse::Done);
        };
        if child.report_taken.as_deref() == Some(report.as_str()) {
            self.mutate_remote_child(&lead.id, &machine, &child.thread_id, cx, |kept| {
                kept.report_taken_unsent = true;
            });
            self.send_report_taken_to(Some(&machine), cx);
            return Ok(MachineResponse::Done);
        }
        let remote = Some((machine.clone(), report.clone()));
        let queued = self.resident(&lead.id).is_some_and(|session| {
            session
                .queue
                .iter()
                .flat_map(|message| &message.reports)
                .chain(
                    session
                        .pending_steers
                        .iter()
                        .flat_map(|steer| &steer.reports),
                )
                .any(|handover| {
                    handover.child == callback.from_thread_id
                        && handover
                            .remote
                            .as_ref()
                            .is_some_and(|(_, queued)| *queued == report)
                })
        });
        if queued {
            return Ok(MachineResponse::Done);
        }
        let now = cx.clock().unix_secs();
        self.mutate_remote_child(&lead.id, &machine, &child.thread_id, cx, |kept| {
            if let Some(state) = callback.state {
                kept.state = state;
            }
            kept.title = callback.from_title.clone();
            kept.updated_at = now;
        });
        self.deliver_callback(
            &lead.id,
            text.clone(),
            Some(ReportHandover {
                child: callback.from_thread_id,
                text,
                remote,
            }),
            cx,
        );
        Ok(MachineResponse::Done)
    }

    fn report_taken_by_lead(
        &mut self,
        peer: &MachinePeer,
        child_id: &str,
        report: Option<String>,
        cx: &mut HostCx,
    ) -> Replied {
        if let Some(moved) = self.moved_from_here(child_id) {
            return moved;
        }
        let owed = report
            .clone()
            .or_else(|| self.report_sent_first(child_id))
            .map(|report| super::leads::report_key(child_id, &report))
            .filter(|key| {
                self.machine_work
                    .owed
                    .get(key)
                    .is_some_and(|owed| owed.machine == peer.id)
            });
        if let Some(owed) = owed {
            self.report_acknowledged(child_id, report);
            self.machine_work.queued_there.remove(&owed);
            self.forget_owed(&owed, cx);
            return Ok(MachineResponse::Done);
        }
        let Some(mut child) = self
            .find_meta(child_id)
            .filter(|meta| meta.remote_parent.is_some())
        else {
            return ended("no thread here was started by a thread on that machine");
        };
        if child
            .remote_parent
            .as_ref()
            .is_some_and(|parent| parent.machine != peer.id)
        {
            return Err(ProtocolError::new(
                RETRY_LATER,
                "that thread's lead lives on another machine here; send it again later",
            ));
        }
        let taken = self.report_acknowledged(child_id, report);
        let Some(report) = child
            .expectation
            .as_ref()
            .and_then(|expectation| expectation.undelivered_id.clone())
            .filter(|report| taken.as_ref() == Some(report))
        else {
            return Ok(MachineResponse::Done);
        };
        if let Some(expectation) = child.expectation.as_mut() {
            expectation.undelivered = None;
            expectation.undelivered_id = None;
        }
        child.updated_at = cx.clock().unix_secs();
        self.store_meta(child, cx);
        self.machine_work
            .queued_there
            .remove(&super::leads::report_key(child_id, &report));
        Ok(MachineResponse::Done)
    }

    fn turn_holds(&self, thread: &str, turn: &Option<TurnRef>) -> bool {
        let (index, started_at) = turn
            .as_ref()
            .map_or((0, None), |turn| (turn.index, turn.started_at));
        match self.latest_turn(thread) {
            None => index == 0,
            Some(latest) => {
                latest.index == index && started_at.is_none_or(|at| latest.started_at == Some(at))
            }
        }
    }

    fn lead_of(
        &self,
        peer: &MachinePeer,
        thread: &str,
        lead: &str,
    ) -> Result<(SessionMeta, RemoteParent), Replied> {
        if let Some(moved) = self.moved_from_here(thread) {
            return Err(moved);
        }
        let Some(child) = self.find_meta(thread) else {
            return Err(ended("that thread is no longer here"));
        };
        let Some(parent) = child
            .remote_parent
            .clone()
            .filter(|parent| parent.thread_id == lead)
        else {
            return Err(ended("that thread is not a subagent of yours"));
        };
        if parent.machine != peer.id {
            return Err(Err(ProtocolError::new(
                RETRY_LATER,
                "that thread is the subagent of a thread on another machine",
            )));
        }
        Ok((child, parent))
    }

    fn child_op_once_loaded(
        &mut self,
        peer: MachinePeer,
        id: String,
        thread: String,
        lead: String,
        op: OwedOp,
        cx: &mut HostCx,
    ) -> HostTask<Replied> {
        let key = format!("{}:{id}", peer.id);
        if let Some(done) = self.machine_work.child_ops.get(&key) {
            return cx.ready(done.clone());
        }
        let child = match self.lead_of(&peer, &thread, &lead) {
            Ok((child, _)) => child,
            Err(replied) => return cx.ready(replied),
        };
        if self.resident(&thread).is_none() {
            self.load_background_session(child, cx);
        }
        let Some(loaded) = self.timeline_settled(&thread) else {
            let answer = self.child_op(&peer, &key, &thread, &lead, op, &mut agent_cx(cx));
            return cx.ready(answer);
        };
        let host_cx = cx.clone();
        cx.spawn_background(async move {
            let _ = loaded.recv().await;
            host_cx
                .enqueue_and_wait(move |state, cx| {
                    state.child_op(&peer, &key, &thread, &lead, op, &mut agent_cx(cx))
                })
                .await
                .unwrap_or_else(|()| {
                    Err(ProtocolError::new(
                        RETRY_LATER,
                        "this machine stopped before it took that",
                    ))
                })
        })
    }

    fn child_op(
        &mut self,
        peer: &MachinePeer,
        key: &str,
        thread: &str,
        lead: &str,
        op: OwedOp,
        cx: &mut HostCx,
    ) -> Replied {
        if let Some(done) = self.machine_work.child_ops.get(key) {
            return done.clone();
        }
        let (child, parent) = match self.lead_of(peer, thread, lead) {
            Ok(found) => found,
            Err(replied) => return replied,
        };
        if self.resident(thread).is_none() || self.timeline_loads.contains_key(thread) {
            return Err(ProtocolError::new(
                RETRY_LATER,
                "that thread's history is still loading; send it again later",
            ));
        }
        let answer = self.apply_child_op(peer, &child, &parent, lead, op, cx);
        if answer
            .as_ref()
            .is_ok_and(|done| matches!(done, MachineResponse::Done | MachineResponse::Lapsed))
            || answer.as_ref().is_err_and(|error| error.code == REFUSED)
        {
            self.machine_work
                .child_ops
                .insert(key.to_owned(), answer.clone());
        }
        answer
    }

    fn apply_child_op(
        &mut self,
        peer: &MachinePeer,
        child: &SessionMeta,
        parent: &RemoteParent,
        lead: &str,
        op: OwedOp,
        cx: &mut HostCx,
    ) -> Replied {
        let thread = child.id.as_str();
        let caller = Caller {
            thread_id: lead.to_owned(),
            project_id: None,
            space: None,
            reach: self.reach_of_peer(peer),
            machine: Some(RemoteCaller {
                peer: MachinePeer {
                    id: parent.machine.clone(),
                    name: peer.name.clone(),
                    group: peer.group.clone(),
                },
                title: parent.title.clone(),
                attachments: Vec::new(),
            }),
        };
        let lapsed = Ok(MachineResponse::Lapsed);
        let refused = |error: String| ProtocolError::new(REFUSED, error);
        let bound = |state: &Self, turn: &Option<TurnRef>| state.turn_holds(thread, turn);
        match op {
            OwedOp::Interrupt { turn } => {
                let running = self
                    .resident(thread)
                    .is_some_and(|session| session.turn_in_flight || session.timeline.turn_running);
                if !running || !bound(self, &turn) {
                    return lapsed;
                }
                self.interrupt(thread, false, cx)?;
                self.audit(&caller, thread, action::INTERRUPT, None, cx);
            }
            OwedOp::Cancel { turn } => {
                if child.cancelled_at.is_some() || !bound(self, &turn) {
                    return lapsed;
                }
                self.cancel_child(thread, cx);
                self.audit(&caller, thread, action::CANCEL, None, cx);
            }
            OwedOp::Settle { turn } => {
                if child.is_settled() || !bound(self, &turn) {
                    return lapsed;
                }
                if self.settle_session(thread, cx).is_none() {
                    return lapsed;
                }
                self.audit(&caller, thread, action::SETTLE, None, cx);
            }
            OwedOp::Answer { approval, args } => {
                if args["thread_id"].as_str() != Some(thread) {
                    return Err(refused(format!(
                        "that answer names another thread than {thread}"
                    )));
                }
                let answered = if approval {
                    let params: RespondApprovalParams =
                        serde_json::from_value(args).map_err(|e| refused(e.to_string()))?;
                    let pending = params.approval_id.as_ref().is_some_and(|id| {
                        self.approval_requests(thread)
                            .iter()
                            .any(|request| request.id == *id)
                    });
                    if !pending {
                        return lapsed;
                    }
                    self.op_respond_approval(&caller, params, cx)
                } else {
                    let params: RespondInputParams =
                        serde_json::from_value(args).map_err(|e| refused(e.to_string()))?;
                    let pending = self
                        .resident(thread)
                        .and_then(|session| session.timeline.pending_user_input.as_ref())
                        .is_some_and(|pending| {
                            params.question_id.as_ref() == Some(&pending.request_id)
                        });
                    if !pending {
                        return lapsed;
                    }
                    self.op_respond_input(&caller, params, cx)
                };
                answered.map_err(refused)?;
            }
        }
        Ok(MachineResponse::Done)
    }
}
