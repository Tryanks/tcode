use crate::test_frames::{Driver, TestPage};
use tcode_protocol::{
    GroupDeviceAccess, GroupDeviceInfo, GroupInvitation, Hidden, HostingAction, Inbound,
};

use super::*;
use crate::remote::tests::{PageHost, group_of, home};
use crate::test_frames::{assert_shown, click, draw_settled};

fn mount<'a>(host: &PageHost, state: HostingState, cx: &'a mut TestPage) -> &'a mut Driver {
    host.mount(
        |store, cx| cx.model(|cx| GroupSection::new(store, super::super::spaces::for_store, cx)),
        state,
        cx,
    )
}

fn in_groups(groups: Vec<GroupInfo>) -> HostingState {
    HostingState { groups, ..home() }
}

fn device(id: &str, brought_by: Option<&str>, window: bool) -> GroupDeviceInfo {
    GroupDeviceInfo {
        id: id.into(),
        name: id.into(),
        platform: None,
        brought_by: brought_by.map(str::to_owned),
        window,
    }
}

fn in_group(group: &str, action: GroupAction) -> HostingAction {
    HostingAction::InGroup {
        group: group.into(),
        action,
    }
}

fn choose_menu(menu: &'static str, item: usize, cx: &mut Driver) {
    click(cx, menu);
    draw_settled(cx);
    for _ in 0..item {
        cx.keys("down");
    }
    cx.keys("enter");
    draw_settled(cx);
}

const REMOVE: usize = 3;

#[test]
fn removing_a_machine_removes_the_devices_checked_with_it() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::of_another_machine(cx);
    let cx = mount(
        &host,
        in_groups(vec![GroupInfo {
            devices: vec![
                device("phone", Some("studio"), false),
                device("studio-window", Some("studio"), true),
                device("laptop", Some("home"), false),
                device("tablet", None, false),
            ],
            ..group_of("desk", &["home", "studio"])
        }]),
        cx,
    );

    choose_menu("group-machine-menu-studio", REMOVE, cx);
    click(cx, "group-remove-device-studio-window");
    click(cx, "group-remove-device-tablet");
    click(cx, "group-remove-machine-ok");
    assert_eq!(
        host.asked(),
        [in_group(
            "desk",
            GroupAction::RemoveMachineAndDevices {
                machine: "studio".into(),
                devices: vec!["phone".into(), "tablet".into()],
            }
        )],
        "the devices it brought start checked, and the list sent is what is checked when confirmed"
    );
}

#[test]
fn removing_a_machine_does_not_offer_the_acting_machines_own_window() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::of_another_machine(cx);
    let cx = mount(
        &host,
        in_groups(vec![GroupInfo {
            devices: vec![
                device("home-window", Some("home"), true),
                device("studio-window", Some("studio"), true),
                device("desktop", Some("home"), false),
            ],
            ..group_of("desk", &["home", "studio"])
        }]),
        cx,
    );

    choose_menu("group-machine-menu-studio", REMOVE, cx);
    assert!(cx.bounds("group-remove-device-home-window").is_none());
    assert_shown(
        cx,
        &[
            "group-remove-device-studio-window",
            "group-remove-device-desktop",
        ],
    );
}

#[test]
fn the_group_page_of_a_machine_this_device_lost_says_why_rather_than_hosting_off() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let PageHost(host) = PageHost::of_another_machine(cx);
    host.link
        .set_connection_state(tcode_client::ConnectionState::Reconnecting {
            attempt: 1,
            reason: Some(tcode_client::ConnectionFailure::AccessClosed),
        });
    host.poll();
    cx.flush();
    cx.update(|cx| {
        assert!(super::super::spaces::for_store(&host.store, cx).is_none());
        assert_eq!(
            super::super::spaces::unavailable_line(&host.store, cx).as_ref(),
            tr!("remote.failure.closed_hint")
        );
    });
}

#[test]
fn another_machines_group_page_does_not_call_that_machine_this_one() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::of_another_machine(cx);
    let cx = mount(
        &host,
        in_groups(vec![group_of("desk", &["home", "studio"])]),
        cx,
    );
    assert_shown(cx, &["group-machine-home"]);
    for absent in [
        "group-machine-this-home",
        "group-choice",
        "group-leave",
        "group-create",
        "group-join",
    ] {
        assert!(cx.bounds(absent).is_none(), "`{absent}` is its own");
    }
}

#[test]
fn a_choice_is_made_for_the_selected_group_and_keeps_its_own_values() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::own_page(cx);
    let custom = MachineRoles {
        inbound: Inbound::ReadOnly,
        view_only: true,
        ..MachineRoles::fresh()
    };
    let state = |access| {
        in_groups(vec![
            group_of("desk", &["home", "studio"]),
            GroupInfo {
                access: Some(access),
                ..group_of("lab", &["home", "rack"])
            },
        ])
    };
    let customised = GroupAccess {
        choice: GroupChoice::Custom,
        custom: Some(custom),
    };
    let cx = mount(&host, state(customised), cx);
    click(cx, "group-chip-lab");
    draw_settled(cx);
    assert_shown(cx, &["group-machine-rack"]);

    click(cx, "group-choice");
    click(cx, "group-choice-closed");
    let closed = GroupAccess {
        choice: GroupChoice::Closed,
        custom: Some(custom),
    };
    assert_eq!(
        host.asked(),
        [in_group("lab", GroupAction::SetAccess(closed))]
    );

    host.say(state(closed), cx);
    assert_shown(cx, &["group-machine-closed-home"]);
    click(cx, "group-choice");
    click(cx, "group-choice-custom");
    assert_eq!(
        host.asked(),
        [in_group("lab", GroupAction::SetAccess(customised))]
    );
}

