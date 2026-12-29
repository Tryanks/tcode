use crate::ui_prelude::*;
use gpui::Subscription;
use tcode_core::control::{RemoteChild, RemoteChildOp, RemoteChildState};
use tcode_core::settlement::AgentExecution;

use crate::store::{HostKey, TopicKind, WorkspaceStore};

#[derive(Default)]
pub(crate) struct Directory {
    local: Option<String>,
    saved: Vec<tcode_client::pairing::PairedHost>,
    stores: Vec<(HostKey, Entity<WorkspaceStore>)>,
}

impl Directory {
    pub(crate) fn read(client: &dyn tcode_client::host::ClientHost) -> Self {
        Self {
            local: client.local_machine_id().ok().flatten(),
            saved: client.load_hosts().unwrap_or_default(),
            stores: Vec::new(),
        }
    }

    pub(crate) fn reread(&mut self, client: &dyn tcode_client::host::ClientHost) {
        let stores = std::mem::take(&mut self.stores);
        *self = Self {
            stores,
            ..Self::read(client)
        };
    }

    pub(crate) fn set_stores(&mut self, stores: Vec<(HostKey, Entity<WorkspaceStore>)>) {
        self.stores = stores;
    }

    pub(crate) fn local(&self) -> Option<&str> {
        self.local.as_deref()
    }

    pub(crate) fn stores(&self) -> Vec<Entity<WorkspaceStore>> {
        self.stores.iter().map(|(_, store)| store.clone()).collect()
    }

    fn store_of(&self, id: &str) -> Option<Entity<WorkspaceStore>> {
        let host = if self.local.as_deref() == Some(id) {
            HostKey::Local
        } else {
            HostKey::Remote(id.to_owned())
        };
        self.stores
            .iter()
            .find(|(key, _)| *key == host)
            .map(|(_, store)| store.clone())
    }

    fn saved(&self, id: &str) -> Option<&tcode_client::pairing::PairedHost> {
        self.saved.iter().find(|saved| saved.host_id == id)
    }

    pub(crate) fn invisible(&self, id: &str, cx: &App) -> bool {
        self.local() != Some(id)
            && (self
                .saved(id)
                .and_then(|saved| saved.groups.first()?.hidden)
                .is_some_and(|claim| claim.hidden == tcode_protocol::Hidden::FromGroup)
                || self
                    .store_of(id)
                    .is_some_and(|store| store.read(cx).closed_to_devices()))
    }
}

pub(crate) fn group_member(id: &str, cx: &App) -> bool {
    crate::shell::machine_directory(cx)
        .and_then(|directory| {
            directory
                .read(cx)
                .saved(id)
                .map(|saved| saved.space_id.is_none() && !saved.groups.is_empty())
        })
        .unwrap_or(false)
}

pub(crate) fn listed(id: &str, cx: &App) -> bool {
    crate::shell::machine_directory(cx)
        .and_then(|directory| directory.read(cx).saved(id).map(crate::workspace::listed))
        .unwrap_or(true)
}

pub(crate) fn saved(id: &str, cx: &App) -> Option<tcode_client::pairing::PairedHost> {
    crate::shell::machine_directory(cx)?
        .read(cx)
        .saved(id)
        .cloned()
}

pub(crate) fn is_local(id: &str, cx: &App) -> bool {
    crate::shell::machine_directory(cx)
        .is_some_and(|directory| directory.read(cx).local() == Some(id))
}

pub(crate) fn invisible(id: &str, cx: &App) -> bool {
    crate::shell::machine_directory(cx)
        .is_some_and(|directory| directory.read(cx).invisible(id, cx))
}

pub(crate) fn openable(id: &str, cx: &App) -> bool {
    !invisible(id, cx)
        && crate::shell::machine_directory(cx).is_some_and(|directory| {
            let directory = directory.read(cx);
            directory.store_of(id).is_some()
                || directory
                    .saved(id)
                    .is_some_and(|saved| saved.space_id.is_none())
        })
}

pub(crate) struct Machine {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) store: Option<Entity<WorkspaceStore>>,
    pub(crate) connected: bool,
    pub(crate) last_connected: Option<u64>,
    pub(crate) invisible: bool,
}

pub(crate) fn group_machines(
    store: &Entity<WorkspaceStore>,
    cx: &mut App,
) -> Vec<tcode_protocol::GroupMachineInfo> {
    crate::remote::spaces::for_store(store, cx)
        .and_then(|spaces| spaces.read(cx).group().map(|group| group.machines.clone()))
        .unwrap_or_default()
}

pub(crate) fn own_name(store: &Entity<WorkspaceStore>, cx: &mut App) -> Option<String> {
    group_machines(store, cx)
        .into_iter()
        .find(|machine| machine.this_machine)
        .map(|machine| machine.title().to_owned())
        .or_else(|| named_by_store(store.read(cx), cx))
        .filter(|name| !name.trim().is_empty())
}

fn named_by_store(store: &WorkspaceStore, cx: &App) -> Option<String> {
    match store.host_key() {
        HostKey::Local => crate::remote::local_machine_name(cx),
        HostKey::Remote(_) => store.remote_host_name().map(str::to_owned),
    }
}

pub(crate) fn host_title(store: &Entity<WorkspaceStore>, cx: &mut App) -> SharedString {
    let (remote, full) = {
        let store = store.read(cx);
        (store.is_remote(), store.scope().is_full())
    };
    if remote
        && full
        && let Some(name) = own_name(store, cx)
    {
        return name.into();
    }
    store.read(cx).host_title()
}

pub(crate) fn machine(id: &str, cx: &App) -> Machine {
    resolve(id, None, cx)
}

