use tcode_client::host::{LocalGroup, WorkspaceHost, WorkspacePreference};
use tcode_client::pairing::{HostGroup, PairedHost};
use tcode_protocol::Hidden;

use crate::attachment::AttachmentTarget;
use crate::store::HostKey;

pub(crate) struct Device<'a> {
    pub saved: &'a [PairedHost],
    pub preference: Option<&'a WorkspacePreference>,
    pub local: bool,
    pub local_machine_id: Option<&'a str>,
    pub local_groups: &'a [LocalGroup],
    pub fixed_machine: bool,
    pub last_host_id: Option<&'a str>,
}

impl Device<'_> {
    pub(crate) fn saved(&self, id: &str) -> Option<&PairedHost> {
        self.saved.iter().find(|host| host.host_id == id)
    }

    fn hidden(&self, id: &str) -> bool {
        self.preference
            .is_some_and(|preference| hidden(preference, id))
    }

    pub(crate) fn linked(&self) -> Vec<AttachmentTarget> {
        let remote = |host: &PairedHost| AttachmentTarget::Remote(Box::new(host.clone()));
        if self.fixed_machine {
            return self
                .last_host_id
                .and_then(|id| self.saved(id))
                .or(self.saved.first())
                .map(remote)
                .into_iter()
                .collect();
        }
        let order: Vec<&str> = self
            .preference
            .into_iter()
            .flat_map(|preference| &preference.hosts)
            .map(|host| host.host_id.as_str())
            .collect();
        let place = |id: &str| order.iter().position(|listed| *listed == id);
        let mut linked: Vec<AttachmentTarget> = self
            .local
            .then_some(AttachmentTarget::Local)
            .into_iter()
            .chain(
                self.saved
                    .iter()
                    .filter(|host| {
                        Some(host.host_id.as_str()) != self.local_machine_id
                            && !self.hidden(&host.host_id)
                            && !closed(host)
                    })
                    .map(remote),
            )
            .collect();
        linked.sort_by_key(|target| {
            let key = target.key();
            match place(key.name()) {
                None if key == HostKey::Local => (0, 0),
                Some(at) => (1, at),
                None => (2, 0),
            }
        });
        linked
    }
}

pub(crate) fn closed_towards(group: &HostGroup) -> bool {
    group
        .hidden
        .is_some_and(|claim| claim.hidden == Hidden::FromGroup)
}

pub(crate) fn closed(host: &PairedHost) -> bool {
    host.space_id.is_none() && !host.groups.is_empty() && host.groups.iter().all(closed_towards)
}

pub(crate) fn hidden(workspace: &WorkspacePreference, host_id: &str) -> bool {
    workspace.hidden.iter().any(|hidden| hidden == host_id)
}

pub(crate) fn set_hidden(workspace: &mut WorkspacePreference, host_id: &str, hidden: bool) {
    workspace.hidden.retain(|listed| listed != host_id);
    if hidden {
        workspace.hidden.push(host_id.to_owned());
    }
}

pub(crate) fn collapsed(workspace: &WorkspacePreference, host_id: &str) -> bool {
    workspace
        .hosts
        .iter()
        .any(|listed| listed.host_id == host_id && listed.collapsed)
}

pub(crate) fn shift(
    workspace: &mut WorkspacePreference,
    members: &[HostKey],
    host: &HostKey,
    earlier: bool,
) {
    let Some(at) = members.iter().position(|member| member == host) else {
        return;
    };
    let to = if earlier {
        at.checked_sub(1)
    } else {
        Some(at + 1).filter(|to| *to < members.len())
    };
    let Some(to) = to else {
        return;
    };
    let mut order = members.to_vec();
    order.swap(at, to);
    let mut kept: Vec<WorkspaceHost> = workspace
        .hosts
        .iter()
        .filter(|listed| !order.iter().any(|key| key.name() == listed.host_id))
        .cloned()
        .collect();
    for key in order {
        let collapsed = collapsed(workspace, key.name());
        kept.push(WorkspaceHost {
            host_id: key.name().to_owned(),
            collapsed,
        });
    }
    workspace.hosts = kept;
}

pub(crate) fn set_collapsed(workspace: &mut WorkspacePreference, host: &HostKey, collapsed: bool) {
    match workspace
        .hosts
        .iter_mut()
        .find(|listed| listed.host_id == host.name())
    {
        Some(listed) => listed.collapsed = collapsed,
        None if collapsed => workspace.hosts.push(WorkspaceHost {
            host_id: host.name().to_owned(),
            collapsed,
        }),
        None => {}
    }
}
