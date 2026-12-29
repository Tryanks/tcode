use control_mcp::ControlOp;
use tcode_protocol::{MachineCaller, MachineResponse};

use super::MachinePeer;
use crate::app::control::{Answer, Caller, RemoteCaller};
use crate::app::*;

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
            if args["attachments"]
                .as_array()
                .is_some_and(|paths| !paths.is_empty())
            {
                return Err(failed(
                    "attachments from another machine arrive as their bytes, not as paths here"
                        .to_owned(),
                ));
            }
            let mut op = ControlOp::parse(&tool, args).map_err(failed)?;
            self.name_moved_projects(&mut op);
            if let Some(refusal) = self.inbound_refusal(peer, &op) {
                return Err(refusal);
            }
            let caller = Caller {
                thread_id: caller.thread_id,
                project_id: None,
                space: None,
                reach: self.reach_of_peer(peer),
                machine: Some(RemoteCaller {
                    peer: peer.clone(),
                    title: caller.title,
                    attachments,
                }),
            };
            self.authorize_control(&caller, &op).map_err(failed)?;
            let mut cx = agent_cx(cx);
            cx.reach = Some(caller.reach.clone());
            Ok(self.dispatch_control_op(&caller, op, &mut cx))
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
}
