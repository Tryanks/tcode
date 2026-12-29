use serde_json::{Value, json};
use tcode_client::pairing::{PairInvite, PairedHost, pair_url, parse_pair_url};
use tcode_protocol::{GroupAction, HostingAction, HostingState};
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

fn pair(link: &str, dev: &DeviceIdentity) -> PairedHost {
    let invite: PairInvite = parse_pair_url(link).unwrap();
    let paired = common::pair_local(&invite, dev).unwrap();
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
fn a_device_paired_with_one_member_reaches_every_member_and_outlives_the_first() {
    let (headless_dir, desktop_dir, early_dir) = (dir("headless"), dir("desktop"), dir("early"));
    let (headless, _hs) = machine(&headless_dir, "Docker");
    let window = device(&desktop_dir, "Desktop window");
    let (desktop, _ds) = machine(&desktop_dir, "Desktop");
    let early = device(&early_dir, "Early phone");
    pair(&headless.new_invitation().url(), &early);
    let outstanding = parse_pair_url(&headless.new_invitation().url()).unwrap();

    let created = group(
        &headless,
        GroupAction::Create {
            name: "Home".into(),
        },
    );
    let home = created.group.unwrap();
    assert_eq!(home.machines.len(), 1);
    assert!(home.machines[0].this_machine);
    let link = headless.invitation().unwrap().0.url();
    let offered = parse_pair_url(&link).unwrap();
    assert_eq!(offered.group, Some(home.id.clone()));
    assert_ne!(offered.secret, outstanding.secret);
    let earlier = pair_url(&PairInvite {
        group: Some(home.id.clone()),
        ..outstanding
    });
    assert!(
        desktop
            .hosting(HostingAction::Group(GroupAction::Join {
                link: earlier,
                address: Some("127.0.0.1".into()),
                access: None,
            }))
            .is_err()
    );

    let saved_changes = tcode_traverse::hosts::watch(&desktop_dir.0);
    let joined = group(
        &desktop,
        GroupAction::Join {
            link,
            address: Some("127.0.0.1".into()),
            access: None,
        },
    );
    assert_eq!(joined.group.as_ref().unwrap().machines.len(), 2);
    assert_eq!(state(&headless).group.unwrap().machines.len(), 2);
    assert!(admits(&headless, &window) && !admits(&desktop, &window) && admits(&desktop, &early));
    let from_window = saved(&window, &headless);
    assert_eq!(
        (
            from_window.groups.first().map(|group| group.id.as_str()),
            from_window.groups.first().map(|group| group.name.as_str())
        ),
        (Some(home.id.as_str()), Some("Home"))
    );
    assert!(saved_changes.try_recv().is_ok());
    let client = tcode_traverse::connect(&from_window, &window);
    wait_state(&client, up);
    client.to_host.close();

    let phone_dir = dir("phone");
    let phone = device(&phone_dir, "Phone");
    let paired = pair(&desktop.new_invitation().url(), &phone);
    assert_eq!(
        (
            paired.name.as_str(),
            paired.groups.first().map(|group| group.id.as_str()),
            paired.groups.first().map(|group| group.name.as_str())
        ),
        ("Desktop", Some(home.id.as_str()), Some("Home"))
    );
    assert!(admits(&desktop, &phone));
    eventually(&headless, "the headless machine admit the phone", || {
        admits(&headless, &phone)
    });
    let to_headless = tcode_traverse::connect(&saved(&phone, &headless), &phone);
    wait_state(&to_headless, up);
    to_headless.to_host.close();

    group(&headless, GroupAction::Leave);
    assert!(state(&headless).group.is_none());
    assert!(
        admits(&headless, &phone),
        "leaving keeps directly paired devices"
    );
    eventually(&desktop, "desktop see headless leave", || {
        state(&desktop).group.unwrap().machines.len() == 1
    });
    headless.shutdown();
    let to_desktop = tcode_traverse::connect(&saved(&phone, &desktop), &phone);
    wait_state(&to_desktop, up);
    to_desktop.to_host.close();

    let second_dir = dir("second-phone");
    let second = device(&second_dir, "Second phone");
    pair(&desktop.new_invitation().url(), &second);
    assert!(admits(&desktop, &second));
    desktop.shutdown();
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
            link: desk.new_invitation().url(),
            address: None,
            access: None,
        }))
        .unwrap_err();
    assert_eq!(
        error.message,
        "could not find that machine from its invitation; enter its IP address"
    );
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
    group(
        &nas,
        GroupAction::Join {
            link: desk.new_invitation().url(),
            address: Some("127.0.0.1".into()),
            access: None,
        },
    );
    let phone = device(&phone_dir, "Phone");
    pair(&desk.new_invitation().url(), &phone);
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
    group(
        &laptop,
        GroupAction::Join {
            link: desk.new_invitation().url(),
            address: Some("127.0.0.1".into()),
            access: None,
        },
    );
    let phone_dir = dir("leave-phone");
    let phone = device(&phone_dir, "Phone");
    pair(&desk.new_invitation().url(), &phone);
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
    group(
        &old,
        GroupAction::Join {
            link: desk.new_invitation().url(),
            address: Some("127.0.0.1".into()),
            access: None,
        },
    );
    let phone = device(&phone_dir, "Phone");
    pair(&desk.new_invitation().url(), &phone);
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
fn a_desktop_joins_together_with_its_own_window() {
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
    group(
        &desk,
        GroupAction::Join {
            link: nas.new_invitation().url(),
            address: Some("127.0.0.1".into()),
            access: None,
        },
    );
    let desk_id = desk.endpoint_id();
    let devices = state(&nas).group.unwrap().devices;
    assert!(
        devices
            .iter()
            .any(|device| device.window && device.brought_by.as_deref() == Some(desk_id.as_str())),
        "{devices:?}"
    );
}
