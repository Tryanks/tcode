mod arrivals;
mod leads;
#[cfg(test)]
mod move_tests;
pub(crate) mod moves;
mod owed;
#[cfg(test)]
mod real_group;
mod remote;
mod replies;
#[cfg(test)]
mod tests;
mod threads;

use tcode_client::machines::{MACHINE_REMOVED, MACHINE_UNREACHABLE, MachineLink, NO_GROUP};
use tcode_core::control::{Owed, RemoteChild, RemoteChildState};
use tcode_protocol::{MachineRequest, MachineResponse};

use std::collections::BTreeMap;

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MachinePeer {
    pub id: String,
    pub name: String,
    pub group: Option<String>,
}

const SEND_AGAIN_EVERY: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub(crate) struct MachineWork {
    in_flight: HashMap<String, bool>,
    queued_there: HashSet<String>,
    unwritten: HashSet<String>,
    reports_sent: HashMap<String, Vec<String>>,
    interrupted_there: HashSet<String>,
    owed: BTreeMap<String, Owed>,
    owed_loaded: bool,
    child_ops: HashMap<String, Result<MachineResponse, ProtocolError>>,
    unreached: HashSet<String>,
    older: HashSet<String>,
    this_machine: Option<String>,
    check: Option<HostTask<()>>,
    watching: bool,
}

pub(crate) fn running_remote_children(lead: &SessionMeta) -> impl Iterator<Item = &RemoteChild> {
    lead.remote_children.iter().filter(|child| {
        child.subagent
            && matches!(
                child.state,
                RemoteChildState::Running | RemoteChildState::Interrupted
            )
    })
}

impl AppState {
    pub(crate) fn attach_machine_link(&mut self, link: Option<MachineLink>) {
        self.machine_link = link;
    }

    pub(crate) fn machine_link(&self) -> Result<&MachineLink, ProtocolError> {
        self.machine_link.as_ref().ok_or_else(|| {
            ProtocolError::new(
                NO_GROUP,
                "this machine has no way to the machines of a group",
            )
        })
    }

