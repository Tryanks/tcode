use crate::ui_prelude::*;
use gpui::SharedString;
use tcode_client::host::{LocalGroup, WorkspaceScope};
use tcode_client::pairing::{HostGroup, PairedHost};

use crate::store::HostKey;
use crate::workspace::{Device, closed_towards};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoiceKind {
    All,
    Group,
    Direct,
    Space,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeChoice {
    pub scope: WorkspaceScope,
    pub kind: ChoiceKind,
    pub title: SharedString,
    pub machines: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StripEntry {
    pub key: HostKey,
    pub title: SharedString,
    pub icon: Option<SharedString>,
    pub this_machine: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeView {
    pub choices: Vec<ScopeChoice>,
    pub selected: WorkspaceScope,
    pub strip: Vec<StripEntry>,
    pub machine: Option<HostKey>,
    pub visible: Vec<HostKey>,
}

impl ScopeView {
    pub(crate) fn of(device: &Device<'_>, linked: &[HostKey]) -> Self {
        let linked: Vec<HostKey> = linked
            .iter()
            .filter(|key| match key {
                HostKey::Local => device.local,
                HostKey::Remote(id) => device.saved(id).is_some(),
            })
            .cloned()
            .collect();
        let choices = if device.fixed_machine {
            Vec::new()
        } else {
            choices(device, &linked)
        };
        let selected = selected(device, &linked, &choices);
        let in_scope = members(device, &linked, &selected);
        let here = linked.contains(&HostKey::Local);
        let mut strip: Vec<StripEntry> = in_scope
            .iter()
            .filter_map(|key| match key {
                HostKey::Local => None,
                HostKey::Remote(id) => device.saved(id),
            })
            .map(|host| StripEntry {
                key: HostKey::Remote(host.host_id.clone()),
                title: title(host),
                icon: host.icon.clone().map(Into::into),
                this_machine: false,
            })
            .collect();
        if here {
            strip.push(StripEntry {
                key: HostKey::Local,
                title: tr!("hosts.this_computer").into(),
                icon: None,
                this_machine: true,
            });
        }
        if strip.len() < 2 {
            strip.clear();
        }
        let machine = device
            .preference
            .and_then(|preference| preference.machine.clone())
            .map(HostKey::from)
            .filter(|machine| strip.iter().any(|entry| entry.key == *machine));
        let visible = match &machine {
            Some(machine) => vec![machine.clone()],
            None => linked
                .into_iter()
                .filter(|key| *key == HostKey::Local || in_scope.contains(key))
                .collect(),
        };
        Self {
            choices,
            selected,
            strip,
            machine,
            visible,
        }
    }

    pub(crate) fn empty() -> Self {
        Self {
            choices: Vec::new(),
            selected: WorkspaceScope::Empty,
            strip: Vec::new(),
            machine: None,
            visible: Vec::new(),
        }
    }

    pub(crate) fn holds(&self, host: &HostKey) -> bool {
        self.visible.contains(host) || self.strip.iter().any(|entry| entry.key == *host)
    }

    pub(crate) fn showing(&self, device: &Device<'_>, host: &HostKey) -> Option<WorkspaceScope> {
        showing(device, &self.choices, host)
    }
}

fn title(host: &PairedHost) -> SharedString {
    match host.space_name.as_deref() {
        Some(space) => tr_s!("member.connection", space = space, machine = host.title()).into(),
        None => host.title().to_owned().into(),
    }
}

pub(crate) fn in_group(device: &Device<'_>, key: &HostKey, group_id: &str) -> bool {
    match key {
        HostKey::Local => device.local_groups.iter().any(|group| group.id == group_id),
        HostKey::Remote(id) => device
            .saved(id)
            .filter(|host| host.space_id.is_none())
            .and_then(|host| host.group(group_id))
            .is_some_and(|group| !closed_towards(group)),
    }
}

fn members(device: &Device<'_>, linked: &[HostKey], scope: &WorkspaceScope) -> Vec<HostKey> {
    linked
        .iter()
        .filter(|key| match scope {
            WorkspaceScope::Empty => false,
            WorkspaceScope::Local => **key == HostKey::Local,
            WorkspaceScope::Host { host_id } => key.name() == host_id,
            WorkspaceScope::Group { group_id } => in_group(device, key, group_id),
            WorkspaceScope::All => true,
        })
        .cloned()
        .collect()
}

pub(crate) fn group_name<'a>(
    id: &str,
    hosts: impl IntoIterator<Item = &'a PairedHost>,
    local: &'a [LocalGroup],
) -> Option<String> {
    local
        .iter()
        .filter(|group| group.id == id)
        .map(|group| &group.name)
        .chain(
            hosts
                .into_iter()
                .filter(|host| host.space_id.is_none())
                .filter_map(|host| host.group(id))
                .map(|group| &group.name),
        )
        .find(|name| !name.is_empty())
        .cloned()
}

pub(crate) struct Group<'a> {
    pub(crate) id: &'a str,
    pub(crate) name: SharedString,
    pub(crate) includes_local: bool,
    pub(crate) machines: Vec<&'a PairedHost>,
}

pub(crate) struct Grouping<'a> {
    pub(crate) groups: Vec<Group<'a>>,
    pub(crate) direct: Vec<&'a PairedHost>,
    pub(crate) spaces: Vec<&'a PairedHost>,
}

