use serde_json::{Value, json};
use tcode_client::pairing::{PairInvite, PairedHost, pair_url, parse_pair_url};
use tcode_protocol::{GroupAction, HostingAction, HostingState, MachineRoles};
use tcode_traverse::group::{ALPN_GROUP, MAX_GROUP_LINE};
use tcode_traverse::{DeviceIdentity, TraverseHost, wire};

use crate::common::{
    self, Silent, TestDir, next, offline_device as device, silent_host, start_host, up, wait_state,
};
use crate::real_host::{machine_key, raw};

fn dir(tag: &str) -> TestDir {
    TestDir::new("tcode-group", tag)
}

fn machine(dir: &TestDir, name: &str) -> (TraverseHost, Silent) {
    let silent = silent_host();
    let host = start_host(silent.mux.clone(), dir, name, None);
    (host, silent)
}

fn group(host: &TraverseHost, action: GroupAction) -> HostingState {
    host.hosting(HostingAction::Group(action))
        .unwrap_or_else(|e| panic!("{e:?}"))
}

fn state(host: &TraverseHost) -> HostingState {
    host.hosting(HostingAction::State).unwrap()
}

fn group_in(host: &TraverseHost, group: &str, action: GroupAction) {
    host.hosting(HostingAction::InGroup {
        group: group.into(),
        action,
    })
    .unwrap();
}

fn join(host: &TraverseHost, link: String) -> HostingState {
    group(
        host,
        GroupAction::Join {
            link,
            address: Some("127.0.0.1".into()),
            access: None,
        },
    )
}

fn groups_of(host: &PairedHost) -> Vec<(&str, &str)> {
    host.groups
        .iter()
        .map(|group| (group.id.as_str(), group.name.as_str()))
        .collect()
}

fn pair_link(link: &str, dev: &DeviceIdentity) -> PairedHost {
    pair(&parse_pair_url(link).unwrap(), dev)
}

fn pair(invite: &PairInvite, dev: &DeviceIdentity) -> PairedHost {
    let paired = common::pair_local(invite, dev).unwrap();
    tcode_traverse::hosts::update_hosts(dev.data_dir(), |h| {
        tcode_client::pairing::remember_host(h, paired.clone())
    })
    .unwrap();
    paired
}

fn saved(dev: &DeviceIdentity, host: &TraverseHost) -> PairedHost {
    let id = host.endpoint_id();
    tcode_traverse::hosts::load_hosts(dev.data_dir())
        .unwrap()
        .into_iter()
        .find(|h| h.host_id == id)
        .unwrap()
}

fn eventually(host: &TraverseHost, what: &str, check: impl Fn() -> bool) {
    let changes = host.hosting_events();
    while !check() {
        next(&changes).unwrap_or_else(|| panic!("never saw {what}"));
    }
}

fn admits(host: &TraverseHost, dev: &DeviceIdentity) -> bool {
    let id = dev.endpoint_id().to_string();
    host.devices().iter().any(|r| r.id == id)
}

