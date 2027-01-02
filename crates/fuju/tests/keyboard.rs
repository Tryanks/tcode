use fuju::prelude::*;
use std::{cell::RefCell, rc::Rc};

struct Invoke(&'static str);

#[test]
fn bindings_follow_focus_and_keep_physical_and_logical_keys_separate() {
    let actions = Rc::new(RefCell::new(vec![]));
    let mut app = App::new(|ui| {
        let enabled = ui.state(true);
        let log = actions.clone();
        let primary = Shortcut::primary("a");
        ui.root()
            .bind_command(primary.clone(), Rc::new(Invoke("window")))
            .on_shortcut("F3", Modifiers::default(), move |cx| {
                enabled.set(cx, false);
            });
        ui.row(|ui| {
            ui.text("editor").focusable().test_id("editor");
            ui.text("terminal")
                .focusable()
                .test_id("terminal")
                .block_shortcut(primary.repeating())
                .block_shortcut(Shortcut::logical("Tab", Modifiers::default()).repeating());
        })
        .bind_key_when(
            Shortcut::physical(
                "KeyQ",
                Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
            ),
            enabled,
            Invoke("panel"),
        )
        .on_action(move |cx, a: &Invoke| {
            log.borrow_mut()
                .push((a.0, cx.key_input().map(|input| input.code.clone())));
            true
        });
    });
    app.flush();
    assert!(!app.has_action::<Invoke>());
    app.focus(app.find("editor"));
    assert!(app.has_action::<Invoke>());
    let mut input = KeyInput::press(
        "a",
        Modifiers {
            ctrl: true,
            ..Default::default()
        },
    );
    input.code = "KeyQ".into();
    assert!(app.key_input(input.clone()));
    assert!(app.key_input(KeyInput::press("F3", Modifiers::default())));
    assert!(app.key_input(input.clone()));
    input.repeat = true;
    assert!(!app.key_input(input.clone()));
    app.focus(app.find("terminal"));
    input.repeat = false;
    assert!(app.key_input(input.clone()));
    assert!(app.key_input(KeyInput::press("Tab", Modifiers::default())));
    assert_eq!(app.focused(), app.find("terminal"));
    app.focus(app.find("editor"));
    app.set_editing_convention(EditingConvention::Apple);
    assert_eq!(app.window_info().convention, EditingConvention::Apple);
    assert!(!app.key_input(input.clone()));
    input.modifiers = Modifiers {
        meta: true,
        ..Default::default()
    };
    assert!(app.key_input(input));
    let window = app.window();
    app.update(|cx| window.dispatch(cx, Box::new(Invoke("menu"))));
    assert_eq!(
        *actions.borrow(),
        [
            ("panel", Some("KeyQ".into())),
            ("window", Some("KeyQ".into())),
            ("window", Some("KeyQ".into())),
            ("menu", None),
        ]
    );
}

#[test]
fn composition_keeps_submit_and_cancel_out_of_shortcuts() {
    let mut app = App::new(|ui| {
        let draft = ui.state(String::new());
        ui.root().on_capture(|_, event| {
            if matches!(event, Event::Key { down: true, .. }) {
                panic!("composition key reached the application")
            }
            false
        });
        ui.text_field(draft)
            .test_id("field")
            .on_shortcut("Enter", Modifiers::default(), |_| panic!("submitted twice"));
    });
    app.flush();
    let field = app.find("field").unwrap();
    app.focus(Some(field));
    app.event(Event::Preedit {
        text: "拼".into(),
        selection: Some(3..3),
    });
    assert!(app.key_input(KeyInput::press("Enter", Modifiers::default())));
    assert!(app.text_input(field).unwrap().marked.is_some());
    assert!(app.key_input(KeyInput::press("Escape", Modifiers::default())));
    assert!(app.text_input(field).unwrap().marked.is_none());
}

#[test]
fn a_menu_and_a_key_can_invoke_the_same_action_through_a_capture_handler() {
    let output = Rc::new(RefCell::new(vec![]));
    let mut app = App::new(|ui| {
        let window = ui.window();
        let before = output.clone();
        let after = output.clone();
        ui.column(|ui| {
            ui.text("child")
                .test_id("child")
                .focusable()
                .on_action(move |_, a: &Invoke| {
                    after.borrow_mut().push(a.0);
                    true
                });
        })
        .capture_action(move |_, a: &Invoke| {
            before.borrow_mut().push("capture");
            a.0 == "blocked"
        });
        ui.root()
            .on_shortcut("F3", Modifiers::default(), move |cx| {
                window.action(cx, Invoke("queued"))
            })
            .bind_key(
                Shortcut::logical("F4", Modifiers::default()),
                Invoke("bound"),
            );
    });
    app.flush();
    app.focus(app.find("child"));
    assert!(app.action(Invoke("blocked")));
    assert!(app.action(Invoke("direct")));
    assert!(app.key_input(KeyInput::press("F3", Modifiers::default())));
    assert!(app.key_input(KeyInput::press("F4", Modifiers::default())));
    assert_eq!(
        *output.borrow(),
        [
            "capture", "capture", "direct", "capture", "queued", "capture", "bound"
        ]
    );
}

#[test]
fn hints_follow_overrides_and_the_active_keyboard_scope() {
    #[derive(PartialEq)]
    struct Edit(u8);
    let mut handles = None;
    let events = Rc::new(RefCell::new(Vec::new()));
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    let mut app = App::new(|ui| {
        let map = ui.shortcuts();
        let local = ui.state(true);
        let capture = ui.state(false);
        let open = ui.state(false);
        handles = Some((map, local, capture, open));
        let log = events.clone();
        ui.root()
            .on_action(move |_, edit: &Edit| {
                log.borrow_mut().push(edit.0);
                true
            })
            .bind_key(Shortcut::primary("e"), Edit(0))
            .capture_shortcut_when(Shortcut::logical("e", ctrl), capture, |_| {});
        ui.text("Editor")
            .focusable()
            .test_id("editor")
            .bind_key_when(Shortcut::logical("E", ctrl), local, Edit(1));
        ui.text("Preview")
            .focusable()
            .test_id("preview")
            .block_shortcut(Shortcut::primary("e"));
        let log = events.clone();
        ui.popup(open, None, move |ui| {
            let log = log.clone();
            ui.text("Confirm")
                .focusable()
                .on_action(move |_, action: &Edit| {
                    log.borrow_mut().push(action.0);
                    true
                })
                .bind_key(Shortcut::logical("Enter", Modifiers::default()), Edit(2));
        });
    });
    let (map, local, capture, open) = handles.unwrap();
    let hints = |app: &App| app.peek(|rx| map.cloned(rx));
    app.flush();
    let editor = app.find("editor").unwrap();
    assert!(app.shortcuts_at(editor).for_action(&Edit(1)).is_some());
    assert!(hints(&app).for_action(&Edit(0)).is_some());
    app.focus(Some(editor));
    assert!(hints(&app).for_action(&Edit(0)).is_none());
    assert!(app.key_input(KeyInput::press("e", ctrl)));
    app.update(|cx| local.set(cx, false));
    assert_eq!(
        hints(&app).for_action(&Edit(0)),
        Some(&Shortcut::primary("e"))
    );
    assert!(app.key_input(KeyInput::press("E", ctrl)));
    app.update(|cx| capture.set(cx, true));
    assert!(hints(&app).bindings().is_empty());
    assert!(app.key_input(KeyInput::press("e", ctrl)));
    app.update(|cx| capture.set(cx, false));
    app.focus(app.find("preview"));
    assert!(hints(&app).bindings().is_empty());
    assert!(app.key_input(KeyInput::press("e", ctrl)));
    app.update(|cx| open.set(cx, true));
    assert!(hints(&app).for_action(&Edit(2)).is_some());
    assert!(hints(&app).for_action(&Edit(0)).is_none());
    assert!(app.key_input(KeyInput::press("Enter", Modifiers::default())));
    app.update(|cx| open.set(cx, false));
    assert!(hints(&app).bindings().is_empty());
    app.focus(Some(editor));
    app.update(|cx| local.set(cx, true));
    app.set_editing_convention(EditingConvention::Apple);
    app.flush();
    assert_eq!(hints(&app).bindings().len(), 2);
    assert_eq!(hints(&app).convention, EditingConvention::Apple);
    assert_eq!(events.borrow().as_slice(), &[1, 0, 2]);
}

#[test]
fn back_does_not_cross_a_popup_or_skip_the_focused_navigation_stack() {
    let mut shared = None;
    let mut app = App::new(|ui| {
        let levels = ui.state(2usize);
        let detail = ui.state(true);
        let popup = ui.state(false);
        let dismissible = ui.state(false);
        shared = Some((levels, detail, popup, dismissible));
        ui.root().on_back(levels.select(|l| *l > 0), move |cx| {
            levels.update(cx, |n| *n -= 1);
        });
        ui.text("Item")
            .focusable()
            .on_back(detail, move |cx| {
                detail.set(cx, false);
            })
            .test_id("item");
        ui.popup_with(
            popup,
            dismissible.select(|enabled| PopupOptions {
                dismiss_on_escape: *enabled,
                ..Default::default()
            }),
            |ui| {
                ui.text("Confirm");
            },
        );
    });
    let (levels, detail, popup, dismissible) = shared.unwrap();
    let item = app.find("item").unwrap();
    app.focus(Some(item));
    app.update(|cx| popup.set(cx, true));
    assert!(app.go_back());
    assert!(app.peek(|rx| popup.get(rx)));
    app.update(|cx| dismissible.set(cx, true));
    assert!(app.go_back());
    assert_eq!(app.focused(), Some(item));
    assert!(app.peek(|rx| detail.get(rx)));
    assert!(app.key_input(KeyInput::press("BrowserBack", Modifiers::default())));
    assert!(!app.peek(|rx| detail.get(rx)));
    assert_eq!(app.peek(|rx| levels.get(rx)), 2);
    for n in [1, 0] {
        assert!(app.can_go_back());
        assert!(app.go_back());
        assert_eq!(app.peek(|rx| levels.get(rx)), n);
    }
    assert!(!app.can_go_back());
    assert!(!app.go_back());
}

#[test]
fn a_configured_shortcut_follows_the_focused_windows_convention() {
    let shortcut: Shortcut = "Primary+Shift+P".parse().unwrap();
    let mut app = App::new(|ui| {
        ui.root()
            .bind_key(shortcut.clone(), Invoke("search"))
            .on_action(|_, action: &Invoke| action.0 == "search");
    });
    app.set_editing_convention(EditingConvention::Apple);
    assert!(app.key_input("cmd-shift-p".parse().unwrap()));
    assert!(!app.key_input("ctrl+shift+p".parse().unwrap()));
    app.set_editing_convention(EditingConvention::Standard);
    assert!(app.key_input(shortcut.press(EditingConvention::Standard)));
    assert!(app.key_input("Ctrl + Shift + p".parse().unwrap()));
    assert!(!app.key_input("cmd-shift-p".parse().unwrap()));
    assert_eq!(
        "Primary+p".parse::<KeyInput>(),
        Err(fuju::ParseKeyError::NeedsConvention)
    );
    for invalid in ["", "Ctrl-", "Cmd+Meta+p", "Ctrl+[]", "Ctrl+Returnn", "A-B"] {
        assert!(invalid.parse::<Shortcut>().is_err(), "{invalid}");
    }
    assert_eq!("Ctrl++".parse::<KeyInput>().unwrap().key, "+");
    assert_eq!("Alt+-".parse::<KeyInput>().unwrap().key, "-");
    assert_eq!("Ctrl+[KeyQ]".parse::<KeyInput>().unwrap().code, "KeyQ");
    assert_eq!("Shift+左".parse::<KeyInput>().unwrap().key, "左");
}
