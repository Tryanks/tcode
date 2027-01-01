use fuju::{
    App, Point, Presentation, TextSelection,
    taffy::{self, prelude::length},
};

#[test]
fn reordering_keeps_the_editor_selection_scroll_and_focus_until_removal() {
    let mut order = None;
    let mut app = App::new(|ui| {
        let rows = ui.state(vec![1, 2, 3]);
        order = Some(rows);
        ui.compose(
            move |rx| rows.cloned(rx),
            |branch, rows: Vec<i32>| {
                for row in rows {
                    let mut item = Presentation {
                        test_id: format!("item-{row}"),
                        clip: true,
                        ..Default::default()
                    };
                    item.layout.size.height = length(60.);
                    item.layout.overflow.y = taffy::Overflow::Scroll;
                    branch.node(
                        row,
                        item,
                        |_, _| {},
                        |children| {
                            children.once(0, |ui| {
                                let draft = ui.state(String::new());
                                ui.text_field(draft)
                                    .size(120., 35.)
                                    .test_id(format!("edit-{row}"));
                                ui.text(format!("Response {row}")).height(180.);
                            });
                        },
                    );
                }
            },
        );
    });
    let order = order.unwrap();
    app.flush();
    let editor = app.find("edit-2").unwrap();
    let item = app.find("item-2").unwrap();
    app.focus(Some(editor));
    assert!(app.edit(editor, "a字文b".to_owned(), 1..7));
    app.scroll_to(item, Point::new(0., 8.));
    app.flush();
    assert_eq!(app.scroll_offset(item), Some(Point::new(0., 8.)));
    app.update(|cx| order.set(cx, vec![4, 3, 1, 2]));
    assert_eq!(app.find("edit-2"), Some(editor));
    assert_eq!(app.focused(), Some(editor));
    assert_eq!(
        app.text_input(editor).unwrap().selection,
        TextSelection::new(1, 7)
    );
    assert_eq!(app.scroll_offset(item), Some(Point::new(0., 8.)));
    app.update(|cx| order.set(cx, vec![1, 3]));
    assert!(app.text_input(editor).is_none());
    assert_eq!(app.focused(), None);
    app.update(|cx| order.set(cx, vec![1, 2, 3]));
    let new = app.find("edit-2").unwrap();
    assert_ne!(editor, new);
    assert!(app.text_input(new).unwrap().text.is_empty());
}

#[test]
fn an_indeterminate_progress_bar_stops_requesting_frames_while_hidden_or_reduced() {
    use std::time::Duration;
    let mut phase = None;
    let mut app = App::new(|ui| {
        let progress = ui.cycle(Duration::from_secs(1), 0.5);
        phase = Some(progress);
        ui.spacer().width(progress).height(2.);
    });
    let progress = phase.unwrap();
    app.flush();
    app.advance(Duration::from_millis(250));
    assert_eq!(app.peek(|rx| progress.get(rx)), 0.25);
    app.update_window(|info| info.occluded = true);
    app.scene();
    assert_eq!(app.peek(|rx| progress.get(rx)), 0.5);
    assert!(!app.needs_frame());
    app.update_window(|info| info.occluded = false);
    app.flush();
    app.advance(Duration::from_millis(125));
    assert_eq!(app.peek(|rx| progress.get(rx)), 0.125);
    app.update_window(|info| info.preferences.reduce_motion = true);
    app.scene();
    assert_eq!(app.peek(|rx| progress.get(rx)), 0.5);
    assert!(!app.needs_frame());
}

