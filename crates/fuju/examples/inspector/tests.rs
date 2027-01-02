use super::{model::Request, *};
use std::time::Duration;

fn click(app: &mut App, name: &str) {
    let target = app.find(name).unwrap_or_else(|| panic!("missing {name}"));
    assert!(app.access(target, AccessAction::Click), "inactive {name}");
}

fn shortcut(app: &mut App, key: &str) {
    assert!(app.key_input(KeyInput::press(
        key,
        Modifiers {
            ctrl: true,
            ..Default::default()
        }
    )));
}

#[test]
fn filtering_and_live_arrivals_preserve_a_draft_when_the_panel_changes() {
    let mut input = None;
    let mut app = App::new(|ui| {
        let model = Inspector::new(ui);
        input = Some(model.stream(ui));
        view::mount(ui, model);
    });
    app.set_editing_convention(EditingConvention::Standard);
    app.resize(Size::new(920., 640.), 1.25);
    app.flush();
    let list = app.find("requests").unwrap();
    let filter = app.find("filter").unwrap();
    let info = app.list_info(list).unwrap();
    assert_eq!(info.count, 4096);
    assert!(info.rows.len() < 32);
    app.scroll_to_row(list, 2, ListAlign::Start);
    click(&mut app, "request-2");
    let editor = app.find("note").unwrap();
    app.focus(Some(editor));
    app.event(Event::Text("check 🪷".into()));
    app.event(Event::Preedit {
        text: "pin".into(),
        selection: None,
    });
    let start = app.list_info(list).unwrap().top;
    std::thread::spawn(move || {
        let batch = (4096..5096).map(Request::sample).collect();
        assert!(input.unwrap().send(batch).is_ok());
    })
    .join()
    .unwrap();
    app.flush();
    assert_eq!(app.list_info(list).unwrap().count, 5096);
    assert_eq!(app.list_info(list).unwrap().top, start);
    assert_eq!(app.focused(), Some(editor));
    assert_eq!(app.text_input(editor).unwrap().marked, Some(10..13));
    app.event(Event::Text("拼".into()));
    shortcut(&mut app, "Enter");
    assert_eq!(app.field(editor).unwrap().text, "check 🪷拼");
    assert!(!app.activate(app.find("save").unwrap()));
    shortcut(&mut app, "f");
    assert_eq!(app.focused(), Some(filter));
    app.event(Event::Text("UPLOAD".into()));
    assert!(app.find("request-2").is_none());
    assert_eq!(app.list_info(list).unwrap().count, 728);
    click(&mut app, "errors");
    assert!(app.list_info(list).unwrap().count < 120);
    click(&mut app, "close");
    assert!(app.field(editor).is_none());

    app.resize(Size::new(375., 610.), 2.);
    app.access(filter, AccessAction::SetValue("events".into()));
    app.scroll_to_row(list, 0, ListAlign::Start);
    click(&mut app, "request-2");
    let restored = app.find("note").unwrap();
    assert_ne!(editor, restored);
    assert_eq!(app.field(restored).unwrap().text, "check 🪷拼");
    click(&mut app, "undo");
    assert_eq!(app.field(restored).unwrap().text, "check 🪷");
    assert!(app.go_back());
    click(&mut app, "latest");
    assert!(app.list_info(list).unwrap().following_tail);
}

#[test]
fn pausing_the_stream_releases_its_deadline() {
    let mut app = App::new(inspector);
    app.flush();
    let list = app.find("requests").unwrap();
    click(&mut app, "live");
    app.advance(Duration::from_millis(800));
    assert_eq!(app.list_info(list).unwrap().count, 4100);
    click(&mut app, "live");
    app.scene();
    assert_eq!(app.next_wake(), None);
}
