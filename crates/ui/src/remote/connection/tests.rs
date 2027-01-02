use crate::test_frames::Driver;
use tcode_protocol::{DeviceAccess, HostingState, Inbound};

use super::*;
use crate::remote::tests::{PageHost, group_of, home};
use crate::test_frames::{assert_shown, click, draw_settled};

fn mount<'a>(host: &PageHost, state: HostingState, cx: &'a mut Driver) -> &'a mut Driver {
    host.mount(
        |store, cx| cx.model(|_| ConnectionSection::new(store, super::super::spaces::for_store)),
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

#[test]
fn closing_the_machine_puts_its_values_away_and_opening_brings_them_back() {
    let cx = &mut crate::test_frames::Driver::new();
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
        assert!(cx.bounds(child).is_none(), "`{child}`");
    }
    click(cx, "access-open");
    assert_eq!(host.asked(), [HostingAction::SetAccess(open)]);
}

#[test]
fn whether_people_may_update_is_asked_only_where_they_may_operate() {
    let cx = &mut crate::test_frames::Driver::new();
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
    assert!(cx.bounds("access-updates").is_none());
}

#[test]
fn a_closed_machine_opens_only_after_asking_and_then_invites() {
    let cx = &mut crate::test_frames::Driver::new();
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

    cx.keys("enter");
    draw_settled(cx);
    let opened = MachineRoles {
        invisible: false,
        ..closed
    };
    assert_eq!(host.asked(), [HostingAction::SetAccess(opened)]);
}

#[test]
fn another_machines_page_shows_what_it_takes_and_changes_nothing() {
    let cx = &mut crate::test_frames::Driver::new();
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
        assert!(cx.bounds(control).is_none(), "`{control}`");
    }
}

#[test]
fn a_device_of_a_group_is_not_listed_as_connected_to_this_machine_only() {
    let cx = &mut crate::test_frames::Driver::new();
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
    assert!(cx.bounds("device-tablet").is_none());
}

#[cfg(feature = "remote-hosting")]
#[test]
fn a_machine_name_saved_on_one_page_shows_on_another() {
    let cx = &mut crate::test_frames::Driver::new();

    let _locale = crate::settings::TestLocaleGuard::acquire();

    let dir = crate::test_client::ScratchDir::new("connection-name");
    let (controller, _mux, link, _rx, _tx) =
        crate::test_client::remote_controller(dir.as_path(), Some("Studio"));
    cx.with_client(crate::test_client::init);
    cx.with_client(|cx| cx.set_global(controller));
    struct Pages([Model<ConnectionSection>; 2]);
    impl Component for Pages {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            hstack()
                .fill()
                .children(self.0.clone().map(|page| block().width(900.).child(page)))
        }
    }
    cx.resize(fuju::Size::new(1800., 900.));
    let (pages, cx) = cx.mount(|_, cx| {
        Pages(std::array::from_fn(|_| {
            let store = cx.model(|cx| {
                WorkspaceStore::new_attached(
                    link.clone(),
                    crate::store::WorkspaceAttachment::Local,
                    None,
                    None,
                    cx,
                )
            });
            cx.model(|_| ConnectionSection::new(store, super::super::spaces::for_store))
        }))
    });
    draw_settled(cx);
    let [first, second] = pages.read_with(cx, |pages, cx| {
        pages.0.each_ref().map(|section| {
            section
                .read(cx)
                .name
                .as_ref()
                .expect("the name row")
                .input
                .clone()
        })
    });
    first.update_in(cx, |input, window, cx| {
        input.set_value("Workshop", window, cx);
        cx.emit(InputEvent::Blur);
    });
    cx.flush();
    assert_eq!(second.read_with(cx, |input, _| input.value()), "Workshop");
    cx.with_client(|cx| {
        cx.update_global::<super::super::RemoteController, _>(|controller, _| {
            controller.stop_hosting()
        })
    });
}