#[test]
fn measuring_a_tab_strip_reports_its_final_children_in_visual_order() {
    use std::{cell::RefCell, rc::Rc};
    let mut order = None;
    let boxes = Rc::new(RefCell::new(Vec::new()));
    let sink = boxes.clone();
    let mut app = App::new(|ui| {
        let tabs = ui.state(vec![84, 40]);
        order = Some(tabs);
        ui.compose(
            move |rx| tabs.cloned(rx),
            move |branch, widths: Vec<u32>| {
                let sink = sink.clone();
                let mut track = Presentation::default();
                track.layout.flex_direction = taffy::FlexDirection::Row;
                branch.node(
                    0,
                    track,
                    |mut view, _| {
                        view.observe_children(move |_, bounds| {
                            *sink.borrow_mut() = bounds.iter().map(|r| (r.x, r.width)).collect();
                        });
                    },
                    |branch| {
                        for width in widths {
                            branch.once(width, |ui| {
                                ui.text("tab").width(width as f32);
                            });
                        }
                    },
                );
            },
        );
    });
    app.flush();
    assert_eq!(&*boxes.borrow(), &[(0., 84.), (84., 40.)]);
    app.update(|cx| order.unwrap().set(cx, vec![40, 84]));
    assert_eq!(&*boxes.borrow(), &[(0., 40.), (40., 84.)]);
}

#[test]
fn a_moving_control_exposes_only_its_visible_destination_to_pointer_and_screen_reader() {
    use fuju::{Button, Event, Modifiers, Role};
    use std::{cell::Cell, rc::Rc};
    let clicks = Rc::new(Cell::new(0));
    let out = clicks.clone();
    let mut shift = None;
    let mut app = App::new(|ui| {
        let x = ui.state(0.);
        shift = Some(x);
        ui.compose(
            move |rx| x.cloned(rx),
            move |branch, x: f32| {
                let clicks = out.clone();
                let mut props = Presentation {
                    role: Role::Button,
                    clickable: true,
                    name: "Move".into(),
                    test_id: "move".into(),
                    ..Default::default()
                };
                props.layout.size.width = length(44.);
                props.layout.size.height = length(32.);
                branch.node(
                    0,
                    props,
                    move |view, _| {
                        view.place(move |layout| layout.translate(Point::new(x, 0.)))
                            .on_event(move |_, event| {
                                if *event != Event::Activate {
                                    return false;
                                }
                                clicks.set(clicks.get() + 1);
                                true
                            });
                    },
                    |_| {},
                );
            },
        );
    });
    let id = app.find("move").unwrap();
    app.update(|cx| shift.unwrap().set(cx, 80.));
    let frame = app.bounds(id).unwrap();
    assert_eq!(frame.x, 80.);
    assert_eq!(
        app.semantics()
            .into_iter()
            .find(|node| node.id == id)
            .unwrap()
            .bounds,
        frame
    );
    let mut press = |position| {
        let button = Button::Primary;
        let modifiers = Modifiers::default();
        app.event(Event::PointerDown {
            position,
            button,
            modifiers,
        });
        app.event(Event::PointerUp {
            position,
            button,
            modifiers,
        });
    };
    press(Point::new(18., 15.));
    assert_eq!(clicks.get(), 0);
    press(frame.center());
    assert_eq!(clicks.get(), 1);
}

