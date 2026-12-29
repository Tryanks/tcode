use tcode_client::host::{LocalGroup, WorkspaceHost, WorkspacePreference, WorkspaceScope};
use tcode_client::pairing::PairedHost;

use crate::attachment::AttachmentTarget;
use crate::store::HostKey;

pub(crate) struct Device<'a> {
    pub saved: &'a [PairedHost],
    pub preference: Option<&'a WorkspacePreference>,
    pub last_host_id: Option<&'a str>,
    pub local: bool,
    pub local_machine_id: Option<&'a str>,
    pub local_group_id: Option<&'a str>,
    pub fixed_machine: bool,
}

pub(crate) fn listed(host: &PairedHost) -> bool {
    !host
        .groups
        .first()
        .and_then(|group| group.hidden)
        .is_some_and(|claim| claim.hides_from_devices())
}

fn joins_group(host: &PairedHost, group_id: &str, local_machine_id: Option<&str>) -> bool {
    host.space_id.is_none()
        && Some(host.host_id.as_str()) != local_machine_id
        && host
            .groups
            .first()
            .is_some_and(|group| group.id == group_id)
}

pub(crate) fn group_name<'a>(
    group_id: &str,
    saved: &'a [PairedHost],
    local_group: Option<&'a LocalGroup>,
) -> Option<&'a str> {
    if let Some(local) = local_group
        && local.id == group_id
        && !local.name.is_empty()
    {
        return Some(local.name.as_str());
    }
    saved.iter().find_map(|host| {
        host.groups
            .first()
            .filter(|group| host.space_id.is_none() && group.id == group_id)
            .map(|group| group.name.as_str())
            .filter(|name| !name.is_empty())
    })
}

pub(crate) fn active_scope(device: &Device) -> WorkspaceScope {
    if device.fixed_machine {
        return device
            .saved
            .iter()
            .find(|host| Some(host.host_id.as_str()) == device.last_host_id)
            .or(device.saved.first())
            .map(|host| WorkspaceScope::Host {
                host_id: host.host_id.clone(),
            })
            .unwrap_or(WorkspaceScope::Empty);
    }
    if let Some(scope) = device
        .preference
        .and_then(|preference| preference.scope.as_ref())
    {
        return scope.clone();
    }
    let scope_of_host = |host: &PairedHost| -> WorkspaceScope {
        if host.space_id.is_none()
            && let Some(group) = host.groups.first()
        {
            WorkspaceScope::Group {
                group_id: group.id.clone(),
            }
        } else {
            WorkspaceScope::Host {
                host_id: host.host_id.clone(),
            }
        }
    };
    if let Some(preference) = device.preference {
        if preference.hosts.is_empty() {
            if device.local {
                return match device.local_group_id {
                    Some(group_id) => WorkspaceScope::Group {
                        group_id: group_id.to_owned(),
                    },
                    None => WorkspaceScope::Local,
                };
            }
            return WorkspaceScope::Empty;
        }
        let local_name = HostKey::Local.name();
        let anchor_id = device
            .last_host_id
            .filter(|id| preference.hosts.iter().any(|host| host.host_id == *id))
            .or_else(|| {
                preference
                    .hosts
                    .iter()
                    .find(|host| {
                        (host.host_id == local_name && device.local)
                            || device
                                .saved
                                .iter()
                                .any(|saved| saved.host_id == host.host_id)
                    })
                    .map(|host| host.host_id.as_str())
            });
        if let Some(id) = anchor_id {
            if id == local_name && device.local {
                if let Some(group_id) = device.local_group_id
                    && preference.hosts.iter().any(|listed| {
                        device.saved.iter().any(|saved| {
                            saved.host_id == listed.host_id
                                && joins_group(saved, group_id, device.local_machine_id)
                        })
                    })
                {
                    return WorkspaceScope::Group {
                        group_id: group_id.to_owned(),
                    };
                }
                return WorkspaceScope::Local;
            }
            if let Some(host) = device.saved.iter().find(|saved| saved.host_id == id) {
                return scope_of_host(host);
            }
        }
        return if device.local {
            WorkspaceScope::Local
        } else {
            WorkspaceScope::Empty
        };
    }
    if device.local {
        return match device.local_group_id {
            Some(group_id) => WorkspaceScope::Group {
                group_id: group_id.to_owned(),
            },
            None => WorkspaceScope::Local,
        };
    }
    device
        .last_host_id
        .and_then(|id| device.saved.iter().find(|host| host.host_id == id))
        .or(device.saved.first())
        .map(scope_of_host)
        .unwrap_or(WorkspaceScope::Empty)
}

