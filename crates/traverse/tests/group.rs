mod common;
use common::{TestDir, next, silent_mux, start_host, up, wait_state};
use tcode_client::pairing::{PairInvite, PairedHost, pair_url, parse_pair_url};
use tcode_protocol::{GroupAction, HostingAction, HostingState};
use tcode_traverse::{DeviceIdentity, TraverseHost};

fn dir(tag: &str) -> TestDir {
    TestDir::new("tcode-group", tag)
}

struct Machine {
    host: TraverseHost,
    _channels: common::SilentChannels,
}

fn machine(dir: &TestDir, name: &str) -> Machine {
    let (mux, _channels) = silent_mux();
    Machine {
        host: start_host(mux, dir, name, None),
        _channels,
    }
}

fn device(dir: &TestDir, name: &str) -> DeviceIdentity {
    let device = common::device(dir, name);
    device.set_lan_options(tcode_traverse::lan::LanOptions {
        browse: tcode_traverse::lan::Browse::Off,
        multicast_lock: None,
    });
    device
}

fn group(machine: &Machine, action: GroupAction) -> HostingState {
    machine
        .host
        .hosting(HostingAction::Group(action))
        .unwrap_or_else(|error| panic!("{error:?}"))
}

fn state(machine: &Machine) -> HostingState {
    machine.host.hosting(HostingAction::State).unwrap()
}

fn invitation(machine: &Machine) -> String {
    machine.host.new_invitation().url()
}

fn pair(link: &str, device: &DeviceIdentity) -> PairedHost {
    let invite: PairInvite = parse_pair_url(link).unwrap();
    let paired = common::pair_local(&invite, device).unwrap();
    tcode_traverse::hosts::update_hosts(device.data_dir(), |hosts| {
        tcode_client::pairing::remember_host(hosts, paired.clone());
    })
    .unwrap();
    paired
}

fn saved(device: &DeviceIdentity, machine: &Machine) -> PairedHost {
    let id = machine.host.endpoint_id();
    tcode_traverse::hosts::load_hosts(device.data_dir())
        .unwrap()
        .into_iter()
        .find(|host| host.host_id == id)
        .unwrap_or_else(|| panic!("{id} is not saved"))
}

fn eventually(machine: &Machine, what: &str, check: impl Fn() -> bool) {
    let changes = machine.host.hosting_events();
    while !check() {
        next(&changes).unwrap_or_else(|| panic!("never saw {what}"));
    }
}

fn admits(machine: &Machine, device: &DeviceIdentity) -> bool {
    let id = device.endpoint_id().to_string();
    machine.host.devices().iter().any(|record| record.id == id)
}

#[test]
fn a_device_paired_with_one_member_reaches_every_member_and_outlives_the_first() {
    let headless_dir = dir("headless");
    let headless = machine(&headless_dir, "Docker");
    let desktop_dir = dir("desktop");
    let window = device(&desktop_dir, "Desktop window");
    let desktop = machine(&desktop_dir, "Desktop");
    let early_dir = dir("early");
    let early = device(&early_dir, "Early phone");
    pair(&invitation(&headless), &early);
    let outstanding = parse_pair_url(&invitation(&headless)).unwrap();

    let created = group(
        &headless,
        GroupAction::Create {
            name: "Home".into(),
        },
    );
    let home = created.group.unwrap();
    assert_eq!(home.machines.len(), 1);
    assert!(home.machines[0].this_machine);
    let link = headless.host.invitation().unwrap().0.url();
    let offered = parse_pair_url(&link).unwrap();
    assert_eq!(offered.group, Some(home.id.clone()));
    assert_ne!(offered.secret, outstanding.secret);
    let earlier = pair_url(&PairInvite {
        group: Some(home.id.clone()),
        ..outstanding
    });
    assert!(
        desktop
            .host
            .hosting(HostingAction::Group(GroupAction::Join {
                link: earlier,
                address: Some("127.0.0.1".into()),
            }))
            .is_err(),
        "the invitation minted before the group still admits"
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
    assert!(
        admits(&headless, &window),
        "the desktop brings its own window"
    );
    assert!(
        !admits(&desktop, &window),
        "the window reaches its own machine without the network"
    );
    assert!(
        admits(&desktop, &early),
        "a device paired before the group was created is a member"
    );
    let from_window = saved(&window, &headless);
    assert_eq!(from_window.group_id.as_deref(), Some(home.id.as_str()));
    assert_eq!(from_window.group_name.as_deref(), Some("Home"));
    assert!(
        saved_changes.try_recv().is_ok(),
        "the window hears of the group's machines as they are saved"
    );
    let client = tcode_traverse::connect(&from_window, &window);
    wait_state(&client, up);
    client.to_host.close();

    let phone_dir = dir("phone");
    let phone = device(&phone_dir, "Phone");
    let paired = pair(&invitation(&desktop), &phone);
    assert_eq!(paired.name, "Desktop");
    assert_eq!(paired.group_id.as_deref(), Some(home.id.as_str()));
    assert_eq!(paired.group_name.as_deref(), Some("Home"));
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
        "a machine that leaves keeps its devices as directly paired"
    );
    eventually(
        &desktop,
        "the desktop see the headless machine leave",
        || state(&desktop).group.unwrap().machines.len() == 1,
    );
    headless.host.shutdown();
    let to_desktop = tcode_traverse::connect(&saved(&phone, &desktop), &phone);
    wait_state(&to_desktop, up);
    to_desktop.to_host.close();

    let second_dir = dir("second-phone");
    let second = device(&second_dir, "Second phone");
    pair(&invitation(&desktop), &second);
    assert!(admits(&desktop, &second));
    desktop.host.shutdown();
}
