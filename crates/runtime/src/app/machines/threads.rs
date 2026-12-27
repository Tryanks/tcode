use control_mcp::ControlOp;
use tcode_protocol::{MachineCaller, MachineRequest, MachineResponse};

use super::MachinePeer;
use crate::app::control::{Answer, Caller, RemoteCaller};
use crate::app::*;

fn failed(message: String) -> ProtocolError {
    ProtocolError::new("control_failed", message)
}

fn agent_cx(cx: &HostCx) -> HostCx {
    let mut cx = cx.clone();
    cx.principal = tcode_protocol::Principal::Full;
    cx.origin = Some(MessageOrigin::Agent);
    cx.author = None;
    cx.space = None;
    cx
}

pub(super) const SENT_ATTACHMENTS: &str = "sent_attachments";

impl AppState {
    pub(super) fn machine_control(
        &mut self,
        peer: &MachinePeer,
        caller: MachineCaller,
        tool: String,
        mut args: serde_json::Value,
        cx: &mut HostCx,
    ) -> HostTask<Result<MachineResponse, ProtocolError>> {
        let answer = (|| {
            let attachments = match args
                .as_object_mut()
                .and_then(|args| args.remove(SENT_ATTACHMENTS))
            {
                Some(sent) => serde_json::from_value::<Vec<Attachment>>(sent)
                    .map_err(|error| failed(format!("invalid attachments: {error}")))?,
                None => Vec::new(),
            };
            let op = ControlOp::parse(&tool, args).map_err(failed)?;
            if let Some(refusal) = self.inbound_refusal(&peer.id, &op) {
                return Err(refusal);
            }
            let caller = Caller {
                thread_id: caller.thread_id,
                project_id: None,
                space: None,
                machine: Some(RemoteCaller {
                    peer: peer.clone(),
                    title: caller.title,
                    attachments,
                }),
            };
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

    pub(super) fn machine_reply(
        &mut self,
        peer: &MachinePeer,
        request: MachineRequest,
        cx: &mut HostCx,
    ) -> HostTask<Result<MachineResponse, ProtocolError>> {
        let host_cx = cx;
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
            } => self.receive_callback(
                peer,
                super::remote::Callback {
                    thread_id,
                    from_thread_id,
                    from_title,
                    text,
                    report,
                    state,
                    watch,
                },
                cx,
            ),
            MachineRequest::ReportTaken { child_thread_id } => {
                self.report_taken_by_lead(peer, &child_thread_id, cx)
            }
            other => Err(ProtocolError::out_of_scope(format!(
                "{:?} is not a reply",
                other.kind()
            ))),
        };
        host_cx.ready(answer)
    }

    fn report_taken_by_lead(
        &mut self,
        peer: &MachinePeer,
        child_id: &str,
        cx: &mut HostCx,
    ) -> Result<MachineResponse, ProtocolError> {
        let Some(mut child) = self.find_meta(child_id).filter(|meta| {
            meta.remote_parent
                .as_ref()
                .is_some_and(|parent| parent.machine == peer.id)
        }) else {
            return Err(ProtocolError::out_of_scope(
                "no thread here was started by a thread on that machine",
            ));
        };
        let sent = self.machine_work.reports_sent.get(child_id).cloned();
        let Some(report) = child
            .expectation
            .as_ref()
            .and_then(|expectation| expectation.undelivered_id.clone())
            .filter(|report| sent.as_ref() == Some(report))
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
}