#[test]
fn a_device_paired_through_one_member_reaches_every_member_while_the_group_brings_it() {
    let (headless_dir, desktop_dir, early_dir) = (dir("headless"), dir("desktop"), dir("early"));
    let (headless, _hs) = machine(&headless_dir, "Docker");
    let window = device(&desktop_dir, "Desktop window");
    let (desktop, _ds) = machine(&desktop_dir, "Desktop");
    let early = device(&early_dir, "Early phone");
    pair(&common::invite(&headless), &early);

    let created = group(
        &headless,
        GroupAction::Create {
            name: "Home".into(),
        },
    );
    let home = created.group.unwrap();
    assert_eq!(home.machines.len(), 1);
    assert!(home.machines[0].this_machine);
    let machine_only = PairInvite {
        group: Some(home.id.clone()),
        ..common::invite(&headless)
    };
    let link = common::invite_to_group(&headless);
    assert_eq!(parse_pair_url(&link).unwrap().group, Some(home.id.clone()));
    assert!(
        desktop
            .hosting(HostingAction::Group(GroupAction::Join {
                link: pair_url(&machine_only),
                address: Some("127.0.0.1".into()),
                access: None,
            }))
            .is_err(),
        "an invitation for the machine alone opens no group"
    );

    let saved_changes = tcode_traverse::hosts::watch(&desktop_dir.0);
    let joined = join(&desktop, link);
    assert_eq!(joined.group.as_ref().unwrap().machines.len(), 2);
    assert_eq!(state(&headless).group.unwrap().machines.len(), 2);
    assert!(admits(&headless, &window) && !admits(&desktop, &window) && admits(&desktop, &early));
    let from_window = saved(&window, &headless);
    assert_eq!(groups_of(&from_window), [(home.id.as_str(), "Home")]);
    assert!(saved_changes.try_recv().is_ok());
    let client = tcode_traverse::connect(&from_window, &window);
    wait_state(&client, up);
    client.to_host.close();

    let phone_dir = dir("phone");
    let phone = device(&phone_dir, "Phone");
    let paired = pair_link(&common::invite_to_group(&desktop), &phone);
    assert_eq!(paired.name, "Desktop");
    assert_eq!(groups_of(&paired), [(home.id.as_str(), "Home")]);
    assert!(admits(&desktop, &phone));
    eventually(&headless, "the headless machine admit the phone", || {
        admits(&headless, &phone)
    });
    let to_headless = tcode_traverse::connect(&saved(&phone, &headless), &phone);
    wait_state(&to_headless, up);
    to_headless.to_host.close();

    group(&headless, GroupAction::Leave);
    assert!(state(&headless).groups.is_empty());
    assert!(
        admits(&headless, &early) && !admits(&headless, &phone) && !admits(&headless, &window),
        "only the device paired with this machine stays"
    );
    eventually(&desktop, "desktop see headless leave", || {
        state(&desktop).group.unwrap().machines.len() == 1
    });
    headless.shutdown();
    let to_desktop = tcode_traverse::connect(&saved(&phone, &desktop), &phone);
    wait_state(&to_desktop, up);
    to_desktop.to_host.close();
    desktop.shutdown();
}

#[test]
fn a_device_of_one_group_learns_nothing_of_the_machine_s_other_group() {
    let (desk_dir, nas_dir, den_dir) = (dir("iso-desk"), dir("iso-nas"), dir("iso-den"));
    let (desk, _ds) = machine(&desk_dir, "Desk");
    let (nas, _ns) = machine(&nas_dir, "NAS");
    let (den, _es) = machine(&den_dir, "Den");
    let create = |name: &str| {
        let groups = group(&desk, GroupAction::Create { name: name.into() }).groups;
        groups
            .into_iter()
            .find(|group| group.name == name)
            .unwrap()
            .id
    };
    let (home, work) = (create("Home"), create("Work"));
    join(&nas, common::group_invitation(&desk, &home));
    join(&den, common::group_invitation(&desk, &work));

    let phone_dir = dir("iso-phone");
    let phone = device(&phone_dir, "Phone");
    let paired = pair_link(&common::group_invitation(&desk, &home), &phone);
    eventually(&nas, "the NAS admit the phone", || admits(&nas, &phone));
    let work_devices = |host: &TraverseHost| {
        let groups = state(host).groups;
        groups
            .into_iter()
            .find(|group| group.id == work)
            .unwrap()
            .devices
    };
    assert!(work_devices(&desk).is_empty() && !admits(&den, &phone));
    let known = tcode_traverse::hosts::load_hosts(phone.data_dir()).unwrap();
    assert!(known.iter().all(|host| host.host_id != den.endpoint_id()));

    let transport = tcode_traverse::connect(&paired, &phone);
    wait_state(&transport, up);
    let ask = |id: u64, action: HostingAction| {
        let line = json!({"id": id, "payload": {"type": "query",
            "content": {"type": "hosting", "content": {"action": action}}}});
        transport.to_host.send_blocking(line.to_string()).unwrap();
        loop {
            let reply: Value = serde_json::from_str(&next(&transport.from_host).unwrap()).unwrap();
            if reply["content"]["id"] == id {
                return reply["content"]["result"].clone();
            }
        }
    };
    let seen = ask(1, HostingAction::State)["Ok"]["content"]["groups"].clone();
    assert_eq!(seen.as_array().unwrap().len(), 1, "{seen}");
    assert_eq!(seen[0]["id"], home.as_str());
    let rename = |group: &str| HostingAction::InGroup {
        group: group.into(),
        action: GroupAction::Rename {
            name: "Phone's".into(),
        },
    };
    assert!(ask(2, rename(&work)).get("Err").is_some());
    assert!(ask(3, rename(&home)).get("Ok").is_some());
    let names: Vec<_> = state(&desk).groups.into_iter().map(|g| g.name).collect();
    assert_eq!(names, ["Phone's", "Work"]);
    transport.to_host.close();

    desk.hosting(HostingAction::InGroup {
        group: home,
        action: GroupAction::Leave,
    })
    .unwrap();
    assert!(!admits(&desk, &phone));
    assert_eq!(state(&desk).groups[0].id, work);
}

