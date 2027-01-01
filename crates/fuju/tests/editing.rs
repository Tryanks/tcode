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

#[test]
fn an_embedded_view_follows_preedit_and_the_fields_own_scroll() {
    #[derive(Default)]
    struct Host {
        fields: Vec<NodeId>,
    }
    impl PaintTarget for Host {
        fn places_fields(&self) -> bool {
            true
        }
        fn begin(&mut self, _: Color) {
            self.fields.clear()
        }
        fn field(&mut self, id: NodeId, _: &Field) {
            self.fields.push(id)
        }
        fn draw(&mut self, _: &Draw) {}
        fn end(&mut self) {}
    }
    let mut app = App::new(|ui| {
        let value = ui.state("aa\u{fffc}".to_owned());
        let mut field = ui
            .text_field(value)
            .size(59., 27.)
            .font_size(10.)
            .padding(2.25)
            .test_id("edit");
        let input = field.editing();
        field.inline_children(|ui| {
            ui.row(|_| {}).size(16.25, 12.).test_id("chip").inline_at(
                input.select(|s| {
                    s.as_ref()
                        .and_then(|s| s.text.find(OBJECT_REPLACEMENT))
                        .unwrap_or(usize::MAX)
                }),
                InlineAlign::Center,
            );
        });
        let plain = ui.state(String::new());
        ui.text_field(plain).size(120., 27.).test_id("plain");
    });
    app.flush();
    let field = app.find("edit").unwrap();
    let chip = app.find("chip").unwrap();
    app.focus(Some(field));
    let before = app.bounds(chip).unwrap();
    let mut host = Host::default();
    app.paint(&mut host);
    assert_eq!(host.fields, [app.find("plain").unwrap()]);
    let mark = "拼音yinyue";
    assert!(app.apply_edit(
        field,
        TextEdit::Mark {
            range: Some(2..2),
            text: mark.into(),
            selection: None
        }
    ));
    assert!(app.geometry(field).unwrap().scroll.x > 0.);
    assert_eq!(
        app.bounds(chip),
        app.text_geometry(field)
            .unwrap()
            .object_rect(2 + mark.len())
    );
    assert!(app.apply_edit(field, TextEdit::Cancel));
    assert_eq!(app.bounds(chip), Some(before));
    assert_eq!(app.focused(), Some(field));
}

#[test]
fn deleting_a_mark_after_an_inline_object_leaves_the_object_in_place() {
    for embedded in [false, true] {
        let mut app = App::new(|ui| {
            let value = ui.state(String::from("\u{fffc}\u{301}z"));
            let field = ui.text_field(value).test_id("input");
            if embedded {
                field.spans(vec![TextSpan::object(
                    0,
                    InlineObject::new(Size::new(10., 15.)),
                )]);
            }
        });
        let field = app.find("input").unwrap();
        app.focus(Some(field));
        app.apply_edit(field, TextEdit::Select(TextSelection::caret(5)));
        app.event(Event::TextCommand(TextCommand::Delete(Movement::Backward)));
        assert_eq!(
            app.field(field).unwrap().text,
            if embedded { "\u{fffc}z" } else { "z" }
        );
        app.event(Event::TextCommand(TextCommand::Undo));
        app.apply_edit(field, TextEdit::Select(TextSelection::caret(0)));
        app.event(Event::TextCommand(TextCommand::Delete(Movement::Forward)));
        assert_eq!(
            app.field(field).unwrap().text,
            if embedded { "\u{301}z" } else { "z" }
        );
    }
}