impl<'a> Grouping<'a> {
    pub(crate) fn of(
        hosts: impl IntoIterator<Item = &'a PairedHost>,
        local: &'a [LocalGroup],
        counts: impl Fn(&HostGroup) -> bool,
    ) -> Self {
        let (spaces, machines): (Vec<_>, Vec<_>) =
            hosts.into_iter().partition(|host| host.space_id.is_some());
        let joined = |host: &'a PairedHost| host.groups.iter().filter(|group| counts(group));
        let mut ids: Vec<&str> = Vec::new();
        for id in local
            .iter()
            .filter(|group| !group.direct)
            .map(|group| &group.id)
            .chain(
                machines
                    .iter()
                    .flat_map(|host| joined(host))
                    .filter(|group| !group.direct)
                    .map(|group| &group.id),
            )
        {
            if !ids.contains(&id.as_str()) {
                ids.push(id);
            }
        }
        let groups = ids
            .into_iter()
            .map(|id| Group {
                id,
                name: group_name(id, machines.iter().copied(), local)
                    .unwrap_or_else(|| tr_s!("hosts.group_section"))
                    .into(),
                includes_local: local.iter().any(|group| group.id == id),
                machines: machines
                    .iter()
                    .copied()
                    .filter(|host| joined(host).any(|group| group.id == id))
                    .collect(),
            })
            .collect();
        let direct = machines
            .iter()
            .copied()
            .filter(|host| joined(host).next().is_none() || joined(host).any(|group| group.direct))
            .collect();
        Self {
            groups,
            direct,
            spaces,
        }
    }
}

fn choices(device: &Device<'_>, linked: &[HostKey]) -> Vec<ScopeChoice> {
    let hosts = linked.iter().filter_map(|key| match key {
        HostKey::Local => None,
        HostKey::Remote(id) => device.saved(id),
    });
    let own_groups = if device.local {
        device.local_groups
    } else {
        &[]
    };
    let grouping = Grouping::of(hosts, own_groups, |group| !closed_towards(group));
    let of_host = |host: &PairedHost, kind| ScopeChoice {
        scope: WorkspaceScope::Host {
            host_id: host.host_id.clone(),
        },
        kind,
        title: title(host),
        machines: 1,
    };
    let mut choices: Vec<ScopeChoice> = grouping
        .groups
        .into_iter()
        .map(|group| ScopeChoice {
            scope: WorkspaceScope::Group {
                group_id: group.id.to_owned(),
            },
            kind: ChoiceKind::Group,
            title: group.name,
            machines: group.machines.len()
                + usize::from(group.includes_local && linked.contains(&HostKey::Local)),
        })
        .collect();
    choices.extend(
        grouping
            .direct
            .into_iter()
            .map(|host| of_host(host, ChoiceKind::Direct)),
    );
    choices.extend(
        grouping
            .spaces
            .into_iter()
            .map(|host| of_host(host, ChoiceKind::Space)),
    );
    if choices.len() > 1 {
        choices.insert(
            0,
            ScopeChoice {
                scope: WorkspaceScope::All,
                kind: ChoiceKind::All,
                title: tr!("sidebar.scope_all").into(),
                machines: linked.len(),
            },
        );
    }
    choices
}

fn selected(device: &Device<'_>, linked: &[HostKey], choices: &[ScopeChoice]) -> WorkspaceScope {
    let kept = device
        .preference
        .and_then(|preference| preference.scope.as_ref());
    let offered = |scope: &&WorkspaceScope| choices.iter().any(|choice| choice.scope == **scope);
    if let Some(kept) = kept.filter(offered) {
        return kept.clone();
    }
    if let Some(WorkspaceScope::Host { host_id }) = kept
        && let Some(scope) = showing(device, choices, &HostKey::Remote(host_id.clone()))
    {
        return scope;
    }
    if let Some(first) = choices.first() {
        return first.scope.clone();
    }
    match linked.first() {
        Some(HostKey::Local) => WorkspaceScope::Local,
        Some(HostKey::Remote(id)) => WorkspaceScope::Host {
            host_id: id.clone(),
        },
        None => WorkspaceScope::Empty,
    }
}

