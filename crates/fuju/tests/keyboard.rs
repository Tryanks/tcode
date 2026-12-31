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
            .bind_key(primary.clone(), Invoke("window"))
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
    assert!(!app.key_input(input.clone()));
    input.modifiers = Modifiers {
        meta: true,
        ..Default::default()
    };
    assert!(app.key_input(input));
    assert!(app.action(Invoke("menu")));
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