#[test]
fn a_first_custom_choice_starts_from_an_opened_default() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::own_page(cx);
    let default = MachineRoles {
        invisible: true,
        view_only: true,
        ..MachineRoles::fresh()
    };
    let cx = mount(
        &host,
        HostingState {
            roles: Some(default),
            ..in_groups(vec![group_of("desk", &["home", "studio"])])
        },
        cx,
    );
    click(cx, "group-choice");
    click(cx, "group-choice-custom");
    draw_settled(cx);
    assert_eq!(
        host.asked(),
        [in_group(
            "desk",
            GroupAction::SetAccess(GroupAccess {
                choice: GroupChoice::Custom,
                custom: Some(MachineRoles {
                    invisible: false,
                    ..default
                }),
            })
        )]
    );
    assert_shown(cx, &["group-custom-block"]);
}

#[test]
fn a_direct_link_is_no_group() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::own_page(cx);
    let cx = mount(
        &host,
        in_groups(vec![GroupInfo {
            direct: true,
            ..group_of("link", &["home", "studio"])
        }]),
        cx,
    );
    assert_shown(cx, &["group-create", "group-join"]);
    assert!(cx.bounds("group-detail").is_none());
}

#[test]
fn an_invitation_another_member_issued_is_not_revoked_on_this_machine() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::own_page(cx);
    let state = |by: &str| {
        in_groups(vec![GroupInfo {
            invitation: Some(GroupInvitation {
                url: "tcode://pair?invitation".into(),
                expires_in_secs: 600,
                by: by.into(),
            }),
            ..group_of("desk", &["home", "studio"])
        }])
    };
    let cx = mount(&host, state("studio"), cx);
    assert_shown(cx, &["remote-invitation"]);
    click(cx, "group-invitation-revoke");
    assert_eq!(host.asked(), []);

    host.say(state("home"), cx);
    click(cx, "group-invitation-revoke");
    assert_eq!(
        host.asked(),
        [in_group("desk", GroupAction::RevokeInvitation)]
    );
}

#[test]
fn a_machine_closed_to_a_group_with_no_open_member_issues_the_invitation_itself() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::own_page(cx);
    let closed = in_groups(vec![GroupInfo {
        access: Some(GroupAccess {
            choice: GroupChoice::Closed,
            custom: None,
        }),
        ..group_of("desk", &["home", "studio"])
    }]);
    let cx = mount(&host, closed, cx);
    click(cx, "group-invitation-create");
    assert_eq!(host.asked(), [in_group("desk", GroupAction::NewInvitation)]);
}

#[test]
fn a_machine_that_knows_one_group_is_asked_in_its_own_words() {
    let cx = &mut crate::test_frames::TestPage::new();
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::of_another_machine(cx);
    let mut group = group_of("desk", &["home", "studio"]);
    group.machines[1].device_access = None;
    group.machines[1].hidden = Some(Hidden::No);
    group.device_access = GroupDeviceAccess::Operate;
    group.devices = vec![device("phone", None, false)];
    let cx = mount(
        &host,
        HostingState {
            group: Some(group),
            ..home()
        },
        cx,
    );
    assert_shown(cx, &["group-machine-studio"]);
    for unknown in ["group-rename", "group-invitation-create"] {
        assert!(cx.bounds(unknown).is_none(), "`{unknown}`");
    }
    click(cx, "group-device-remove-phone");
    cx.keys("enter");
    draw_settled(cx);
    assert_eq!(host.asked(), [HostingAction::RevokeDevice("phone".into())]);
}

#[test]
fn update_all_in_a_group_asks_only_the_machines_that_can_act_on_it() {
    let cx = &mut crate::test_frames::TestPage::new();
    use tcode_protocol::{
        BuildVersion, ClientPayload, ProvidersStatus, Query, ServerEvent, TcodeUpdateStatus, Topic,
        UpdateMode, UpdateWay,
    };
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::of_another_machine(cx);
    host.0.push(
        Topic::Providers,
        ServerEvent::ProvidersReplaced(Box::new(ProvidersStatus {
            tcode_update: TcodeUpdateStatus {
                latest: Some("0.6.1".into()),
                ..Default::default()
            },
            ..Default::default()
        })),
    );
    let mut group = group_of("desk", &["home", "studio", "den", "packaged", "refusing"]);
    for machine in &mut group.machines {
        let (version, mode) = match machine.id.as_str() {
            "home" => ("0.6.1", UpdateMode::InPlace),
            "packaged" => ("0.6.0", UpdateMode::Managed),
            _ => ("0.6.0", UpdateMode::InPlace),
        };
        machine.version = Some(BuildVersion {
            app_version: version.into(),
            ..BuildVersion::this_build(UpdateWay::new(mode))
        });
        machine.accepts_updates = Some(machine.id != "refusing");
    }
    let cx = mount(&host, in_groups(vec![group]), cx);
    click(cx, "group-update-all");
    host.0.poll();
    let asked: Vec<_> = host
        .0
        .drain_outgoing()
        .into_iter()
        .filter_map(|message| match message.payload {
            ClientPayload::Query(Query::UpdateMachine { machine, request }) => {
                Some((machine, request.version))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        asked,
        ["studio", "den"].map(|machine| (machine.to_owned(), "0.6.1".to_owned()))
    );
}
