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
    pub icon: Option<String>,
    pub group: String,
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
        reach: Option<Vec<String>>,
        reply: async_channel::Sender<Result<MachineResponse, ProtocolError>>,
    },
    Machines {
        probe: bool,
        reach: Option<Vec<String>>,
        reply: async_channel::Sender<Result<Vec<MachineInfo>, ProtocolError>>,
    },
    Update {
        machine: String,
        request: UpdateRequest,
        reply: async_channel::Sender<Result<UpdateReply, ProtocolError>>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupStanding {
    pub id: String,
    pub roles: MachineRoles,
    pub machines: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachineStanding {
    pub roles: MachineRoles,
    pub groups: Vec<GroupStanding>,
}

impl MachineStanding {
    pub fn grouped(&self) -> bool {
        !self.groups.is_empty()
    }

    pub fn roles_in(&self, group: Option<&str>, machine: &str) -> MachineRoles {
        self.groups
            .iter()
            .filter(|standing| group.is_none_or(|group| standing.id == group))
            .filter(|standing| standing.machines.iter().any(|member| member == machine))
            .map(|standing| standing.roles)
            .reduce(MachineRoles::most_open)
            .unwrap_or_default()
    }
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
        held.1
            .retain(|watcher| watcher.try_send(standing.clone()).is_ok());
        held.0 = standing;
    }

    pub fn standing(&self) -> MachineStanding {
        self.standing.lock().unwrap().0.clone()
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
        reach: Option<Vec<String>>,
    ) -> impl Future<Output = Result<MachineResponse, ProtocolError>> + Send + 'static {
        let (reply, answer) = async_channel::bounded(1);
        let sent = self.send(MachineCall::Request {
            machine: machine.to_owned(),
            request: Box::new(request),
            reach,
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
        reach: Option<Vec<String>>,
    ) -> impl Future<Output = Result<Vec<MachineInfo>, ProtocolError>> + Send + 'static {
        let (reply, answer) = async_channel::bounded(1);
        let sent = self.send(MachineCall::Machines {
            probe,
            reach,
            reply,
        });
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
            groups: Vec::new(),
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

    #[test]
    fn a_machine_is_held_to_the_groups_it_shares() {
        let group = |id: &str, inbound, machine: &str| GroupStanding {
            id: id.into(),
            roles: MachineRoles {
                inbound,
                ..MachineRoles::default()
            },
            machines: vec![machine.into(), "both".into()],
        };
        let standing = MachineStanding {
            roles: MachineRoles::fresh(),
            groups: vec![
                group("home", Inbound::ReadOnly, "desk"),
                group("work", Inbound::All, "nas"),
            ],
        };
        let inbound = |group, machine| standing.roles_in(group, machine).inbound;
        assert_eq!(inbound(Some("home"), "both"), Inbound::ReadOnly);
        assert_eq!(inbound(None, "both"), Inbound::All);
        assert_eq!(inbound(Some("home"), "nas"), Inbound::Off);
        assert_eq!(inbound(None, "stranger"), Inbound::Off);
    }
}