    pub(crate) fn handle_machine_request(
        &mut self,
        peer: &MachinePeer,
        request: MachineRequest,
        cx: &mut HostCx,
    ) -> HostTask<Result<MachineResponse, ProtocolError>> {
        let pinged = matches!(request, MachineRequest::Ping);
        if pinged {
            self.forget_reports_queued_on(&peer.id);
        }
        let back = self.machine_work.unreached.remove(&peer.id);
        if (pinged || back) && !self.this_machine_is(peer) {
            self.send_machine_work(Some(&peer.id), false, cx);
        }
        match request {
            MachineRequest::Ping => cx.spawn_background(async { Ok(MachineResponse::Pong) }),
            MachineRequest::Control { caller, tool, args } => {
                self.machine_control(peer, caller, tool, args, cx)
            }
            request @ (MachineRequest::Callback { .. }
            | MachineRequest::ReportTaken { .. }
            | MachineRequest::ChildOp { .. }
            | MachineRequest::Moved { .. }) => self.machine_reply(peer, request, cx),
            request @ (MachineRequest::MovePreflight { .. }
            | MachineRequest::MoveBegin { .. }
            | MachineRequest::MoveChunk { .. }
            | MachineRequest::MoveCommit { .. }
            | MachineRequest::MoveAbort { .. }
            | MachineRequest::MoveStatus { .. }) => self.machine_move(peer, request, cx),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn call_machine(
        &mut self,
        machine: &str,
        reach: Option<Vec<String>>,
        key: Option<String>,
        request: MachineRequest,
        contact: bool,
        cx: &mut HostCx,
        done: impl FnOnce(&mut AppState, Result<MachineResponse, ProtocolError>, &mut HostCx)
        + Send
        + 'static,
    ) {
        let link = match self.machine_link() {
            Ok(link) => link.clone(),
            Err(error) => return done(self, Err(error), cx),
        };
        if let Some(key) = &key {
            if let Some(again) = self.machine_work.in_flight.get_mut(key) {
                *again = true;
                return;
            }
            self.machine_work.in_flight.insert(key.clone(), false);
        }
        let host_cx = cx.clone();
        let machine = machine.to_owned();
        let call = if self.machine_work.this_machine.as_deref() == Some(machine.as_str()) {
            let peer = MachinePeer {
                id: machine.clone(),
                name: String::new(),
                group: None,
            };
            Ok(self.handle_machine_request(&peer, request, cx))
        } else {
            Err(request)
        };
        HostCx::spawn_detached(cx, async move {
            let answer = match call {
                Ok(here) => here.await,
                Err(request) => link.call(&machine, request, reach).await,
            };
            host_cx.enqueue(move |state, cx| {
                let again = key
                    .and_then(|key| state.machine_work.in_flight.remove(&key))
                    .unwrap_or(false);
                let reached = answer.is_ok();
                let removed = answer
                    .as_ref()
                    .is_err_and(|error| error.code == MACHINE_REMOVED);
                if answer
                    .as_ref()
                    .is_err_and(|error| error.code == MACHINE_UNREACHABLE)
                {
                    state.machine_work.unreached.insert(machine.clone());
                } else {
                    state.machine_work.unreached.remove(&machine);
                }
                done(state, answer, cx);
                state.machine_answered(&machine, reached, removed, contact, cx);
                if again && !removed {
                    state.send_machine_work(Some(&machine), false, cx);
                }
            });
        });
    }

    pub(crate) fn machine_answered(
        &mut self,
        machine: &str,
        reached: bool,
        removed: bool,
        contact: bool,
        cx: &mut HostCx,
    ) {
        if removed {
            self.machine_left(machine, cx);
        } else if reached && contact {
            self.send_machine_work(Some(machine), false, cx);
        }
    }

    pub(crate) fn start_machine_work(&mut self, cx: &mut HostCx) {
        let Ok(link) = self.machine_link().cloned() else {
            return;
        };
        self.load_owed(cx);
        if std::mem::replace(&mut self.machine_work.watching, true) {
            return;
        }
        let serves = link.serves();
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            while serves.recv().await.is_ok() {
                host_cx.enqueue(|state, cx| state.send_machine_work(None, true, cx));
            }
        });
        self.arm_machine_check(cx);
    }

    fn arm_machine_check(&mut self, cx: &mut HostCx) {
        let due = cx.clock().timer(SEND_AGAIN_EVERY);
        let host_cx = cx.clone();
        self.machine_work.check = Some(cx.spawn_background(async move {
            due.await;
            host_cx.enqueue(|state, cx| {
                state.send_machine_work(None, true, cx);
                state.arm_machine_check(cx);
            });
        }));
    }

    pub(crate) fn send_machine_work(
        &mut self,
        machine: Option<&str>,
        again: bool,
        cx: &mut HostCx,
    ) {
        if self.machine_link().is_err() {
            return;
        }
        if again {
            self.machine_work.queued_there.clear();
            self.learn_this_machine(cx);
            self.ping_working_machines(machine, cx);
        }
        self.send_owed_to(machine, cx);
        self.send_report_taken_to(machine, cx);
        self.send_reports_to_leads(machine, cx);
        self.send_interruptions_to_leads(machine, cx);
    }