pub(crate) fn members(device: &Device) -> Vec<AttachmentTarget> {
    let remote = |host: &PairedHost| AttachmentTarget::Remote(Box::new(host.clone()));
    match active_scope(device) {
        WorkspaceScope::Empty | WorkspaceScope::All => Vec::new(),
        WorkspaceScope::Local => device
            .local
            .then_some(AttachmentTarget::Local)
            .into_iter()
            .collect(),
        WorkspaceScope::Host { host_id } => {
            if device.local && Some(host_id.as_str()) == device.local_machine_id {
                return vec![AttachmentTarget::Local];
            }
            device
                .saved
                .iter()
                .find(|host| host.host_id == host_id)
                .map(remote)
                .into_iter()
                .collect()
        }
        WorkspaceScope::Group { group_id } => {
            let local_in_group = device.local && device.local_group_id == Some(group_id.as_str());
            let order: Vec<&str> = device
                .preference
                .map(|preference| {
                    preference
                        .hosts
                        .iter()
                        .map(|host| host.host_id.as_str())
                        .collect()
                })
                .unwrap_or_default();
            let mut members = Vec::new();
            let local_name = HostKey::Local.name();
            if local_in_group && !order.contains(&local_name) {
                members.push(AttachmentTarget::Local);
            }
            for id in order {
                let member = if id == local_name {
                    local_in_group.then_some(AttachmentTarget::Local)
                } else {
                    device
                        .saved
                        .iter()
                        .find(|host| {
                            host.host_id == id
                                && joins_group(host, &group_id, device.local_machine_id)
                                && listed(host)
                        })
                        .map(remote)
                };
                if let Some(member) = member
                    && !members.contains(&member)
                {
                    members.push(member);
                }
            }
            for host in device.saved {
                if joins_group(host, &group_id, device.local_machine_id) && listed(host) {
                    let member = remote(host);
                    if !members.contains(&member) {
                        members.push(member);
                    }
                }
            }
            members
        }
    }
}

pub(crate) fn set_scope(workspace: &mut WorkspacePreference, scope: WorkspaceScope) {
    workspace.scope = Some(scope);
}

