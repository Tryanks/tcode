use crate::ui_prelude::*;
use gpui::Subscription;
use tcode_client::host::{ClientHost, LocalGroup, WorkspacePreference};
use tcode_client::pairing::PairedHost;
use tcode_core::control::{RemoteChild, RemoteChildOp, RemoteChildState};
use tcode_core::settlement::AgentExecution;

use crate::scope::ScopeView;
use crate::store::{HostKey, TopicKind, WorkspaceStore};
use crate::workspace::Device;

pub(crate) struct Directory {
    local: Option<String>,
    local_groups: Vec<LocalGroup>,
    saved: Vec<PairedHost>,
    refused: Vec<PairedHost>,
    stores: Vec<(HostKey, Entity<WorkspaceStore>)>,
    view: ScopeView,
}

impl Directory {
    pub(crate) fn read(client: &dyn ClientHost) -> Self {
        let mut directory = Self {
            local: None,
            local_groups: Vec::new(),
            saved: Vec::new(),
            refused: Vec::new(),
            stores: Vec::new(),
            view: ScopeView::empty(),
        };
        directory.reread(client);
        directory
    }

    pub(crate) fn reread(&mut self, client: &dyn ClientHost) {
        if let Ok(local) = client.local_machine_id() {
            self.local = local;
        }
        if let Ok(groups) = client.local_machine_groups() {
            self.local_groups = groups;
        }
        if let Ok(saved) = client.load_hosts() {
            self.saved = saved;
            self.refused.retain(|host| self.saved.contains(host));
        }
    }

    pub(crate) fn refuse(&mut self, id: &str) -> bool {
        let Some(host) = self.saved(id).filter(|host| host.paired).cloned() else {
            return false;
        };
        self.refused.push(host);
        true
    }

    pub(crate) fn readmit(&mut self, id: &str) -> bool {
        let refused = self.refused(id);
        self.refused.retain(|host| host.host_id != id);
        refused
    }

    fn refused(&self, id: &str) -> bool {
        self.refused.iter().any(|host| host.host_id == id)
    }

    pub(crate) fn device<'a>(
        &'a self,
        preference: Option<&'a WorkspacePreference>,
        local: bool,
        fixed_machine: bool,
        last_host_id: Option<&'a str>,
    ) -> Device<'a> {
        Device {
            saved: &self.saved,
            refused: &self.refused,
            preference,
            local,
            local_machine_id: self.local.as_deref(),
            local_groups: &self.local_groups,
            fixed_machine,
            last_host_id,
        }
    }

    pub(crate) fn set_stores(&mut self, stores: Vec<(HostKey, Entity<WorkspaceStore>)>) {
        self.stores = stores;
    }

    pub(crate) fn view(&self) -> &ScopeView {
        &self.view
    }

    pub(crate) fn set_view(&mut self, view: ScopeView) {
        self.view = view;
    }

    pub(crate) fn local(&self) -> Option<&str> {
        self.local.as_deref()
    }

    pub(crate) fn local_groups(&self) -> &[LocalGroup] {
        &self.local_groups
    }

    pub(crate) fn hosts(&self) -> &[PairedHost] {
        &self.saved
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

    fn saved(&self, id: &str) -> Option<&PairedHost> {
        self.saved.iter().find(|saved| saved.host_id == id)
    }

    fn groups_of(&self, id: &str) -> Vec<&str> {
        if self.local() == Some(id) {
            return self
                .local_groups
                .iter()
                .map(|group| group.id.as_str())
                .collect();
        }
        self.saved(id)
            .filter(|saved| saved.space_id.is_none())
            .into_iter()
            .flat_map(|saved| &saved.groups)
            .filter(|group| !crate::workspace::closed_towards(group))
            .map(|group| group.id.as_str())
            .collect()
    }

    pub(crate) fn share_group(&self, one: &str, other: &str) -> bool {
        let groups = self.groups_of(one);
        self.groups_of(other)
            .iter()
            .any(|group| groups.contains(group))
    }

    pub(crate) fn invisible(&self, id: &str, cx: &App) -> bool {
        self.local() != Some(id)
            && (self.saved(id).is_some_and(crate::workspace::closed)
                || self.refused(id)
                || self
                    .store_of(id)
                    .is_some_and(|store| store.read(cx).closed_to_devices()))
    }
}

pub(crate) fn share_group(one: &str, other: &str, cx: &App) -> bool {
    crate::shell::machine_directory(cx)
        .is_some_and(|directory| directory.read(cx).share_group(one, other))
}

pub(crate) fn visible(cx: &App) -> Vec<HostKey> {
    crate::shell::machine_directory(cx)
        .map(|directory| directory.read(cx).view().visible.clone())
        .unwrap_or_default()
}

pub(crate) fn hidden(id: &str, cx: &App) -> bool {
    crate::device::DevicePreferences::workspace(cx)
        .is_some_and(|workspace| crate::workspace::hidden(&workspace, id))
}

pub(crate) fn saved(id: &str, cx: &App) -> Option<PairedHost> {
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
    let Some(spaces) = crate::remote::spaces::for_store(store, cx) else {
        return Vec::new();
    };
    let spaces = spaces.read(cx);
    let takes_projects = |machine: &tcode_protocol::GroupMachineInfo| {
        machine.hidden != Some(tcode_protocol::Hidden::FromGroup)
            && machine.accepts_projects == Some(true)
    };
    let mut machines: Vec<tcode_protocol::GroupMachineInfo> = Vec::new();
    for machine in spaces
        .groups()
        .iter()
        .chain(spaces.group())
        .flat_map(|group| &group.machines)
    {
        match machines.iter_mut().find(|known| known.id == machine.id) {
            Some(known) if !takes_projects(known) && takes_projects(machine) => {
                known.clone_from(machine)
            }
            Some(_) => {}
            None => machines.push(machine.clone()),
        }
    }
    machines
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

pub(crate) struct WithheldMachine;

pub(crate) fn withheld_note(id: &str, name: &str, cx: &App) -> Option<String> {
    if hidden(id, cx) {
        Some(tr_s!("machines.hidden", machine = name))
    } else {
        invisible(id, cx).then(|| invisible_note(name))
    }
}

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