    fn learn_this_machine(&mut self, cx: &mut HostCx) {
        if self.machine_work.this_machine.is_some() {
            return;
        }
        let Ok(link) = self.machine_link() else {
            return;
        };
        let machines = link.machines(false, None);
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let Ok(machines) = machines.await else {
                return;
            };
            if let Some(this) = machines.into_iter().find(|info| info.this_machine) {
                host_cx.enqueue(move |state, cx| {
                    if state.machine_work.this_machine.is_none() {
                        state.machine_work.this_machine = Some(this.id.clone());
                        state.send_machine_work(Some(&this.id), false, cx);
                    }
                });
            }
        });
    }

    fn ping_working_machines(&mut self, only: Option<&str>, cx: &mut HostCx) {
        let machines: BTreeSet<String> = self
            .sessions
            .iter()
            .filter(|meta| meta.archived_at.is_none())
            .flat_map(|meta| {
                meta.remote_children
                    .iter()
                    .filter(|child| {
                        child.subagent
                            && !matches!(
                                child.state,
                                RemoteChildState::Cancelled
                                    | RemoteChildState::Settled
                                    | RemoteChildState::MachineLeft
                            )
                    })
                    .map(|child| child.machine.clone())
                    .chain(
                        meta.remote_parent
                            .iter()
                            .map(|parent| parent.machine.clone()),
                    )
            })
            .filter(|machine| only.is_none_or(|only| only == machine))
            .filter(|machine| self.machine_work.this_machine.as_ref() != Some(machine))
            .collect();
        for machine in machines {
            self.call_machine(
                &machine.clone(),
                None,
                Some(format!("ping:{machine}")),
                MachineRequest::Ping,
                false,
                cx,
                |_, _, _| {},
            );
        }
    }

    fn forget_reports_queued_on(&mut self, machine: &str) {
        let children: Vec<String> = self
            .sessions
            .iter()
            .filter(|meta| {
                meta.remote_parent
                    .as_ref()
                    .is_some_and(|parent| parent.machine == machine)
            })
            .map(|meta| format!("report:{}:", meta.id))
            .chain(
                self.machine_work
                    .owed
                    .values()
                    .filter(|owed| owed.machine == machine)
                    .map(|owed| owed.id.clone()),
            )
            .collect();
        self.machine_work
            .queued_there
            .retain(|key| !children.iter().any(|child| key.starts_with(child)));
    }

    fn machine_left(&mut self, machine: &str, cx: &mut HostCx) {
        let now = cx.clock().unix_secs();
        let leads: Vec<String> = self
            .sessions
            .iter()
            .filter(|meta| {
                meta.remote_children.iter().any(|child| {
                    child.machine == machine && child.state != RemoteChildState::MachineLeft
                }) || meta
                    .remote_dispatches
                    .iter()
                    .any(|dispatch| dispatch.machine == machine)
            })
            .map(|meta| meta.id.clone())
            .collect();
        for lead in leads {
            self.change_meta(&lead, cx, |meta| {
                meta.remote_dispatches
                    .retain(|dispatch| dispatch.machine != machine);
                for child in &mut meta.remote_children {
                    if child.machine == machine {
                        child.state = RemoteChildState::MachineLeft;
                        child.pending = None;
                        child.report_taken_unsent = false;
                        child.updated_at = now;
                    }
                }
            });
            self.subagent_changed(&lead, cx);
        }
        let children: Vec<String> = self
            .sessions
            .iter()
            .filter(|meta| {
                meta.remote_parent
                    .as_ref()
                    .is_some_and(|parent| parent.machine == machine)
            })
            .map(|meta| meta.id.clone())
            .collect();
        for child in children {
            self.change_meta(&child, cx, |meta| {
                meta.remote_parent = None;
                meta.expectation = None;
            });
        }
        let watched: Vec<String> = self
            .sessions
            .iter()
            .filter(|meta| {
                meta.remote_watches
                    .iter()
                    .any(|watch| watch.machine == machine)
                    || meta
                        .control_watches
                        .iter()
                        .any(|watch| watch.machine.as_deref() == Some(machine))
            })
            .map(|meta| meta.id.clone())
            .collect();
        for thread in watched {
            self.change_meta(&thread, cx, |meta| {
                meta.remote_watches.retain(|watch| watch.machine != machine);
                meta.control_watches
                    .retain(|watch| watch.machine.as_deref() != Some(machine));
            });
        }
        let owed: Vec<String> = self
            .machine_work
            .owed
            .values()
            .filter(|owed| owed.machine == machine)
            .map(|owed| owed.id.clone())
            .collect();
        for id in owed {
            self.forget_owed(&id, cx);
        }
        self.refresh_control_access();
    }
}
