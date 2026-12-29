use super::*;
use crate::app::UpdateAsker;
use crate::app::machines::MachinePeer;
use control_mcp::ThreadOp;
use control_mcp::params::RunOp;
use tcode_client::machines::{MACHINE_REFUSES, MachineStanding};
use tcode_protocol::{Inbound, MachineRoles};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    Query,
    Change,
    Create,
}

fn effect(op: &ControlOp) -> Option<Effect> {
    use ControlOp::*;
    match op {
        ListProjects(_) | ListThreads(_) | GetThread(_) | Outline(_) | Read(_)
        | SearchInItem(_) | Search(_) | FileHistory(_) | GetGit(_) | GetPullRequest(_)
        | GetSettings(_) | ReviewCandidates(_) | ListProviders(_) => Some(Effect::Query),
        SendMessage(_) | ControlThread(_) | UpdateThreads(_) | RespondInput(_)
        | RespondApproval(_) | Git(_) | PullRequest(_) | CreateProject(_) | MoveThread(_)
        | DeleteThreads(_) | Rewind(_) | PatchSettings(_) | NotifyWhen(_) | CancelNotify(_) => {
            Some(Effect::Change)
        }
        StartThread(_) => Some(Effect::Create),
        SettleSelf(_)
        | ReportResult(_)
        | SetTitle(_)
        | HandOver(_)
        | SetModelGuide(_)
        | ListMachines(_)
        | StartThreadOnMachine(_) => None,
    }
}

fn dispatched(op: &ControlOp) -> bool {
    use ControlOp::*;
    match op {
        GetGit(params) => params.thread_id.is_some(),
        ListProjects(_) | ListProviders(_) | StartThread(_) | ListThreads(_) | GetThread(_)
        | Outline(_) | Read(_) | SearchInItem(_) | Search(_) | FileHistory(_)
        | GetPullRequest(_) | SendMessage(_) | ControlThread(_) | UpdateThreads(_)
        | NotifyWhen(_) | CancelNotify(_) | RespondInput(_) | RespondApproval(_) => true,
        _ => false,
    }
}

fn run_effect(op: &RunOp) -> Effect {
    match op {
        RunOp::Fork | RunOp::ForkAt { .. } => Effect::Create,
        _ => Effect::Change,
    }
}

fn dispatched_run(op: &RunOp) -> bool {
    matches!(
        op,
        RunOp::Interrupt | RunOp::Cancel | RunOp::SteerQueued { .. } | RunOp::DropQueued { .. }
    )
}

fn refused(
    roles: MachineRoles,
    allows: impl FnOnce(Inbound) -> bool,
    what: &str,
) -> Option<String> {
    let reason = match roles.effective_inbound() {
        Inbound::All => return None,
        level if allows(level) => return None,
        Inbound::Off if roles.invisible => "this machine accepts nothing from the group that \
                                            request came through"
            .to_owned(),
        Inbound::Off => {
            "Inbound is off on this machine: it takes no requests from other machines' threads"
                .to_owned()
        }
        Inbound::ReadOnly => format!(
            "Inbound is read only on this machine: other machines' threads may read here, \
             not {what}"
        ),
        Inbound::Dispatch => format!(
            "Inbound is dispatch only on this machine: other machines' threads may list its \
             projects and models, start threads and reach the threads their machine started \
             here, not {what}"
        ),
    };
    Some(reason)
}

impl AppState {
    pub(in crate::app) fn standing(&self) -> MachineStanding {
        self.machine_link()
            .map(|link| link.standing())
            .unwrap_or_default()
    }

    fn roles_towards(&self, peer: &MachinePeer) -> MachineRoles {
        self.standing().roles_in(peer.group.as_deref(), &peer.id)
    }

    pub(in crate::app) fn inbound_refusal(
        &self,
        peer: &MachinePeer,
        op: &ControlOp,
    ) -> Option<ProtocolError> {
        let name = op.tool_name();
        let Some(effect) = effect(op) else {
            return Some(ProtocolError::new(
                "refused",
                format!("`{name}` acts on the calling thread itself; call it without machine"),
            ));
        };
        let allows = |level| match level {
            Inbound::ReadOnly => effect == Effect::Query,
            Inbound::Dispatch => dispatched(op),
            _ => false,
        };
        if let Some(reason) = refused(self.roles_towards(peer), allows, &format!("`{name}`")) {
            return Some(ProtocolError::new(MACHINE_REFUSES, reason));
        }
        if op.answers_per_target() {
            return None;
        }
        op.target_thread_ids().into_iter().find_map(|target| {
            let meta = self.find_meta(target)?;
            (!self.inbound_reaches(peer, &meta)).then(|| {
                ProtocolError::new(
                    MACHINE_REFUSES,
                    format!("thread {target}: {}", self.inbound_target_refusal(peer)),
                )
            })
        })
    }