#[test]
fn a_group_s_invitation_shows_on_every_member_until_it_is_used_or_replaced() {
    let (desk_dir, nas_dir, phone_dir) = (dir("inv-desk"), dir("inv-nas"), dir("inv-phone"));
    let (desk, _ds) = machine(&desk_dir, "Desk");
    let (nas, _ns) = machine(&nas_dir, "NAS");
    group(
        &desk,
        GroupAction::Create {
            name: "Home".into(),
        },
    );
    join(&nas, common::invite_to_group(&desk));
    let shown = |host: &TraverseHost| {
        let invitation = state(host).groups.swap_remove(0).invitation?;
        Some((invitation.by, invitation.url))
    };

    let link = common::invite_to_group(&desk);
    eventually(&nas, "the desk's invitation", || {
        shown(&nas) == Some((desk.endpoint_id(), link.clone()))
    });
    let refused = nas
        .hosting(HostingAction::Group(GroupAction::RevokeInvitation))
        .unwrap_err();
    assert!(refused.message.contains("Desk"), "{}", refused.message);
    assert!(shown(&desk).is_some());

    let phone = device(&phone_dir, "Phone");
    pair_link(&link, &phone);
    assert_eq!(shown(&desk), None);
    eventually(&nas, "the used invitation go", || shown(&nas).is_none());

    common::invite_to_group(&desk);
    eventually(&nas, "the desk's next invitation", || shown(&nas).is_some());
    let newer = common::invite_to_group(&nas);
    eventually(&desk, "the NAS's newer invitation", || {
        shown(&desk) == Some((nas.endpoint_id(), newer.clone()))
    });
    assert_eq!(shown(&nas), Some((nas.endpoint_id(), newer)));
}

#[test]
fn two_linked_machines_share_no_device_until_they_become_a_group() {
    let (desk_dir, nas_dir, phone_dir) = (dir("link-desk"), dir("link-nas"), dir("link-phone"));
    let (desk, _ds) = machine(&desk_dir, "Desk");
    let (nas, _ns) = machine(&nas_dir, "NAS");
    let phone = device(&phone_dir, "Phone");
    pair(&common::invite(&desk), &phone);
    let link = |from: &TraverseHost, to: &TraverseHost| {
        from.hosting(HostingAction::Link {
            link: to.new_invitation().unwrap().url(),
            address: Some("127.0.0.1".into()),
        })
        .unwrap()
        .groups
        .swap_remove(0)
    };

    let linked = link(&nas, &desk);
    assert!(linked.direct && linked.machines.len() == 2);
    let on_desk = state(&desk).groups.swap_remove(0);
    assert!(on_desk.direct && on_desk.id == linked.id && on_desk.devices.is_empty());
    assert!(!admits(&nas, &phone));
    group_in(&nas, &linked.id, GroupAction::Leave);
    eventually(&desk, "the desk drop the link", || {
        state(&desk).groups.is_empty()
    });

    let linked = link(&nas, &desk);
    group_in(
        &nas,
        &linked.id,
        GroupAction::Promote {
            name: "Home".into(),
        },
    );
    eventually(&nas, "the desk bring its phone", || admits(&nas, &phone));
    for host in [&desk, &nas] {
        let home = state(host).group.unwrap();
        assert_eq!((home.id, home.name), (linked.id.clone(), "Home".into()));
    }
}

#[test]
fn a_closed_machine_listens_only_while_something_needs_it() {
    let desk_dir = dir("needs");
    let silent = silent_host();
    let desk = TraverseHost::start(
        silent.mux.clone(),
        tcode_traverse::HostConfig {
            host_name: "Desk".into(),
            data_dir: desk_dir.0.clone(),
            traverse: Vec::new(),
            open_by_default: false,
            bind_port: None,
        },
    )
    .unwrap();
    let running = || {
        desk.settle().unwrap();
        desk.is_running()
    };
    let access = |roles| desk.hosting(HostingAction::SetAccess(roles)).unwrap();
    let closed = state(&desk).roles.unwrap();
    assert!(closed.invisible && !running());

    desk.new_invitation().unwrap();
    assert!(running());
    desk.hosting(HostingAction::RevokeInvitation).unwrap();
    assert!(!running());

    group(
        &desk,
        GroupAction::Create {
            name: "Home".into(),
        },
    );
    assert!(running());
    access(MachineRoles::fresh());
    group(&desk, GroupAction::Leave);
    assert!(running());
    access(closed);
    assert!(!running());
}