pub(crate) fn collapsed(workspace: &WorkspacePreference, host_id: &str) -> bool {
    workspace.hidden.iter().any(|hidden| hidden == host_id)
        || workspace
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
    if !collapsed {
        workspace.hidden.retain(|hidden| hidden != host.name());
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use tcode_client::pairing::HostGroup;

    fn saved(id: &str, group: Option<&str>, space: bool) -> PairedHost {
        PairedHost {
            host_id: id.into(),
            name: id.into(),
            traverse: Vec::new(),
            relay: None,
            addrs: Vec::new(),
            last_connected_unix: None,
            groups: group
                .map(|g| HostGroup {
                    id: g.into(),
                    name: format!("Group {g}"),
                    direct: false,
                    hidden: None,
                    removals: None,
                })
                .into_iter()
                .collect(),
            paired: true,
            departures: Vec::new(),
            label: None,
            icon: None,
            version: None,
            space_id: space.then(|| "s".into()),
            space_name: space.then(|| "Shared".into()),
        }
    }

    fn pref(scope: Option<WorkspaceScope>, hosts: &[&str]) -> WorkspacePreference {
        WorkspacePreference {
            scope,
            hosts: hosts
                .iter()
                .map(|id| WorkspaceHost {
                    host_id: (*id).into(),
                    collapsed: false,
                })
                .collect(),
            hidden: Vec::new(),
            machine: None,
        }
    }

    #[test]
    fn scope_isolates_standalone_hosts_spaces_and_machine_groups() {
        let solo = saved("solo", None, false);
        let other = saved("other", None, false);
        let g1_a = saved("g1-a", Some("g1"), false);
        let g1_b = saved("g1-b", Some("g1"), false);
        let g2_a = saved("g2-a", Some("g2"), false);
        let space = saved("space", None, true);
        let own = saved("own", Some("g1"), false);
        let mut unlisted = saved("g1-unlisted", Some("g1"), false);
        unlisted.groups[0].hidden = Some(tcode_client::pairing::HiddenClaim {
            hidden: tcode_protocol::Hidden::FromGroup,
            revision: 2,
        });
        let all = [
            solo.clone(),
            other.clone(),
            g1_a.clone(),
            g1_b.clone(),
            g2_a.clone(),
            space.clone(),
            own.clone(),
            unlisted,
        ];
        let g1_ordered = pref(
            Some(WorkspaceScope::Group {
                group_id: "g1".into(),
            }),
            &["g1-b", "local", "g1-a"],
        );
        let g1_unordered = pref(
            Some(WorkspaceScope::Group {
                group_id: "g1".into(),
            }),
            &[],
        );
        let solo_scope = pref(
            Some(WorkspaceScope::Host {
                host_id: "solo".into(),
            }),
            &["g1-b", "g1-a"],
        );
        let member_alone = pref(
            Some(WorkspaceScope::Host {
                host_id: "g1-a".into(),
            }),
            &[],
        );
        let local_alone = pref(Some(WorkspaceScope::Local), &[]);
        let g2_scope = pref(
            Some(WorkspaceScope::Group {
                group_id: "g2".into(),
            }),
            &[],
        );
        let legacy_solo = pref(None, &["solo", "g1-a", "g1-b"]);
        let legacy_group = pref(None, &["g1-a", "g1-b", "solo"]);
        let legacy_empty = pref(None, &[]);

        let dev =
            |preference, last_host_id, local, local_machine_id, local_group_id, fixed_machine| {
                Device {
                    saved: &all,
                    preference,
                    last_host_id,
                    local,
                    local_machine_id,
                    local_group_id,
                    fixed_machine,
                }
            };
        let cases: [(&str, Device, &[&str]); 14] = [
            (
                "fresh desktop solo",
                dev(None, Some("solo"), true, Some("own"), None, false),
                &["local"],
            ),
            (
                "fresh desktop in g1",
                dev(None, None, true, Some("own"), Some("g1"), false),
                &["local", "g1-a", "g1-b"],
            ),
            (
                "desktop explicitly local",
                dev(
                    Some(&local_alone),
                    None,
                    true,
                    Some("own"),
                    Some("g1"),
                    false,
                ),
                &["local"],
            ),
            (
                "desktop viewing g2 excludes g1 local",
                dev(Some(&g2_scope), None, true, Some("own"), Some("g1"), false),
                &["g2-a"],
            ),
            (
                "phone viewing solo excludes groups",
                dev(Some(&solo_scope), None, false, None, None, false),
                &["solo"],
            ),
            (
                "phone viewing one group member",
                dev(Some(&member_alone), None, false, None, None, false),
                &["g1-a"],
            ),
            (
                "group view respects order",
                dev(
                    Some(&g1_ordered),
                    None,
                    true,
                    Some("own"),
                    Some("g1"),
                    false,
                ),
                &["g1-b", "local", "g1-a"],
            ),
            (
                "a member not listed on devices stays out of its group",
                dev(
                    Some(&g1_unordered),
                    None,
                    true,
                    Some("own"),
                    Some("g1"),
                    false,
                ),
                &["local", "g1-a", "g1-b"],
            ),
            (
                "fresh phone on solo",
                dev(None, Some("solo"), false, None, None, false),
                &["solo"],
            ),
            (
                "fresh phone on space",
                dev(None, Some("space"), false, None, None, false),
                &["space"],
            ),
            (
                "legacy mobile solo",
                dev(Some(&legacy_solo), Some("solo"), false, None, None, false),
                &["solo"],
            ),
            (
                "legacy mobile group",
                dev(Some(&legacy_group), Some("g1-a"), false, None, None, false),
                &["g1-a", "g1-b", "own"],
            ),
            (
                "legacy mobile empty",
                dev(Some(&legacy_empty), None, false, None, None, false),
                &[],
            ),
            (
                "browser has only its serving machine",
                Device {
                    saved: &[other.clone(), solo.clone()],
                    ..dev(Some(&g1_ordered), Some("solo"), false, None, None, true)
                },
                &["solo"],
            ),
        ];

        for (case, device, expected) in cases {
            let members: Vec<String> = members(&device)
                .iter()
                .map(|member| member.key().name().to_owned())
                .collect();
            assert_eq!(members, expected, "{case}");
        }
    }

    #[gpui::test]
    fn a_member_disconnected_before_the_update_reads_as_collapsed_in_its_place(
        cx: &mut gpui::TestAppContext,
    ) {
        let preferences: tcode_client::host::ClientPreferences = serde_json::from_str(
            r#"{
                "workspace": {
                    "scope": {"kind": "group", "group_id": "home"},
                    "hosts": [{"host_id": "studio"}],
                    "left": ["kiln"]
                }
            }"#,
        )
        .unwrap();
        let client =
            std::rc::Rc::new(crate::test_client::TestHost::default().with_preferences(preferences));
        cx.update(|cx| crate::device::DevicePreferences::install(client, cx));
        let workspace = cx
            .update(|cx| crate::device::DevicePreferences::workspace(cx))
            .expect("the arrangement is kept");
        let machines: Vec<PairedHost> = ["studio", "attic", "lab", "kiln"]
            .into_iter()
            .map(|id| saved(id, Some("home"), false))
            .collect();
        let order: Vec<String> = members(&Device {
            saved: &machines,
            preference: Some(&workspace),
            last_host_id: None,
            local: false,
            local_machine_id: None,
            local_group_id: None,
            fixed_machine: false,
        })
        .iter()
        .map(|member| member.key().name().to_owned())
        .collect();
        assert_eq!(order, ["studio", "attic", "lab", "kiln"]);
        let collapsed = |id: &str| {
            cx.update(|cx| {
                crate::device::DevicePreferences::host_collapsed(&HostKey::Remote(id.into()), cx)
            })
        };
        assert!(collapsed("kiln"));
        assert!(!collapsed("attic"));
    }
}