    pub(in crate::app) fn inbound_reaches(&self, peer: &MachinePeer, target: &SessionMeta) -> bool {
        match self.roles_towards(peer).effective_inbound() {
            Inbound::Off => false,
            Inbound::ReadOnly | Inbound::All => true,
            Inbound::Dispatch => started_by_machine(target, &peer.id),
        }
    }

    pub(super) fn reaches_threads_on(&self, caller: &Caller, machine: &str) -> bool {
        caller.machine.as_ref().is_none_or(|remote| {
            remote.peer.id == machine
                || self.roles_towards(&remote.peer).effective_inbound() != Inbound::Dispatch
        })
    }

    pub(super) fn inbound_target_refusal(&self, peer: &MachinePeer) -> String {
        refused(self.roles_towards(peer), |_| false, "other threads").unwrap_or_default()
    }

    pub(super) fn inbound_run_refusal(&self, caller: &Caller, op: &RunOp) -> Option<String> {
        let remote = caller.machine.as_ref()?;
        let what = match run_effect(op) {
            Effect::Create => "forking, which starts a thread",
            _ => "this change",
        };
        let allows = |level| level == Inbound::Dispatch && dispatched_run(op);
        refused(self.roles_towards(&remote.peer), allows, what)
            .map(|reason| format!("{MACHINE_REFUSES}: {reason}"))
    }

    pub(super) fn inbound_update_refusal(
        &self,
        caller: &Caller,
        op: &ThreadOp,
        target: &SessionMeta,
    ) -> Option<String> {
        let remote = caller.machine.as_ref()?;
        let allows = |level| {
            level == Inbound::Dispatch
                && matches!(op, ThreadOp::Settle)
                && self.own_subagent(caller, target)
        };
        refused(
            self.roles_towards(&remote.peer),
            allows,
            "changes beyond settling your own subagent",
        )
        .map(|reason| format!("{MACHINE_REFUSES}: {reason}"))
    }

    pub(crate) fn follow_machine_standing(&mut self, cx: &mut HostCx) {
        let Ok(link) = self.machine_link() else {
            return;
        };
        let changes = link.standing_changes();
        let host = cx.clone();
        HostCx::spawn_detached(cx, async move {
            while let Ok(standing) = changes.recv().await {
                host.enqueue(move |state, cx| state.machine_standing_changed(&standing, cx));
            }
        });
    }

    fn machine_standing_changed(&mut self, standing: &MachineStanding, cx: &mut HostCx) {
        self.refresh_control_access();
        self.end_watches_beyond(standing, cx);
        self.drop_refused_update(standing);
    }

    pub(in crate::app) fn end_watches_beyond_inbound(&mut self, cx: &mut HostCx) {
        self.end_watches_beyond(&self.standing(), cx);
    }

    fn end_watches_beyond(&mut self, standing: &MachineStanding, cx: &mut HostCx) {
        let shares_group = |machine: &String| {
            standing
                .groups
                .iter()
                .any(|group| group.machines.contains(machine))
        };
        self.end_remote_watches(
            |target, watch| {
                let roles = standing.roles_in(watch.group.as_deref(), &watch.machine);
                !shares_group(&watch.machine)
                    || match roles.effective_inbound() {
                        Inbound::Off | Inbound::ReadOnly => false,
                        Inbound::Dispatch => started_by_machine(target, &watch.machine),
                        Inbound::All => true,
                    }
            },
            cx,
        );
    }

    pub(crate) fn remote_update_refusal(&self, asker: &UpdateAsker) -> Option<&'static str> {
        update_refusal(asker.roles(&self.standing()))
    }
}

pub(in crate::app) fn update_refusal(roles: MachineRoles) -> Option<&'static str> {
    if roles.remote_updates() {
        None
    } else if roles.invisible {
        Some(
            "This machine accepts nothing from where this was asked; it updates only from its \
             own interface.",
        )
    } else if roles.view_only {
        Some(
            "Other devices may only view this machine, so it takes no updates from \
             elsewhere; it updates only from its own interface.",
        )
    } else {
        Some(
            "This machine takes no updates from where this was asked; it updates only from its \
             own interface.",
        )
    }
}

fn started_by_machine(target: &SessionMeta, machine: &str) -> bool {
    target
        .started_by
        .as_ref()
        .is_some_and(|started| started.machine.as_deref() == Some(machine))
}