#[test]
fn editor_history_outlives_a_view_but_uncommitted_input_does_not() {
    let mut handles = None;
    let mut app = App::new(|ui| {
        let active = ui.state(true);
        let draft = ui.edit_buffer(Editor::new("alpha".into()));
        ui.text(draft.select(|e| format!("{}:{}:{}", e.text(), e.cursor(), e.is_composing())))
            .test_id("state");
        ui.show(active, move |ui| {
            ui.editor(draft).test_id("field").size(140., 32.);
        });
        handles = Some((active, draft));
    });
    let (active, draft) = handles.unwrap();
    let first = app.find("field").unwrap();
    app.focus(Some(first));
    app.update(|cx| draft.update(cx, |e| e.select(5, 5)));
    app.event(Event::Text("β".into()));
    app.event(Event::Preedit {
        text: "pin".into(),
        selection: None,
    });
    assert!(app.peek(|rx| draft.with(rx, Editor::is_composing)));
    assert_eq!(app.text_input(first).unwrap().text.as_ref(), "alphaβpin");
    app.update(|cx| active.set(cx, false));
    app.peek(|rx| {
        draft.with(rx, |e| {
            assert!(!e.is_composing());
            assert_eq!(e.text(), "alphaβ");
            assert_eq!(e.cursor(), 7);
            assert!(e.can_undo());
        })
    });
    app.update(|cx| draft.update(cx, Editor::undo));
    app.update(|cx| active.set(cx, true));
    let second = app.find("field").unwrap();
    assert_ne!(first, second);
    assert_eq!(app.field(second).unwrap().text, "alpha");
    assert_eq!(app.field(second).unwrap().selection, 5..5);
    app.focus(Some(second));
    app.event(Event::TextCommand(TextCommand::Redo));
    assert_eq!(app.field(second).unwrap().text, "alphaβ");
    app.update(|cx| draft.update(cx, |e| e.select(7, 2)));
    assert_eq!(
        app.text_input(second).unwrap().selection,
        TextSelection::new(7, 2)
    );
    assert!(!app.apply_edit(first, TextEdit::SelectAll));
    assert!(
        app.scene().items.iter().any(
            |item| matches!(&item.paint,Paint::Text{text,..} if text.as_ref()=="alphaβ:2:false")
        )
    );
}

#[test]
fn moving_the_draft_between_conditional_views_does_not_retain_their_editing_policy() {
    let mut flip = None;
    let mut app = App::new(|ui| {
        let draft = ui.edit_buffer(Editor::new("preserved".into()));
        let editing = ui.state(false);
        flip = Some(editing);
        ui.show(editing, move |ui| {
            ui.editor(draft).test_id("write").size(140., 28.);
        });
        ui.show(editing.select(|&v| !v), move |ui| {
            ui.editor(draft)
                .test_id("read")
                .read_only(true)
                .filter_edit(|_| false)
                .multiline();
        });
    });
    let flip = flip.unwrap();
    for _ in 0..2 {
        assert!(
            app.field(app.find("read").unwrap())
                .unwrap()
                .options
                .read_only
        );
        app.update(|cx| flip.set(cx, true));
        let id = app.find("write").unwrap();
        assert!(!app.field(id).unwrap().options.read_only);
        assert!(!app.field(id).unwrap().multiline);
        assert!(app.apply_edit(
            id,
            TextEdit::Replace {
                range: None,
                text: "a".into()
            }
        ));
        app.update(|cx| flip.set(cx, false));
    }
    assert_eq!(
        app.field(app.find("read").unwrap()).unwrap().text,
        "aapreserved"
    );
}

#[test]
fn an_entry_owns_its_draft_across_virtualization_and_retires_it_on_removal() {
    let mut source = None;
    let mut app = App::new(|ui| {
        let rows = ui.keyed::<usize, EditBuffer>();
        source = Some(rows);
        ui.list(rows, |ui, key, item| {
            let draft = ui.peek(|rx| item.get(rx));
            ui.editor(draft).height(32.).test_id(key.to_string());
        })
        .grow()
        .estimated_row_height(32.)
        .overscan(0.)
        .test_id("list");
    });
    let rows = source.unwrap();
    let add = |cx: &mut Cx, i| {
        rows.or_insert_with(cx, i, |o| o.edit_buffer(Editor::new(format!("item {i}"))))
            .get(cx)
    };
    app.resize(Size::new(180., 96.), 1.);
    let old = app.update(|cx| {
        for i in 0..100 {
            add(cx, i);
        }
        add(cx, 0)
    });
    let first = app.find("0").unwrap();
    app.focus(Some(first));
    app.event(Event::Text("draft ".into()));
    let list = app.find("list").unwrap();
    app.scroll_to_row(list, 60, ListAlign::Start);
    assert_eq!(app.focused(), Some(first));
    assert_eq!(app.find("0"), Some(first));
    app.focus(None);
    assert_eq!(app.find("0"), None);
    app.update(|cx| old.update(cx, |e| e.select(5, 1)));
    app.scroll_to_row(list, 0, ListAlign::Start);
    let next = app.find("0").unwrap();
    assert_ne!(first, next);
    let state = app.text_input(next).unwrap();
    assert_eq!(state.text.as_ref(), "draft item 0");
    assert_eq!(state.selection, TextSelection::new(5, 1));
    app.focus(Some(next));
    app.event(Event::TextCommand(TextCommand::Undo));
    assert_eq!(app.field(next).unwrap().text, "item 0");
    app.event(Event::Preedit {
        text: "abc".into(),
        selection: None,
    });
    app.update(|cx| {
        rows.remove(cx, &0);
        add(cx, 0);
        rows.move_to(cx, &0, 0);
    });
    // Reinserting above the new anchor leaves the replacement out of view.
    app.scroll_to_row(list, 0, ListAlign::Start);
    let fresh = app.find("0").unwrap();
    assert_ne!(fresh, next);
    assert_eq!(app.update(|cx| old.try_update(cx, Editor::redo)), Err(Gone));
    assert_eq!(app.field(fresh).unwrap().text, "item 0");
    assert_eq!(app.text_input(fresh).unwrap().marked, None);
}