#[test]
fn joining_without_an_address_where_no_lookup_finds_one_asks_for_the_address() {
    let (desk_dir, nas_dir) = (dir("no-addr-desk"), dir("no-addr-nas"));
    let (desk, _ds) = machine(&desk_dir, "Desk");
    let (nas, _ns) = machine(&nas_dir, "NAS");
    group(
        &desk,
        GroupAction::Create {
            name: "Home".into(),
        },
    );
    let error = nas
        .hosting(HostingAction::Group(GroupAction::Join {
            link: common::invite_to_group(&desk),
            address: None,
            access: None,
        }))
        .unwrap_err();
    assert_eq!(error.code, tcode_client::machines::MACHINE_UNREACHABLE);
    assert!(state(&nas).group.is_none());
}

#[test]
fn a_lost_device_removed_on_one_member_is_refused_by_every_member() {
    let (desk_dir, nas_dir, phone_dir) = (dir("lost-desk"), dir("lost-nas"), dir("lost-phone"));
    let (desk, _ds) = machine(&desk_dir, "Desk");
    let (nas, _ns) = machine(&nas_dir, "NAS");
    group(
        &desk,
        GroupAction::Create {
            name: "Home".into(),
        },
    );
    join(&nas, common::invite_to_group(&desk));
    let phone = device(&phone_dir, "Phone");
    pair_link(&common::invite_to_group(&desk), &phone);
    eventually(&nas, "the NAS admit the phone", || admits(&nas, &phone));

    nas.hosting(HostingAction::RevokeDevice(phone.endpoint_id().to_string()))
        .unwrap();
    assert!(!admits(&nas, &phone));
    eventually(&desk, "the desk drop the phone", || !admits(&desk, &phone));
    let to_desk = tcode_traverse::connect(&saved(&phone, &desk), &phone);
    common::wait_rejected(
        &to_desk,
        tcode_client::ConnectionFailure::AuthenticationRejected,
    );
    to_desk.to_host.close();
}

#[test]
fn leaving_while_a_member_is_offline_reaches_it_when_it_returns() {
    let (desk_dir, laptop_dir) = (dir("leave-desk"), dir("leave-laptop"));
    let (desk, desk_mux) = machine(&desk_dir, "Desk");
    let (laptop, _ls) = machine(&laptop_dir, "Laptop");
    group(
        &desk,
        GroupAction::Create {
            name: "Home".into(),
        },
    );
    join(&laptop, common::invite_to_group(&desk));
    let phone_dir = dir("leave-phone");
    let phone = device(&phone_dir, "Phone");
    pair_link(&common::invite_to_group(&desk), &phone);
    eventually(&laptop, "the laptop admit the phone", || {
        admits(&laptop, &phone)
    });
    let laptop_id = laptop.endpoint_id();
    desk.shutdown();
    drop(desk_mux);

    laptop
        .hosting(HostingAction::RevokeDevice(phone.endpoint_id().to_string()))
        .unwrap();
    group(&laptop, GroupAction::Leave);
    assert!(state(&laptop).group.is_none());

    let (desk, _ds) = machine(&desk_dir, "Desk");
    eventually(&desk, "the desk hear the laptop left", || {
        state(&desk)
            .group
            .unwrap()
            .machines
            .iter()
            .all(|machine| machine.id != laptop_id)
    });
    assert!(
        !admits(&desk, &phone),
        "a revocation made just before leaving still reaches the group"
    );
    desk.shutdown();
    laptop.shutdown();
}

