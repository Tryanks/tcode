use tcode_client::pairing::{PairInvite, PairedHost, pair_url, parse_pair_url};
use tcode_protocol::{GroupAction, HostingAction, HostingState};
use tcode_traverse::{DeviceIdentity, TraverseHost};

use crate::common::{
    self, Silent, TestDir, next, offline_device as device, silent_host, start_host, up, wait_state,
};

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
                address: Some("127.0.0.1".into())
            }))
            .is_err()
    );

    let saved_changes = tcode_traverse::hosts::watch(&desktop_dir.0);
    let joined = group(
        &desktop,
        GroupAction::Join {
            link,
            address: Some("127.0.0.1".into()),
        },
    );
    assert_eq!(joined.group.as_ref().unwrap().machines.len(), 2);
    assert_eq!(state(&headless).group.unwrap().machines.len(), 2);
    assert!(admits(&headless, &window) && !admits(&desktop, &window) && admits(&desktop, &early));
    let from_window = saved(&window, &headless);
    assert_eq!(
        (
            from_window.group_id.as_deref(),
            from_window.group_name.as_deref()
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
            paired.group_id.as_deref(),
            paired.group_name.as_deref()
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
        },
    );
    let laptop_id = laptop.endpoint_id();
    desk.shutdown();
    drop(desk_mux);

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
    desk.shutdown();
    laptop.shutdown();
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