#[test]
fn placing_and_dragging_the_caret_inside_marked_text_leaves_the_commit_to_the_ime() {
    let mut field = None;
    let mut app = App::new(|ui| {
        let value = ui.state(String::from("和猫"));
        field = Some((value, ui.text_field(value).size(210., 32.).id()));
    });
    let (value, id) = field.unwrap();
    app.focus(Some(id));
    app.apply_edit(id, TextEdit::Select(TextSelection::new(6, 3)));
    app.event(Event::Preedit {
        text: "neko".into(),
        selection: Some(4..4),
    });
    let a = app.text_rects(id, 5..5)[0].center();
    let b = app.text_rects(id, 7..7)[0].center();
    app.event(Event::PointerDown {
        position: a,
        button: Button::Primary,
        modifiers: Modifiers::default(),
    });
    let edit = app.text_input(id).unwrap();
    assert_eq!(edit.marked, Some(3..7));
    assert_eq!(edit.selection, TextSelection::caret(5));
    app.event(Event::PointerMove(b));
    app.event(Event::PointerUp {
        position: b,
        button: Button::Primary,
        modifiers: Modifiers::default(),
    });
    assert_eq!(
        app.text_input(id).unwrap().selection,
        TextSelection::new(5, 7)
    );
    assert_eq!(app.peek(|rx| value.cloned(rx)), "和猫");
    app.event(Event::Text("ねこ".into()));
    assert_eq!(app.peek(|rx| value.cloned(rx)), "和ねこ");
    assert!(app.apply_edit(id, TextEdit::Undo));
    assert_eq!(
        app.text_input(id).unwrap().selection,
        TextSelection::new(6, 3)
    );
}

#[test]
fn a_replaced_range_keeps_its_text_but_moves_and_deletes_as_one_unit() {
    let source = String::from("a[@项目](project:42)b");
    let end = source.len() - 1;
    let token = TextSpan {
        range: 1..end,
        style: TextStyle {
            object: Some(InlineObject::new(Size::new(28., 14.))),
            ..Default::default()
        },
    };
    let mut app = App::new(|ui| {
        let value = ui.state(source.clone());
        ui.text_field(value).spans(vec![token]).test_id("field");
    });
    let id = app.find("field").unwrap();
    app.focus(Some(id));
    app.apply_edit(id, TextEdit::Select(TextSelection::caret(end)));
    let step = |app: &mut App, by| {
        app.event(Event::TextCommand(TextCommand::Move { by, extend: false }));
        app.text_input(id).unwrap().selection.cursor
    };
    assert_eq!(step(&mut app, Movement::Left), 1);
    assert_eq!(step(&mut app, Movement::Forward), end);
    assert_eq!(step(&mut app, Movement::WordStart), 1);
    assert_eq!(step(&mut app, Movement::WordEnd), end);
    app.apply_edit(id, TextEdit::Select(TextSelection::caret(3)));
    app.event(Event::TextCommand(TextCommand::SelectWord));
    assert_eq!(app.text_input(id).unwrap().selection.range(), 1..end);
    app.apply_edit(id, TextEdit::Select(TextSelection::caret(end)));
    app.event(Event::TextCommand(TextCommand::Delete(Movement::Backward)));
    assert_eq!(app.field(id).unwrap().text, "ab");
    app.apply_edit(id, TextEdit::Undo);
    assert_eq!(app.field(id).unwrap().text, source);
    app.apply_edit(id, TextEdit::Select(TextSelection::caret(1)));
    app.event(Event::TextCommand(TextCommand::Delete(Movement::Forward)));
    assert_eq!(app.field(id).unwrap().text, "ab");
}