fn as_older_machine(from: &iroh::Endpoint, to: &TraverseHost, line: Value) -> Value {
    let addr = iroh::EndpointAddr::from_parts(
        to.endpoint_id().parse().unwrap(),
        [iroh::TransportAddr::Ip(std::net::SocketAddr::from((
            std::net::Ipv4Addr::LOCALHOST,
            to.addr().port,
        )))],
    );
    tcode_traverse::block_on(async {
        let connection = from.connect(addr, ALPN_GROUP).await.unwrap();
        let (mut send, recv) = connection.open_bi().await.unwrap();
        send.write_all(format!("{line}\n").as_bytes())
            .await
            .unwrap();
        send.finish().unwrap();
        let mut reader = wire::reader(recv);
        let reply = wire::read_line(&mut reader, MAX_GROUP_LINE)
            .await
            .unwrap()
            .unwrap();
        connection.close(0_u32.into(), b"done");
        serde_json::from_str(&reply).unwrap()
    })
}

#[test]
fn an_older_machine_removed_with_a_device_hears_the_device_first_and_its_removal_above_its_own_refresh()
 {
    let (desk_dir, old_dir, phone_dir) = (dir("older-desk"), dir("older-old"), dir("older-phone"));
    let (desk, _ds) = machine(&desk_dir, "Desk");
    let (old, _os) = machine(&old_dir, "Old");
    group(
        &desk,
        GroupAction::Create {
            name: "Home".into(),
        },
    );
    join(&old, common::invite_to_group(&desk));
    let phone = device(&phone_dir, "Phone");
    pair_link(&common::invite_to_group(&desk), &phone);
    let (old_id, phone_id) = (old.endpoint_id(), phone.endpoint_id().to_string());
    let home = state(&desk).group.unwrap().id;
    old.shutdown();
    group(
        &desk,
        GroupAction::RemoveMachineAndDevices {
            machine: old_id.clone(),
            devices: vec![phone_id.clone()],
        },
    );

    let entry = |state: &str, counter: u64, by: &str| json!({"state": state, "counter": counter, "by": by, "changed_unix": 1});
    let sync = |phone: Value| {
        json!({"type": "sync", "state": {"id": home, "name": "Home",
            "machines": [{"id": old_id, "name": "Old", "entry": entry("member", 50, &old_id)}],
            "devices": [{"id": phone_id, "name": "Phone", "entry": phone}]}})
    };
    let as_old = raw(machine_key(&old_dir));

    let first = as_older_machine(&as_old, &desk, sync(entry("member", 50, &old_id)));
    assert_eq!(
        first["state"]["machines"],
        json!([]),
        "an older machine forgets its group before it drops devices told with its removal"
    );
    let told = first["state"]["devices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|device| device["id"] == phone_id.as_str())
        .unwrap()["entry"]
        .clone();
    assert_eq!(told["state"], "removed");
    assert!(told["counter"].as_u64().unwrap() > 50);

    let second = as_older_machine(&as_old, &desk, sync(told));
    let removed = &second["state"]["machines"][0];
    assert_eq!(removed["id"], old_id.as_str());
    assert_eq!(removed["entry"]["state"], "removed");
    assert!(removed["entry"]["counter"].as_u64().unwrap() > 50);
    tcode_traverse::block_on(as_old.close());
    desk.shutdown();
}

#[test]
fn a_desktop_joins_leaves_and_returns_together_with_its_own_window() {
    let (nas_dir, desk_dir) = (dir("window-nas"), dir("window-desk"));
    let (nas, _ns) = machine(&nas_dir, "NAS");
    let (desk, _ds) = machine(&desk_dir, "Desk");
    group(
        &nas,
        GroupAction::Create {
            name: "Home".into(),
        },
    );
    desk.set_own_interfaces(tcode_protocol::OwnInterfaces {
        window: true,
        browser: false,
    });
    join(&desk, common::invite_to_group(&nas));
    let desk_id = desk.endpoint_id();
    let brings_window = || {
        let devices = state(&nas).group.unwrap().devices;
        devices
            .iter()
            .any(|device| device.window && device.brought_by.as_deref() == Some(desk_id.as_str()))
    };
    let reachable = || {
        let saved = tcode_traverse::hosts::load_hosts(&desk_dir.0).unwrap();
        saved.iter().any(|host| host.host_id == nas.endpoint_id())
    };
    assert!(brings_window() && reachable());

    group(&desk, GroupAction::Leave);
    eventually(&nas, "the window leave with its machine", || {
        !brings_window()
    });
    assert!(!reachable());

    join(&desk, common::invite_to_group(&nas));
    eventually(&nas, "the window return with its machine", brings_window);
    assert!(reachable());
}