fn showing(device: &Device<'_>, choices: &[ScopeChoice], host: &HostKey) -> Option<WorkspaceScope> {
    choices
        .iter()
        .filter(|choice| choice.kind != ChoiceKind::All)
        .find(|choice| !members(device, std::slice::from_ref(host), &choice.scope).is_empty())
        .map(|choice| choice.scope.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_client::{host_group, paired_host};
    use tcode_client::host::WorkspacePreference;

    fn saved(id: &str, groups: &[&str]) -> PairedHost {
        let mut host = paired_host(id, id);
        host.groups = groups.iter().map(|group| host_group(group)).collect();
        host
    }

    fn group(id: &str) -> WorkspaceScope {
        WorkspaceScope::Group {
            group_id: id.into(),
        }
    }

    fn host(id: &str) -> WorkspaceScope {
        WorkspaceScope::Host { host_id: id.into() }
    }

    #[test]
    fn the_view_follows_the_groups_the_links_and_the_kept_selection() {
        let mut linked_directly = saved("direct", &["link"]);
        linked_directly.groups[0].direct = true;
        let mut space = saved("space", &[]);
        space.space_id = Some("s".into());
        let machines = [
            saved("nas", &["home", "work"]),
            saved("laptop", &["home"]),
            saved("server", &["work"]),
            linked_directly,
            space,
        ];
        let own_groups = [LocalGroup {
            id: "home".into(),
            name: "home".into(),
            direct: false,
        }];
        let everything = [
            WorkspaceScope::All,
            group("home"),
            group("work"),
            host("direct"),
            host("space"),
        ];
        struct Case<'a> {
            name: &'a str,
            local: bool,
            links: &'a [&'a str],
            kept: (Option<WorkspaceScope>, Option<&'a str>),
            choices: &'a [WorkspaceScope],
            selected: WorkspaceScope,
            strip: &'a [&'a str],
            visible: &'a [&'a str],
        }
        let all = ["local", "nas", "laptop", "server", "direct", "space"];
        let cases = [
            Case {
                name: "nothing kept shows everything, this machine last on the strip",
                local: true,
                links: &all,
                kept: (None, None),
                choices: &everything,
                selected: WorkspaceScope::All,
                strip: &["nas", "laptop", "server", "direct", "space", "local"],
                visible: &all,
            },
            Case {
                name: "this machine stands beside a group it is not in",
                local: true,
                links: &all,
                kept: (Some(group("work")), None),
                choices: &everything,
                selected: group("work"),
                strip: &["nas", "server", "local"],
                visible: &["local", "nas", "server"],
            },
            Case {
                name: "the strip's machine is all that is listed",
                local: true,
                links: &all,
                kept: (Some(group("home")), Some("laptop")),
                choices: &everything,
                selected: group("home"),
                strip: &["nas", "laptop", "local"],
                visible: &["laptop"],
            },
            Case {
                name: "a machine outside the scope is no selection",
                local: true,
                links: &all,
                kept: (Some(group("home")), Some("server")),
                choices: &everything,
                selected: group("home"),
                strip: &["nas", "laptop", "local"],
                visible: &["local", "nas", "laptop"],
            },
            Case {
                name: "a kept machine that is only in a group selects the group",
                local: true,
                links: &all,
                kept: (Some(host("laptop")), None),
                choices: &everything,
                selected: group("home"),
                strip: &["nas", "laptop", "local"],
                visible: &["local", "nas", "laptop"],
            },
            Case {
                name: "a group that is gone falls back to everything",
                local: false,
                links: &["server", "direct"],
                kept: (Some(group("gone")), None),
                choices: &[WorkspaceScope::All, group("work"), host("direct")],
                selected: WorkspaceScope::All,
                strip: &["server", "direct"],
                visible: &["server", "direct"],
            },
            Case {
                name: "one choice needs no All, and one machine no strip",
                local: false,
                links: &["direct"],
                kept: (None, None),
                choices: &[host("direct")],
                selected: host("direct"),
                strip: &[],
                visible: &["direct"],
            },
            Case {
                name: "a phone with no machine has nothing to select",
                local: false,
                links: &[],
                kept: (Some(WorkspaceScope::All), None),
                choices: &[],
                selected: WorkspaceScope::Empty,
                strip: &[],
                visible: &[],
            },
        ];
        for case in cases {
            let preference = WorkspacePreference {
                scope: case.kept.0,
                machine: case.kept.1.map(str::to_owned),
                ..Default::default()
            };
            let device = Device {
                saved: &machines,
                refused: &[],
                preference: Some(&preference),
                local: case.local,
                local_machine_id: Some("desk"),
                local_groups: if case.local { &own_groups } else { &[] },
                fixed_machine: false,
                last_host_id: None,
            };
            let keys = |names: &[&str]| -> Vec<HostKey> {
                names
                    .iter()
                    .map(|name| HostKey::from(name.to_string()))
                    .collect()
            };
            let view = ScopeView::of(&device, &keys(case.links));
            let scopes: Vec<_> = view.choices.iter().map(|c| c.scope.clone()).collect();
            let strip: Vec<_> = view.strip.iter().map(|entry| entry.key.clone()).collect();
            assert_eq!(scopes, case.choices, "{}", case.name);
            assert_eq!(view.selected, case.selected, "{}", case.name);
            assert_eq!(strip, keys(case.strip), "{}", case.name);
            assert_eq!(view.visible, keys(case.visible), "{}", case.name);
        }
    }
}