#[test]
fn a_custom_selection_is_published_even_when_only_paint_changes() {
    struct Client {
        cursor: State<usize>,
        editor: Editor,
    }
    impl Element for Client {
        fn update(&mut self, rx: &Rx, inv: &mut Invalidate) {
            let at = self.cursor.get(rx);
            self.editor.select(at, at);
            inv.paint();
        }
        fn text_input(&self) -> Option<TextInputState> {
            Some(self.editor.input_state())
        }
    }
    let mut handles = None;
    let mut app = App::new(|ui| {
        let cursor = ui.state(0);
        let mut client = ui
            .element(Client {
                cursor,
                editor: Editor::new("hello".into()),
            })
            .size(120., 20.);
        handles = Some((cursor, client.target(), client.editing()));
    });
    let (cursor, target, editing) = handles.unwrap();
    app.scene();
    assert_eq!(
        app.peek(|rx| editing.cloned(rx)).unwrap().selection.cursor,
        0
    );
    app.update(|cx| cursor.set(cx, 5));
    let input = app.text_input(target.id()).unwrap();
    assert_eq!(input.selection, TextSelection::caret(5));
    assert_eq!(app.peek(|rx| editing.cloned(rx)), Some(input));
}

#[test]
fn typing_groups_words_and_consecutive_deletions_keep_their_direction() {
    let mut e = Editor::default();
    let layout = TextLayout::default();
    let type_text = |e: &mut Editor, text: &str| {
        for ch in text.chars() {
            assert!(e.handle(&Event::Text(ch.to_string()), &layout, &mut None));
        }
    };
    type_text(&mut e, "hello world");
    e.undo();
    assert_eq!(e.text(), "hello ");
    e.undo();
    assert_eq!(e.text(), "");
    e.redo();
    e.redo();
    e.select(5, 5);
    for by in [Movement::Backward, Movement::Forward] {
        for _ in 0..2 {
            assert!(e.handle(
                &Event::TextCommand(TextCommand::Delete(by)),
                &layout,
                &mut None
            ));
        }
    }
    assert_eq!(e.text(), "helorld");
    e.undo();
    assert_eq!((e.text(), e.cursor()), ("hel world", 3));
    e.undo();
    assert_eq!((e.text(), e.cursor()), ("hello world", 5));
    e.select(11, 0);
    type_text(&mut e, "👋");
    assert!(!e.can_redo());
    e.undo();
    assert_eq!(e.presented_selection(), TextSelection::new(11, 0));
    e.redo();
    assert_eq!(e.presented_selection(), TextSelection::caret("👋".len()));
    type_text(&mut e, &"文".repeat(250));
    e.undo();
    assert_eq!(e.text(), "👋");
}

#[test]
fn focus_changes_paste_and_composition_separate_undo_steps() {
    let mut app = App::new(|ui| {
        let draft = ui.state(String::new());
        ui.text_field(draft)
            .filter_edit(|s| !s.contains('!'))
            .test_id("draft");
    });
    let id = app.find("draft").unwrap();
    app.focus(Some(id));
    app.event(Event::Text("a".into()));
    app.event(Event::Text("b".into()));
    app.focus(None);
    app.focus(Some(id));
    app.event(Event::Text("c".into()));
    app.event(Event::Paste("de".into()));
    for mark in ["h", "hao"] {
        app.event(Event::Preedit {
            text: mark.into(),
            selection: None,
        });
    }
    app.event(Event::Text("好".into()));
    app.event(Event::Text("!".into()));
    app.event(Event::Text("f".into()));
    for expected in ["abcde好", "abcde", "abc", "ab", ""] {
        assert!(app.apply_edit(id, TextEdit::Undo));
        assert_eq!(app.field(id).unwrap().text, expected);
    }
    assert!(!app.apply_edit(id, TextEdit::Undo));
}

#[test]
fn native_buffer_edits_group_at_the_actual_caret_in_repeated_text() {
    let mut e = Editor::new("🌲🌲".into());
    e.select(4, 4);
    for (text, caret) in [("🌲🌲🌲", 8), ("🌲🌲🌲🌲", 12), ("🌲🌲🌲", 8), ("🌲🌲", 4)]
    {
        assert!(e.apply(&TextEdit::Buffer {
            text: text.into(),
            selection: TextSelection::caret(caret),
            marked: None,
        }));
    }
    e.undo();
    assert_eq!((e.text(), e.cursor()), ("🌲🌲🌲🌲", 12));
    e.undo();
    assert_eq!((e.text(), e.cursor()), ("🌲🌲", 4));
    assert!(!e.can_undo());
}