pub(crate) fn machine_in_groups(
    hosts: &[Entity<WorkspaceStore>],
    id: &str,
    cx: &mut App,
) -> Machine {
    let mut title = None;
    for host in hosts {
        title = group_machines(host, cx)
            .into_iter()
            .find(|machine| machine.id == id)
            .map(|machine| machine.title().to_owned());
        if title.is_some() {
            break;
        }
    }
    resolve(id, title, cx)
}

fn resolve(id: &str, group_title: Option<String>, cx: &App) -> Machine {
    let directory = crate::shell::machine_directory(cx);
    let directory = directory.as_ref().map(|directory| directory.read(cx));
    let store = directory.and_then(|directory| directory.store_of(id));
    let saved = directory.and_then(|directory| directory.saved(id)).cloned();
    let open_name = store
        .as_ref()
        .and_then(|store| named_by_store(store.read(cx), cx));
    let name = group_title
        .or(open_name)
        .or_else(|| saved.as_ref().map(|saved| saved.title().to_owned()))
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| id.chars().take(8).collect());
    Machine {
        id: id.to_owned(),
        name,
        connected: store.as_ref().is_some_and(|store| {
            !matches!(
                store.read(cx).connection_state(),
                tcode_client::ConnectionState::Reconnecting { .. }
                    | tcode_client::ConnectionState::Offline { .. }
            )
        }),
        store,
        last_connected: saved.and_then(|saved| saved.last_connected_unix),
        invisible: invisible(id, cx),
    }
}

pub(crate) struct InvisibleMachine;

pub(crate) fn invisible_note(name: &str) -> String {
    tr_s!("machines.invisible", machine = name)
}

pub(crate) fn actor_label(actor: &str, machine: Option<&str>, cx: &App) -> String {
    match machine {
        Some(machine) => {
            let name = self::machine(machine, cx).name;
            tr_s!(
                "machines.dispatch.on_machine",
                actor = actor,
                machine = name.as_str()
            )
        }
        None => actor.to_owned(),
    }
}

pub(crate) fn open_thread(
    machine: &str,
    thread: &str,
    position: Option<u64>,
    window: &mut Window,
    cx: &mut App,
) {
    window.dispatch_action(
        Box::new(crate::markdown::OpenMachineThreadAnchor {
            machine: machine.to_owned(),
            thread_id: thread.to_owned(),
            position,
        }),
        cx,
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Standing {
    Execution(AgentExecution),
    Unreachable,
    MachineLeft,
}

pub(crate) fn standing(child: &RemoteChild, machine: &Machine, cx: &App) -> Standing {
    if machine.connected
        && let Some(execution) = machine
            .store
            .as_ref()
            .and_then(|store| store.read(cx).agent_status(&child.thread_id))
    {
        return Standing::Execution(execution.execution);
    }
    match child.state {
        RemoteChildState::Running if !machine.connected => Standing::Unreachable,
        RemoteChildState::Running => Standing::Execution(AgentExecution::Working),
        RemoteChildState::Reported | RemoteChildState::Settled => {
            Standing::Execution(AgentExecution::Finished)
        }
        RemoteChildState::Failed => Standing::Execution(AgentExecution::Failed),
        RemoteChildState::Cancelled => Standing::Execution(AgentExecution::Cancelled),
        RemoteChildState::Interrupted => Standing::Execution(AgentExecution::Interrupted),
        RemoteChildState::MachineLeft => Standing::MachineLeft,
    }
}

pub(crate) fn notes(
    child: &RemoteChild,
    standing: Standing,
    machine: &Machine,
    cx: &App,
) -> Vec<String> {
    let name = machine.name.as_str();
    let mut notes = Vec::new();
    if let Some(op) = child.pending {
        let key = match op {
            RemoteChildOp::Cancel => "machines.dispatch.pending_cancel",
            RemoteChildOp::Interrupt => "machines.dispatch.pending_interrupt",
            RemoteChildOp::Settle => "machines.dispatch.pending_settle",
        };
        notes.push(tr_s!(key, machine = name));
    }
    if standing == Standing::Unreachable {
        notes.push(match machine.last_connected {
            Some(at) => {
                let ago = crate::time::humanize_ago(crate::time::now_secs(cx).saturating_sub(at));
                tr_s!(
                    "machines.dispatch.unreachable_since",
                    machine = name,
                    ago = ago.as_str()
                )
            }
            None => tr_s!("machines.dispatch.unreachable_now", machine = name),
        });
    }
    notes
}

#[derive(Default)]
pub(crate) struct Followed(Vec<(HostKey, Subscription)>);

impl Followed {
    pub(crate) fn follow<V: 'static>(
        &mut self,
        machines: impl IntoIterator<Item = String>,
        changed: fn(&mut V, &mut Context<V>),
        cx: &mut Context<V>,
    ) {
        let stores: Vec<Entity<WorkspaceStore>> = machines
            .into_iter()
            .filter_map(|machine| self::machine(&machine, cx).store)
            .collect();
        let keys: Vec<HostKey> = stores
            .iter()
            .map(|store| store.read(cx).host_key())
            .collect();
        self.0.retain(|(key, _)| keys.contains(key));
        for (store, key) in stores.into_iter().zip(keys) {
            if self.0.iter().any(|(followed, _)| *followed == key) {
                continue;
            }
            let subscription = cx.subscribe(
                &store,
                move |view, _, change: &crate::store::StoreChange, cx| {
                    if matches!(change.topic, TopicKind::Index | TopicKind::SessionStatus) {
                        changed(view, cx);
                    }
                },
            );
            self.0.push((key, subscription));
        }
    }
}
