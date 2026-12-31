use fuju::{App, Editor, Event, Modifiers, TextLayout};

fn shortcut(key: &str) -> Event {
    Event::Key {
        key: key.into(),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
        down: true,
        repeat: false,
    }
}

#[test]
fn a_cut_only_edits_the_selection_once_the_host_accepts_it() {
    let mut state = None;
    let mut app = App::new(|ui| {
        let draft = ui.state(String::from("A字B"));
        state = Some(draft);
        ui.text_field(draft).test_id("draft");
    });
    let draft = state.unwrap();
    let id = app.find("draft").unwrap();
    app.focus(Some(id));
    assert!(app.edit(id, "A字B".into(), 1..4));
    let before = app.field(id).unwrap();
    assert!(app.event_with_clipboard(shortcut("x"), |s| {
        assert_eq!(s, "字");
        false
    }));
    assert_eq!(app.field(id).unwrap(), before);
    assert_eq!(app.peek(|rx| draft.cloned(rx)), "A字B");
    assert!(app.take_clipboard().is_none());

    assert!(app.event_with_clipboard(Event::Copy, |s| s == "字"));
    assert_eq!(app.field(id).unwrap(), before);
    assert!(app.event_with_clipboard(Event::Cut, |s| s == "字"));
    assert_eq!(app.peek(|rx| draft.cloned(rx)), "AB");
    assert_eq!(app.field(id).unwrap().selection, 1..1);
    assert!(app.event(shortcut("z")));
    assert_eq!(app.field(id).unwrap(), before);
}

#[test]
fn headless_cut_remains_available_until_taken() {
    let mut app = App::new(|ui| {
        let draft = ui.state(String::from("abc"));
        ui.text_field(draft).test_id("draft");
    });
    let id = app.find("draft").unwrap();
    app.focus(Some(id));
    app.event(shortcut("a"));
    assert!(app.event(Event::Cut));
    app.event(Event::Text("other".into()));
    assert_eq!(app.take_clipboard().as_deref(), Some("abc"));
    assert!(app.take_clipboard().is_none());

    let mut editor = Editor::new("abc".into());
    editor.select(0, 2);
    let mut output = None;
    assert!(editor.handle(&shortcut("x"), &TextLayout::default(), &mut output));
    assert_eq!(output.as_deref(), Some("ab"));
    assert_eq!(editor.text(), "c");
}

#[test]
fn a_reply_cannot_write_into_a_replacement_scope() {
    use fuju::{ClipboardFormat, WindowRequest};
    let mut showing = None;
    let mut app = App::new(|ui| {
        let open = ui.state(true);
        showing = Some(open);
        ui.show(open, |ui| {
            let value = ui.state("initial".to_owned());
            let w = ui.window();
            ui.text(value).test_id("paste").on_activate(move |cx| {
                w.read_clipboard(cx, ClipboardFormat::Text, move |cx, text| {
                    value.set(cx, text.unwrap_or_default());
                });
            });
        });
    });
    let open = showing.unwrap();
    app.flush();
    let request = |app: &mut App| {
        app.activate(app.find("paste").unwrap());
        let Some(WindowRequest::ReadClipboard { reply, .. }) = app.take_window_requests().pop()
        else {
            panic!()
        };
        reply
    };
    let old = request(&mut app);
    app.update(|cx| open.set(cx, false));
    app.update(|cx| open.set(cx, true));
    let fresh = request(&mut app);
    assert!(fresh.resolve(&mut app, Some("new".into())));
    assert!(!old.resolve(&mut app, Some("late".into())));
    assert!(app.semantics().iter().any(|n| n.name == "new"));
}

#[test]
fn paste_reaches_ancestors_before_plain_text_insertion() {
    let mut times = None;
    let mut app = App::new(|ui| {
        let draft = ui.state(String::new());
        let count = ui.state(0);
        times = Some(count);
        ui.column(|ui| {
            ui.text_field(draft).test_id("draft").on_paste(|_| false);
        })
        .on_paste(move |cx| {
            count.update(cx, |v| *v += 1);
            true
        });
        ui.text_field(draft).test_id("other");
    });
    let draft = app.find("draft").unwrap();
    let other = app.find("other").unwrap();
    assert!(app.field(draft).unwrap().reports_paste);
    assert!(!app.field(other).unwrap().reports_paste);
    app.focus(Some(draft));
    assert!(app.event(shortcut("v")));
    assert!(app.event(Event::TextCommand(fuju::TextCommand::Paste)));
    app.focus(Some(other));
    assert!(!app.event(shortcut("v")));
    assert_eq!(app.peek(|rx| times.unwrap().get(rx)), 2);
}