#[test]
fn editing_an_inline_link_preserves_source_offsets_and_history() {
    use fuju::{Editor, Event, Movement, TextCommand, TextEdit, TextSpan, TextStyle};
    let link = "[@路线图](tcode-thread://team)";
    let label = format!("a{link}!");
    let mut editor = Editor::new(label.clone());
    editor.select(label.len(), label.len());
    let buffer = std::rc::Rc::new(std::cell::RefCell::new(editor));
    let mounted = buffer.clone();
    let mut app = App::new(|ui| {
        let refreshed = ui.state(0);
        ui.compose(
            move |rx| refreshed.cloned(rx),
            move |branch, _generation: i32| {
                let mut props = Presentation {
                    editor: Some(mounted.clone()),
                    test_id: "draft".into(),
                    ..Default::default()
                };
                props.layout.size.width = length(160.);
                props.layout.size.height = length(30.);
                if mounted.borrow().text().get(1..1 + link.len()) == Some(link) {
                    props.spans.push(TextSpan {
                        range: 1..1 + link.len(),
                        style: TextStyle {
                            object: Some(fuju::InlineObject::new(fuju::Size::new(56., 0.))),
                            ..Default::default()
                        },
                    });
                }
                branch.node(
                    0,
                    props,
                    move |view, _| {
                        view.on_edit(move |cx| refreshed.update(cx, |i| *i += 1));
                    },
                    |_| {},
                );
            },
        );
    });
    app.flush();
    let id = app.find("draft").unwrap();
    app.focus(Some(id));
    let bounds = app.text_rects(id, 1..1 + link.len());
    assert_eq!(bounds.len(), 1);
    assert_eq!(bounds[0].width, 56.);
    for step in [1 + link.len(), 1] {
        app.event(Event::TextCommand(TextCommand::Move {
            by: Movement::Left,
            extend: false,
        }));
        assert_eq!(buffer.borrow().cursor(), step);
    }
    app.event(Event::TextCommand(TextCommand::Delete(Movement::Forward)));
    assert_eq!(app.text_input(id).unwrap().text.as_ref(), "a!");
    app.apply_edit(id, TextEdit::Undo);
    assert_eq!(buffer.borrow().text(), label);
    assert_eq!(app.text_rects(id, 1..1 + link.len())[0].width, 56.);
}

#[test]
fn dismissing_a_menu_consumes_its_release_even_when_recomposed_before_up() {
    use fuju::{Button, Event, Placement, PopupMode, PopupOptions, Side};
    let mut releases = None;
    let mut app = App::new(|ui| {
        let open = ui.state(true);
        let ups = ui.state(0);
        releases = Some(ups);
        ui.compose(
            move |rx| open.cloned(rx),
            move |branch, visible: bool| {
                let mut area = Presentation::default();
                area.layout.size.width = length(320.);
                area.layout.size.height = length(210.);
                branch.node(
                    0,
                    area,
                    move |view, _| {
                        view.on_event(move |cx, event| {
                            if matches!(event, Event::PointerUp { .. }) {
                                ups.update(cx, |n| *n += 1);
                            }
                            false
                        });
                    },
                    |_| {},
                );
                if visible {
                    let mut menu = Presentation {
                        test_id: "popup".into(),
                        popup: Some(PopupOptions {
                            mode: PopupMode::NonModal,
                            placement: Placement::Relative {
                                side: Side::Bottom,
                                bounds: Some(fuju::Rect::new(0., 0., 30., 30.)),
                            },
                            ..Default::default()
                        }),
                        ..Default::default()
                    };
                    menu.layout.size.width = length(110.);
                    menu.layout.size.height = length(60.);
                    branch.node(
                        1,
                        menu,
                        move |view, _| {
                            view.on_pointer_down_outside(move |cx, _, _| {
                                open.set(cx, false);
                                true
                            });
                        },
                        |_| {},
                    );
                }
            },
        );
    });
    let releases = releases.unwrap();
    app.flush();
    assert_eq!(app.bounds(app.find("popup").unwrap()).unwrap().y, 30.);
    let position = Point::new(178., 92.);
    for expected in [0, 1] {
        app.event(Event::PointerDown {
            button: Button::Primary,
            position,
            modifiers: Default::default(),
        });
        assert!(app.find("popup").is_none());
        app.event(Event::PointerUp {
            button: Button::Primary,
            position,
            modifiers: Default::default(),
        });
        assert_eq!(app.update(|cx| releases.get(cx)), expected);
    }
}

