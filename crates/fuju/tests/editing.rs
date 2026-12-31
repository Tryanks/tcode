use fuju::*;

#[test]
fn marking_replacing_and_undoing_preserve_the_original_directed_selection() {
    let mut handles = None;
    let mut app = App::new(|ui| {
        let text = ui.state(String::from("😀 写这 here"));
        let mut field = ui.text_field(text).size(220., 30.).padding(2.25);
        handles = Some((text, field.target(), field.editing()));
    });
    let (text, target, editing) = handles.unwrap();
    let id = target.id();
    app.focus(Some(id));
    let base = app.text_input(id).unwrap();
    assert_eq!(base.byte_range(1..2), None);
    let word = base.byte_range(3..5).unwrap();
    let backwards = TextSelection::new(word.end, word.start);
    app.update(|cx| target.edit(cx, TextEdit::Select(backwards)));
    assert!(app.apply_edit(
        id,
        TextEdit::Mark {
            range: None,
            text: "ni".into(),
            selection: Some(TextSelection::new(0, 1))
        }
    ));
    let draft = app.peek(|rx| editing.cloned(rx)).unwrap();
    assert_eq!(&*draft.text, "😀 ni here");
    assert_eq!(draft.selection.to_utf16(&draft.text), Some((3, 4)));
    assert_eq!(draft.marked, Some(5..7));
    assert_eq!(app.peek(|rx| text.cloned(rx)), "😀 写这 here");
    let caret = app.caret().unwrap();
    assert_eq!(app.text_position(id, caret.origin()).unwrap().offset, 6);
    assert_eq!(app.text_rects(id, 6..6), [caret]);
    assert!(app.apply_edit(id, TextEdit::Cancel));
    assert_eq!(app.text_input(id).unwrap().selection, backwards);
    assert!(app.apply_edit(
        id,
        TextEdit::Mark {
            range: Some(word),
            text: "你".into(),
            selection: None
        }
    ));
    assert!(app.apply_edit(id, TextEdit::Unmark));
    assert_eq!(app.peek(|rx| text.cloned(rx)), "😀 你 here");
    assert!(app.apply_edit(id, TextEdit::Undo));
    let original = app.text_input(id).unwrap();
    assert_eq!(original.text, base.text);
    assert_eq!(original.selection, backwards);
    assert!(!app.apply_edit(
        id,
        TextEdit::Replace {
            range: Some(1..3),
            text: String::new()
        }
    ));
    assert_eq!(app.text_input(id).unwrap(), original);
}

#[test]
fn native_and_host_edits_follow_the_same_rules_without_painting_a_password() {
    let mut handles = None;
    let mut app = App::new(|ui| {
        let text = ui.state("é😊".to_owned());
        let locked = ui.state(false);
        let id = ui
            .text_field(text)
            .field_options(FieldOptions {
                purpose: InputPurpose::Password,
                max_length: 5,
                ..Default::default()
            })
            .read_only(locked)
            .filter_edit(|s| !s.contains('!'))
            .size(120., 30.)
            .id();
        handles = Some((locked, id));
    });
    let (locked, id) = handles.unwrap();
    app.focus(Some(id));
    assert_eq!(app.input_purpose(), Some(InputPurpose::Password));
    let scene = app.scene();
    assert!(
        scene
            .items
            .iter()
            .any(|d| matches!(&d.paint,Paint::Text{text,..} if text.as_ref()=="••"))
    );
    let g = app.text_geometry(id).unwrap();
    assert_eq!(g.layout.hit(Point::new(14., 1.)), 3);
    assert_eq!(g.layout.hit(Point::new(28., 1.)), 7);
    app.apply_edit(id, TextEdit::SelectAll);
    app.event(Event::Cut);
    assert_eq!(app.take_clipboard(), None);
    assert_eq!(app.field(id).unwrap().text, "é😊");
    assert!(!app.edit(id, "a!".into(), 2..2));
    app.event(Event::Text("abcdef".into()));
    assert_eq!(app.field(id).unwrap().text, "é😊");
    assert!(app.edit(id, "okay".into(), 4..4));
    app.update(|cx| locked.set(cx, true));
    assert_eq!(app.caret(), None);
    assert!(!app.edit(id, "bad".into(), 3..3));
    app.event(Event::Paste("bad".into()));
    assert_eq!(app.field(id).unwrap().text, "okay");
}

#[test]
fn multiline_cursor_keeps_its_column_and_can_scroll_away_from_the_selection() {
    let mut app = App::new(|ui| {
        let text = ui.state("abcde\nx\nabcde\nlast".to_owned());
        ui.text_field(text)
            .multiline()
            .line_height(18.25)
            .size(100., 37.)
            .test_id("field");
    });
    let id = app.find("field").unwrap();
    app.focus(Some(id));
    app.apply_edit(id, TextEdit::Select(TextSelection::caret(4)));
    for _ in 0..2 {
        app.event(Event::Key {
            key: "ArrowDown".into(),
            down: true,
            repeat: false,
            modifiers: Modifiers::default(),
        });
    }
    assert_eq!(app.field(id).unwrap().selection, 12..12);
    assert!(app.scroll_offset(id).unwrap().y > 0.);
    assert!(app.wheel(
        Point::new(2., 5.),
        Point::new(0., -100.),
        Modifiers::default(),
        true,
        None
    ));
    app.scene();
    assert_eq!(app.scroll_offset(id).unwrap(), Point::ZERO);
    app.pointer_event(
        PointerKind::Mouse,
        2,
        Event::PointerDown {
            position: Point::new(10., 5.),
            button: Button::Primary,
            modifiers: Modifiers::default(),
        },
    );
    assert_eq!(app.field(id).unwrap().selection, 0..5);
}

