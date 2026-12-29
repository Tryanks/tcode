use gpui::{TestAppContext, VisualTestContext};
use tcode_protocol::{DeviceAccess, HostingState, Inbound};

use super::*;
use crate::remote::tests::{PageHost, group_of, home};
use crate::test_frames::{assert_shown, click, draw_settled};

fn mount<'a>(
    host: &PageHost,
    state: HostingState,
    cx: &'a mut TestAppContext,
) -> &'a mut VisualTestContext {
    host.mount(
        |store, cx| cx.new(|_| ConnectionSection::new(store, super::super::spaces::for_store)),
        state,
        cx,
    )
}

fn with_roles(roles: MachineRoles) -> HostingState {
    HostingState {
        roles: Some(roles),
        ..home()
    }
}

fn phone() -> HostedDevice {
    HostedDevice {
        id: "phone".into(),
        name: "Phone".into(),
        platform: None,
        created_unix: 1,
        path: None,
        protocol_version: None,
        app_version: None,
        access: DeviceAccess::Full,
    }
}

#[gpui::test]
fn closing_the_machine_puts_its_values_away_and_opening_brings_them_back(cx: &mut TestAppContext) {
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::own_page(cx);
    let open = MachineRoles {
        inbound: Inbound::Dispatch,
        accept_projects: true,
        ..MachineRoles::fresh()
    };
    let closed = MachineRoles {
        invisible: true,
        ..open
    };
    let cx = mount(&host, with_roles(open), cx);
    assert_shown(cx, &["access-operate", "access-updates", "access-projects"]);
    click(cx, "access-open");
    assert_eq!(host.asked(), [HostingAction::SetAccess(closed)]);

    host.say(with_roles(closed), cx);
    for child in ["access-operate", "access-updates", "access-projects"] {
        assert!(cx.debug_bounds(child).is_none(), "`{child}`");
    }
    click(cx, "access-open");
    assert_eq!(host.asked(), [HostingAction::SetAccess(open)]);
}

#[gpui::test]
fn whether_people_may_update_is_asked_only_where_they_may_operate(cx: &mut TestAppContext) {
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::own_page(cx);
    let cx = mount(
        &host,
        with_roles(MachineRoles {
            view_only: true,
            ..MachineRoles::fresh()
        }),
        cx,
    );
    assert_shown(cx, &["access-view", "access-projects"]);
    assert!(cx.debug_bounds("access-updates").is_none());
}

#[gpui::test]
fn a_closed_machine_opens_only_after_asking_and_then_invites(cx: &mut TestAppContext) {
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::own_page(cx);
    let closed = MachineRoles {
        invisible: true,
        ..MachineRoles::fresh()
    };
    let cx = mount(&host, with_roles(closed), cx);
    click(cx, "remote-new-invitation");
    draw_settled(cx);
    assert_eq!(host.asked(), [], "nothing opens before the answer");

    cx.simulate_keystrokes("enter");
    draw_settled(cx);
    let opened = MachineRoles {
        invisible: false,
        ..closed
    };
    assert_eq!(host.asked(), [HostingAction::SetAccess(opened)]);
}

#[gpui::test]
fn another_machines_page_shows_what_it_takes_and_changes_nothing(cx: &mut TestAppContext) {
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::of_another_machine(cx);
    let cx = mount(
        &host,
        HostingState {
            devices: vec![phone()],
            groups: vec![GroupInfo {
                direct: true,
                ..group_of("link", &["home", "studio"])
            }],
            ..home()
        },
        cx,
    );
    assert_shown(cx, &["remote-access", "device-phone", "direct-link"]);
    for control in [
        "access-open",
        "access-operate",
        "remote-new-invitation",
        "revoke-phone",
        "direct-promote-link",
        "direct-remove-link",
    ] {
        assert!(cx.debug_bounds(control).is_none(), "`{control}`");
    }
}

#[gpui::test]
fn a_device_of_a_group_is_not_listed_as_connected_to_this_machine_only(cx: &mut TestAppContext) {
    let _locale = crate::settings::TestLocaleGuard::acquire();
    let host = PageHost::own_page(cx);
    let tablet = HostedDevice {
        id: "tablet".into(),
        ..phone()
    };
    let cx = mount(
        &host,
        HostingState {
            devices: vec![phone(), tablet],
            groups: vec![GroupInfo {
                devices: vec![tcode_protocol::GroupDeviceInfo {
                    id: "tablet".into(),
                    name: "Tablet".into(),
                    platform: None,
                    brought_by: None,
                    window: false,
                }],
                ..group_of("desk", &["home", "studio"])
            }],
            ..home()
        },
        cx,
    );
    assert_shown(cx, &["device-phone"]);
    assert!(cx.debug_bounds("device-tablet").is_none());
}

#[cfg(feature = "remote-hosting")]
#[gpui::test]
fn a_machine_name_saved_on_one_page_shows_on_another(cx: &mut TestAppContext) {
    use gpui::BorrowAppContext as _;
    let _locale = crate::settings::TestLocaleGuard::acquire();
    cx.executor().allow_parking();
    let dir = crate::test_client::ScratchDir::new("connection-name");
    let (controller, _mux, link, _rx, _tx) =
        crate::test_client::remote_controller(dir.as_path(), Some("Studio"));
    cx.update(crate::test_client::init);
    cx.update(|cx| cx.set_global(controller));
    let pages: Vec<_> = (0..2)
        .map(|_| {
            let link = link.clone();
            let window = cx.open_window(gpui::size(px(900.), px(900.)), move |_, cx| {
                let store = cx.new(|cx| {
                    WorkspaceStore::new_attached(
                        link,
                        crate::store::WorkspaceAttachment::Local,
                        None,
                        None,
                        cx,
                    )
                });
                ConnectionSection::new(store, super::super::spaces::for_store)
            });
            cx.run_until_parked();
            window
        })
        .collect();
    let input = |page: usize, cx: &mut TestAppContext| {
        pages[page]
            .update(cx, |section, _, _| {
                section.name.as_ref().expect("the name row").input.clone()
            })
            .unwrap()
    };
    let (first, second) = (input(0, cx), input(1, cx));
    pages[0]
        .update(cx, |_, window, cx| {
            first.update(cx, |input, cx| {
                input.set_value("Workshop", window, cx);
                cx.emit(InputEvent::Blur);
            });
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(second.read_with(cx, |input, _| input.value()), "Workshop");
    cx.update(|cx| {
        cx.update_global::<super::super::RemoteController, _>(|controller, _| {
            controller.stop_hosting()
        })
    });
}