#[test]
fn tab_stays_inside_a_local_scope_until_it_is_removed() {
    let mut trapped = None;
    let mut app = App::new(|ui| {
        let local = ui.state(true);
        trapped = Some(local);
        ui.compose(
            move |rx| local.cloned(rx),
            |branch, tab_scope| {
                branch.node(
                    0,
                    Presentation {
                        tab_scope,
                        ..Default::default()
                    },
                    |_, _| {},
                    |branch| {
                        branch.once(1, |ui| {
                            ui.text("first").focusable().test_id("first");
                            ui.text("last").focusable().test_id("last");
                        });
                    },
                );
                branch.once(1, |ui| {
                    ui.text("outside").focusable().test_id("outside");
                });
            },
        );
    });
    app.flush();
    let first = app.find("first").unwrap();
    let last = app.find("last").unwrap();
    let outside = app.find("outside").unwrap();
    let tab = |shift| fuju::Event::Key {
        key: "Tab".into(),
        down: true,
        modifiers: fuju::Modifiers {
            shift,
            ..Default::default()
        },
        repeat: false,
    };
    app.focus(Some(last));
    assert!(app.event(tab(false)));
    assert_eq!(app.focused(), Some(first));
    assert!(app.event(tab(true)));
    assert_eq!(app.focused(), Some(last));
    app.update(|cx| trapped.unwrap().set(cx, false));
    assert!(app.event(tab(false)));
    assert_eq!(app.focused(), Some(outside));
}

#[test]
fn selection_tracks_the_current_text_and_drops_a_recycled_paragraph() {
    use std::{cell::RefCell, rc::Rc};
    let mut show = None;
    let current = Rc::new(RefCell::new(fuju::LayoutRef::default()));
    let probe = current.clone();
    let mut app = App::new(|ui| {
        let revision = ui.state(0usize);
        show = Some(revision);
        ui.compose(
            move |rx| revision.get(rx),
            move |branch, rev| {
                if rev >= 2 {
                    return;
                }
                let mut label = Presentation {
                    text: Some("a界e\u{301}".into()),
                    ..Default::default()
                };
                label.layout.size.width = length(180.);
                branch.node(
                    1,
                    label,
                    |v, _| {
                        probe.replace(v.layout_ref());
                    },
                    |_| {},
                );
            },
        )
    });
    app.flush();
    let before = current.borrow().clone();
    let geometry = before.text().unwrap();
    let letter = geometry.selection(1..4).next().unwrap();
    assert_eq!(geometry.character_at(letter.center()), Some(1));
    let mut beyond = letter.center();
    beyond.x += 70.;
    assert_eq!(geometry.character_at(beyond), None);
    assert_eq!(geometry.hit(beyond).unwrap().offset, "a界e\u{301}".len());
    app.update(|cx| show.unwrap().set(cx, 1));
    assert!(!before.attached());
    assert!(current.borrow().geometry().is_some());
    app.update(|cx| show.unwrap().set(cx, 2));
    assert!(!current.borrow().attached());
}

#[test]
fn selection_scroll_is_limited_to_the_gesture_area() {
    let mut area = None;
    let mut app = App::new(|ui| {
        let parent = ui
            .scroll(|ui| {
                ui.text("many rows").height(480.);
            })
            .size(180., 90.)
            .test_id("parent");
        area = Some(parent.target());
        ui.scroll(|ui| {
            ui.text("many more").height(480.);
        })
        .size(180., 90.)
        .test_id("sibling");
    });
    app.flush();
    let parent = app.find("parent").unwrap();
    let sibling = app.find("sibling").unwrap();
    for node in [parent, sibling] {
        let point = app.bounds(node).unwrap().center();
        app.update(|cx| area.unwrap().scroll_at(cx, point, Point::new(0., 45.)));
    }
    assert_eq!(app.scroll_offset(parent), Some(Point::new(0., 45.)));
    assert_eq!(app.scroll_offset(sibling), Some(Point::ZERO));
}