#[test]
fn a_custom_text_client_answers_native_queries_after_relayout() {
    struct Client {
        editor: Editor,
        lines: TextLayout,
    }
    impl Element for Client {
        fn text_input(&self) -> Option<TextInputState> {
            Some(self.editor.input_state())
        }
        fn caret(&self) -> Option<Rect> {
            Some(self.lines.caret_rect(self.editor.caret_hit()))
        }
        fn text_rects(&self, r: std::ops::Range<usize>) -> Vec<Rect> {
            self.lines.selection(r).collect()
        }
        fn text_position(&self, p: Point) -> Option<TextHit> {
            Some(self.lines.hit_caret(p))
        }
        fn arrange(&mut self, size: Size, font: &Font, fonts: &dyn TextSystem) {
            self.lines = TextLayout::new(fonts, &self.editor.presented(), font, size.width);
        }
        fn event(&mut self, _cx: &mut Cx, event: &Event, inv: &mut Invalidate) -> bool {
            let accepted = self.editor.handle(event, &self.lines, &mut None);
            if accepted {
                inv.layout();
            }
            accepted
        }
        fn paint(&self, c: &mut Canvas<'_>) {
            self.lines.paint(c, Point::ZERO, Color::BLACK);
        }
    }
    let mut app = App::new(|ui| {
        let mut editor = Editor::new("aa bb".into());
        editor.options.purpose = InputPurpose::Terminal;
        ui.element(Client {
            editor,
            lines: Default::default(),
        })
        .focusable()
        .size(180., 30.)
        .test_id("surface")
        .transform(Affine::translate(4.75, 8.25));
    });
    let id = app.find("surface").unwrap();
    app.focus(Some(id));
    assert_eq!(app.input_purpose(), Some(InputPurpose::Terminal));
    app.event(Event::Preedit {
        text: "候选".into(),
        selection: None,
    });
    let pre = app.text_input(id).unwrap();
    assert_eq!(pre.marked, Some(0..6));
    let pt = app.caret().unwrap().origin();
    assert_eq!(app.text_position(id, pt).unwrap().offset, 6);
    assert_eq!(app.text_rects(id, 0..6)[0].right(), pt.x);
    app.event(Event::Text("字".into()));
    app.apply_edit(id, TextEdit::Select(TextSelection::caret(3)));
    let word = EditingConvention::Apple
        .command(
            "ArrowRight",
            Modifiers {
                alt: true,
                ..Default::default()
            },
        )
        .unwrap();
    app.event(Event::TextCommand(word));
    assert_eq!(app.text_input(id).unwrap().selection.cursor, 5);
    app.apply_edit(id, TextEdit::Select(TextSelection::caret(3)));
    let word = EditingConvention::Standard
        .command(
            "ArrowRight",
            Modifiers {
                ctrl: true,
                ..Default::default()
            },
        )
        .unwrap();
    app.event(Event::TextCommand(word));
    assert_eq!(app.text_input(id).unwrap().selection.cursor, 6);
}

#[test]
fn a_native_batch_has_one_commit_even_when_a_selection_straddles_the_preedit() {
    let mut inputs = None;
    let mut app = App::new(|ui| {
        let text = ui.state("😀旧".to_string());
        let field = ui.text_field(text).filter_edit(|s| !s.contains('!')).id();
        inputs = Some((text, field));
    });
    let (text, id) = inputs.unwrap();
    app.focus(Some(id));
    let original = app.text_input(id).unwrap();
    let batch = |s: &str, a, c, m| TextEdit::buffer_from_utf16(s.into(), a, c, m);
    assert!(batch("😀ping", 6, 1, Some(2..6)).is_none());
    assert!(batch("😀ping", 6, 0, Some(1..4)).is_none());
    assert!(app.apply_edit(id, batch("😀ping", 6, 0, Some(2..6)).unwrap()));
    let draft = app.text_input(id).unwrap();
    assert_eq!(draft.marked, Some(4..8));
    assert_eq!(draft.selection, TextSelection::new(8, 0));
    assert_eq!(app.peek(|rx| text.cloned(rx)), "😀旧");
    assert!(!app.apply_edit(id, batch("😀!", 3, 3, None).unwrap()));
    assert_eq!(app.text_input(id).unwrap(), draft);
    assert!(app.apply_edit(id, batch("😀平", 3, 3, None).unwrap()));
    assert_eq!(app.peek(|rx| text.cloned(rx)), "😀平");
    assert!(app.apply_edit(id, TextEdit::Undo));
    assert_eq!(app.text_input(id).unwrap(), original);
}

#[test]
fn a_committed_input_and_its_selection_reach_observers_together() {
    let mut app = App::new(|ui| {
        let value = ui.state("a".to_owned());
        let input = ui.text_field(value).test_id("f").editing();
        ui.effect(
            move |rx| (value.cloned(rx), input.cloned(rx)),
            |_, (value, state)| {
                if let Some(state) = state
                    && state.marked.is_none()
                {
                    assert_eq!(value, state.text.as_ref());
                }
            },
        );
    });
    let id = app.find("f").unwrap();
    app.focus(Some(id));
    app.event(Event::Text("b".to_owned()));
    app.apply_edit(id, TextEdit::SelectAll);
    app.event_with_clipboard(Event::Cut, |_| true);
    assert!(app.edit(id, "changed".to_owned(), 3..5));
}
