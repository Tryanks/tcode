use std::sync::{Arc, Mutex};

use tcode_protocol::{
    BuildVersion, Hidden, Inbound, MachineRequest, MachineResponse, MachineRoles, ProtocolError,
    UpdateReply, UpdateRequest,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineInfo {
    pub id: String,
    pub name: String,
    pub label: Option<String>,
    pub this_machine: bool,
    pub accepts_threads: Option<bool>,
    pub accepts_projects: Option<bool>,
    pub accepts_updates: Option<bool>,
    pub version: Option<BuildVersion>,
    pub inbound: Option<Inbound>,
    pub hidden: Option<Hidden>,
    pub reachable: Option<bool>,
    pub protocol_ok: Option<bool>,
    pub relayed: Option<bool>,
}

impl MachineInfo {
    pub fn title(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }
}

pub enum MachineCall {
    Request {
        machine: String,
        request: Box<MachineRequest>,
        reply: async_channel::Sender<Result<MachineResponse, ProtocolError>>,
    },
    Machines {
        probe: bool,
        reply: async_channel::Sender<Result<Vec<MachineInfo>, ProtocolError>>,
    },
    Update {
        machine: String,
        request: UpdateRequest,
        reply: async_channel::Sender<Result<UpdateReply, ProtocolError>>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MachineStanding {
    pub roles: MachineRoles,
    pub grouped: bool,
}

#[derive(Clone, Default)]
pub struct MachineLink {
    serving: Arc<Mutex<Option<async_channel::Sender<MachineCall>>>>,
    served: Arc<Mutex<Vec<async_channel::Sender<()>>>>,
    standing: Arc<Mutex<(MachineStanding, Vec<async_channel::Sender<MachineStanding>>)>>,
}

impl MachineLink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn serve(&self) -> async_channel::Receiver<MachineCall> {
        let (sender, receiver) = async_channel::unbounded();
        *self.serving.lock().unwrap() = Some(sender);
        self.served
            .lock()
            .unwrap()
            .retain(|served| served.try_send(()).is_ok() || !served.is_closed());
        receiver
    }

    pub fn serves(&self) -> async_channel::Receiver<()> {
        let (sender, receiver) = async_channel::unbounded();
        let mut served = self.served.lock().unwrap();
        if self
            .serving
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|serving| !serving.is_closed())
        {
            let _ = sender.try_send(());
        }
        served.push(sender);
        receiver
    }

    pub fn set_standing(&self, standing: MachineStanding) {
        let mut held = self.standing.lock().unwrap();
        if held.0 == standing {
            return;
        }
        held.0 = standing;
        held.1.retain(|watcher| watcher.try_send(standing).is_ok());
    }

    pub fn standing(&self) -> MachineStanding {
        self.standing.lock().unwrap().0
    }

    pub fn standing_changes(&self) -> async_channel::Receiver<MachineStanding> {
        let (sender, receiver) = async_channel::unbounded();
        self.standing.lock().unwrap().1.push(sender);
        receiver
    }

    pub fn call(
        &self,
        machine: &str,
        request: MachineRequest,
    ) -> impl Future<Output = Result<MachineResponse, ProtocolError>> + Send + 'static {
        let (reply, answer) = async_channel::bounded(1);
        let sent = self.send(MachineCall::Request {
            machine: machine.to_owned(),
            request: Box::new(request),
            reply,
        });
        async move {
            sent?;
            answer.recv().await.unwrap_or_else(|_| Err(stopped()))
        }
    }

    pub fn update(
        &self,
        machine: &str,
        request: UpdateRequest,
    ) -> impl Future<Output = Result<UpdateReply, ProtocolError>> + Send + 'static {
        let (reply, answer) = async_channel::bounded(1);
        let sent = self.send(MachineCall::Update {
            machine: machine.to_owned(),
            request,
            reply,
        });
        async move {
            sent?;
            answer.recv().await.unwrap_or_else(|_| Err(stopped()))
        }
    }

    pub fn machines(
        &self,
        probe: bool,
    ) -> impl Future<Output = Result<Vec<MachineInfo>, ProtocolError>> + Send + 'static {
        let (reply, answer) = async_channel::bounded(1);
        let sent = self.send(MachineCall::Machines { probe, reply });
        async move {
            sent?;
            answer.recv().await.unwrap_or_else(|_| Err(stopped()))
        }
    }

    fn send(&self, call: MachineCall) -> Result<(), ProtocolError> {
        let serving = self.serving.lock().unwrap().clone();
        match serving {
            Some(serving) => serving.try_send(call).map_err(|_| stopped()),
            None => Err(stopped()),
        }
    }
}

pub const NO_GROUP: &str = "no_group";
pub const MACHINE_UNREACHABLE: &str = "machine_unreachable";
pub const NOT_MEMBER: &str = "not_member";
pub const MACHINE_REMOVED: &str = "machine_removed";
pub const PROTOCOL_MISMATCH: &str = "protocol_mismatch";
pub const MACHINE_REFUSES: &str = "machine_refuses";
pub const RELATION_ENDED: &str = "relation_ended";
pub const RETRY_LATER: &str = "retry_later";

fn stopped() -> ProtocolError {
    ProtocolError::new(NO_GROUP, "this machine is not hosting a machine group")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_role_change_reaches_a_listener_that_wakes_after_it_was_undone() {
        let link = MachineLink::new();
        let taking = |inbound| MachineStanding {
            roles: MachineRoles {
                inbound,
                ..MachineRoles::default()
            },
            grouped: true,
        };
        link.set_standing(taking(Inbound::All));
        let changes = link.standing_changes();
        link.set_standing(taking(Inbound::Off));
        link.set_standing(taking(Inbound::All));
        let seen: Vec<Inbound> = std::iter::from_fn(|| changes.try_recv().ok())
            .map(|standing| standing.roles.inbound)
            .collect();
        assert_eq!(seen, [Inbound::Off, Inbound::All]);
    }
}