#[test]
fn a_wrapped_inline_child_occupies_the_replaced_range_and_fits_its_line() {
    let mut app = App::new(|ui| {
        ui.compose::<u32, _>(
            |_| (),
            |branch, _| {
                let mut text = Presentation {
                    test_id: "paragraph".into(),
                    text: Some("abc \u{fffc} xyz".into()),
                    inline_offsets: vec![4],
                    ..Default::default()
                };
                text.text_options.wrap = true;
                text.text_options.line_height = Some(17.);
                text.layout.size.width = length(74.);
                branch.node(
                    0,
                    text,
                    |_, _| {},
                    |children| {
                        children.once(1, |ui| {
                            ui.spacer().size(69., 42.).test_id("chip");
                        });
                    },
                );
            },
        );
    });
    app.flush();
    let paragraph = app.find("paragraph").unwrap();
    let child = app.bounds(app.find("chip").unwrap()).unwrap();
    let text = app.text_geometry(paragraph).unwrap();
    let rect = text.selection(4..7).next().unwrap();
    assert_eq!(rect, child);
    assert_eq!(child.height, 42.);
    assert!(child.y >= 17.);
    assert!(
        text.caret(fuju::TextHit {
            offset: 8,
            ..Default::default()
        })
        .y >= child.bottom()
    );
}

#[test]
fn active_options_follow_a_mounted_list_through_reordering_and_removal() {
    use fuju::{Accessibility, Role};
    let mut choices = None;
    let mut app = App::new(|ui| {
        let rows = ui.state((vec![1, 2, 3], 2));
        choices = Some(rows);
        ui.column(|ui| {
            ui.compose(
                move |rx| rows.cloned(rx),
                |branch, (entries, active)| {
                    for entry in entries {
                        let props = Presentation {
                            role: Role::Option,
                            test_id: format!("choice-{entry}"),
                            selected: entry == active,
                            access: Some(
                                Accessibility {
                                    active_option: entry == active,
                                    ..Default::default()
                                }
                                .into(),
                            ),
                            ..Default::default()
                        };
                        branch.node(entry, props, |_, _| {}, |_| {});
                    }
                },
            );
        })
        .role(Role::ListBox);
    });
    app.flush();
    let rows = choices.unwrap();
    let active = |app: &App| {
        app.semantics()
            .into_iter()
            .find(|s| s.role == Role::ListBox)
            .unwrap()
            .active_descendant
    };
    let second = app.find("choice-2").unwrap();
    assert_eq!(active(&app), Some(second));
    app.update(|cx| rows.set(cx, (vec![3, 2, 1], 2)));
    assert_eq!(active(&app), Some(second));
    app.update(|cx| rows.set(cx, (vec![3, 1], 2)));
    assert_eq!(active(&app), None);
    app.update(|cx| rows.set(cx, (vec![3, 1], 1)));
    assert_eq!(active(&app), app.find("choice-1"));
}

#[test]
fn replacing_a_custom_layout_repositions_the_same_child() {
    use fuju::{Element, LayoutChildren, Limits, Rect, Size};
    struct Offset(f32);
    impl Element for Offset {
        fn layout(&mut self, _: Limits, children: &mut LayoutChildren) -> Size {
            children.place(0, Rect::new(self.0, 0., 30., 20.));
            Size::new(150., 25.)
        }
    }
    let mut offset = None;
    let mut app = App::new(|ui| {
        let x = ui.state(10.);
        offset = Some(x);
        ui.compose(
            move |rx| x.get(rx),
            |branch, x| {
                branch.node(
                    1,
                    Presentation::default(),
                    |mut view, _| {
                        view.set_element(Box::new(Offset(x)), true);
                    },
                    |children| {
                        children.once(2, |ui| {
                            ui.text("row").test_id("item");
                        })
                    },
                );
            },
        );
    });
    app.flush();
    let child = app.find("item").unwrap();
    assert_eq!(app.bounds(child).unwrap().x, 10.);
    app.update(|cx| offset.unwrap().set(cx, 40.));
    app.flush();
    assert_eq!(app.find("item"), Some(child));
    assert_eq!(app.bounds(child).unwrap().x, 40.);
}
