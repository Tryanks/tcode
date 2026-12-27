use control_mcp::ControlOp;
use control_mcp::params::RunOp;
use tcode_core::control::ControlScope;
use tcode_protocol::{MachineCaller, MachineResponse};

use super::MachinePeer;
use crate::app::control::{Answer, Caller, RemoteCaller};
use crate::app::*;

fn refused(message: impl Into<String>) -> ProtocolError {
    ProtocolError::new("refused", message)
}

fn failed(message: String) -> ProtocolError {
    ProtocolError::new("control_failed", message)
}

pub(super) fn agent_cx(cx: &HostCx) -> HostCx {
    let mut cx = cx.clone();
    cx.principal = tcode_protocol::Principal::Full;
    cx.origin = Some(MessageOrigin::Agent);
    cx.author = None;
    cx.space = None;
    cx
}

impl AppState {
    pub(super) fn machine_control(
        &mut self,
        peer: &MachinePeer,
        caller: MachineCaller,
        tool: String,
        args: serde_json::Value,
        cx: &mut HostCx,
    ) -> HostTask<Result<MachineResponse, ProtocolError>> {
        let answer = (|| {
            if !self.settings.control.enabled {
                return Err(refused(
                    "tcode_control is turned off in Settings → Control on this machine",
                ));
            }
            let op = ControlOp::parse(&tool, args).map_err(failed)?;
            let caller = Caller {
                thread_id: caller.thread_id,
                project_id: None,
                space: None,
                machine: Some(RemoteCaller {
                    peer: peer.clone(),
                    title: caller.title,
                }),
            };
            let op = self.machine_may_ask(&caller, op)?;
            self.authorize_control(&caller, &op).map_err(failed)?;
            Ok(self.dispatch_control_op(&caller, op, &mut agent_cx(cx)))
        })();
        let answer = match answer {
            Ok(answer) => answer,
            Err(error) => return cx.ready(Err(error)),
        };
        cx.spawn_background(async move {
            let result = match answer {
                Answer::Now(result) => result,
                Answer::Later(task) => task.await,
            };
            result.map(MachineResponse::Control).map_err(failed)
        })
    }

    fn machine_may_ask(&self, caller: &Caller, op: ControlOp) -> Result<ControlOp, ProtocolError> {
        let name = op.tool_name();
        let not_for_machines = || {
            Err(refused(format!(
                "a thread on another machine may not ask for `{name}` here"
            )))
        };
        match op {
            ControlOp::ListThreads(mut params) => {
                params.scope.get_or_insert(ControlScope::Host);
                Ok(ControlOp::ListThreads(params))
            }
            op @ (ControlOp::ListProjects(_)
            | ControlOp::GetThread(_)
            | ControlOp::Outline(_)
            | ControlOp::Read(_)
            | ControlOp::SearchInItem(_)
            | ControlOp::ListProviders(_)
            | ControlOp::StartThread(_)
            | ControlOp::SendMessage(_)
            | ControlOp::NotifyWhen(_)
            | ControlOp::CancelNotify(_)
            | ControlOp::RespondInput(_)) => Ok(op),
            ControlOp::ControlThread(params) => {
                if let Some(change) = params.changes.iter().find(|change| {
                    !matches!(
                        change.op,
                        RunOp::Interrupt
                            | RunOp::Cancel
                            | RunOp::SteerQueued { .. }
                            | RunOp::DropQueued { .. }
                    )
                }) {
                    return Err(refused(format!(
                        "a thread on another machine may only interrupt, cancel, steer a queued \
                         message or drop one here; not {}",
                        serde_json::to_value(&change.op)
                            .ok()
                            .and_then(|op| match op {
                                serde_json::Value::String(name) => Some(name),
                                serde_json::Value::Object(map) => map.keys().next().cloned(),
                                _ => None,
                            })
                            .unwrap_or_default()
                    )));
                }
                Ok(ControlOp::ControlThread(params))
            }
            ControlOp::RespondApproval(params) => {
                if !self
                    .find_meta(&params.thread_id)
                    .is_some_and(|meta| self.own_subagent(caller, &meta))
                {
                    return Err(refused(format!(
                        "thread {} is not a subagent your thread started on this machine; its \
                         approvals are the user's",
                        params.thread_id
                    )));
                }
                Ok(ControlOp::RespondApproval(params))
            }
            ControlOp::UpdateThreads(params) => {
                let own = params.changes.iter().all(|change| {
                    matches!(change.op, control_mcp::ThreadOp::Settle)
                        && self
                            .find_meta(&change.thread_id)
                            .is_some_and(|meta| self.own_subagent(caller, &meta))
                });
                if !own {
                    return not_for_machines();
                }
                Ok(ControlOp::UpdateThreads(params))
            }
            ControlOp::HandOver(_)
            | ControlOp::Search(_)
            | ControlOp::FileHistory(_)
            | ControlOp::GetGit(_)
            | ControlOp::GetPullRequest(_)
            | ControlOp::GetSettings(_)
            | ControlOp::ReviewCandidates(_)
            | ControlOp::SettleSelf(_)
            | ControlOp::SetTitle(_)
            | ControlOp::PullRequest(_)
            | ControlOp::Git(_)
            | ControlOp::CreateProject(_)
            | ControlOp::MoveThread(_)
            | ControlOp::ReportResult(_)
            | ControlOp::DeleteThreads(_)
            | ControlOp::Rewind(_)
            | ControlOp::PatchSettings(_)
            | ControlOp::SetModelGuide(_)
            | ControlOp::ListMachines(_)
            | ControlOp::StartThreadOnMachine(_) => not_for_machines(),
        }
    }
}
