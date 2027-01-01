use fuju::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use taffy::prelude::length;

fn panel(name: &str, width: f32, height: f32) -> Presentation {
    let mut p = Presentation {
        test_id: name.into(),
        ..Default::default()
    };
    p.layout.size = taffy::Size {
        width: length(width),
        height: length(height),
    };
    p
}

#[test]
fn refresh_replaces_bindings_but_keeps_the_input_session_and_inbox() {
    let editor = Rc::new(RefCell::new(Editor::new("cat".into())));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let address = Rc::new(RefCell::new(None));
    let disposed = Rc::new(Cell::new(false));
    let mut state = None;
    let mut app = App::new(|ui| {
        let version = ui.state(0);
        let old = ui.state(Color::RED);
        let new = ui.state(Color::BLUE);
        state = Some((version, old));
        let editor = editor.clone();
        let edits = edits.clone();
        let address = address.clone();
        let disposed = disposed.clone();
        ui.compose(
            move |rx| version.get(rx),
            move |out, pass| {
                if pass == 2 {
                    return;
                }
                let mut field = panel("entry", 140., 32.);
                field.editor = Some(editor.clone());
                field.transform = Affine::translate(3.25 + pass as f32, 5.5);
                out.node(
                    "draft",
                    field,
                    |mut v, mounted| {
                        if !mounted {
                            // Sibling overlays can still anchor to the last placement.
                            assert!(editor.borrow().geometry().is_some());
                        }
                        if mounted {
                            let closed = disposed.clone();
                            v.on_dispose(move || closed.set(true));
                            *address.borrow_mut() = Some(v.inbox(move |cx, n| {
                                version.set(cx, n);
                            }));
                            v.take_focus();
                        }
                        let editor = editor.clone();
                        let edits = edits.clone();
                        v.background(if pass == 0 { old } else { new })
                            .on_edit(move |_| {
                                edits
                                    .borrow_mut()
                                    .push((pass, editor.borrow().is_composing()));
                            });
                    },
                    |_| {},
                );
            },
        );
    });
    app.flush();
    let id = app.find("entry").unwrap();
    assert_eq!(app.focused(), Some(id));
    assert!(app.apply_edit(
        id,
        TextEdit::Mark {
            range: Some(0..3),
            text: "小".into(),
            selection: None,
        }
    ));
    let before = editor.borrow().geometry().unwrap();
    address.borrow().as_ref().unwrap().send(1).unwrap();
    app.flush();
    assert_eq!(app.find("entry"), Some(id));
    assert_eq!(app.focused(), Some(id));
    assert!(editor.borrow().is_composing());
    assert_eq!(
        editor.borrow().geometry().unwrap().transform.tx,
        before.transform.tx + 1.
    );
    assert!(app.apply_edit(id, TextEdit::Unmark));
    assert_eq!(*edits.borrow(), [(0, true), (1, false)]);
    assert_eq!(editor.borrow().text(), "小");
    let (version, old) = state.unwrap();
    app.update(|cx| old.set(cx, Color::GREEN));
    assert!(app.scene().items.iter().any(|d| matches!(
        d.paint,
        Paint::Quad {
            color: Color::BLUE,
            ..
        }
    )));
    assert!(!disposed.get());
    app.update(|cx| version.set(cx, 2));
    assert!(disposed.get());
    assert!(editor.borrow().geometry().is_none());
    assert!(address.borrow().as_ref().unwrap().send(0).is_err());
}

#[test]
fn geometry_feedback_tracks_placed_children_and_programmatic_edge_scroll() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let target = Rc::new(Cell::new(None));
    let mut app = App::new(|ui| {
        let offset = ui.state(0.);
        let calls = calls.clone();
        let target = target.clone();
        ui.compose(
            move |rx| offset.get(rx),
            move |out, previous| {
                let mut viewport = panel("scroll", 108., 60.);
                viewport.layout.overflow.y = taffy::Overflow::Scroll;
                viewport.transform = Affine::translate(5., 3.25);
                out.node(
                    1,
                    viewport,
                    |mut v, _| {
                        v.observe_geometry(move |cx, g| {
                            offset.set(cx, g.scroll.y);
                        });
                        let calls = calls.clone();
                        v.observe_children(move |_, boxes| {
                            calls.borrow_mut().push((previous, boxes[0].y));
                        });
                    },
                    |out| {
                        out.node(
                            2,
                            panel("doc", 100., 160.),
                            |v, _| {
                                target.set(Some(v.target()));
                                v.place(|p| assert_eq!(p.inherited, p.bounds().origin()));
                            },
                            |_| {},
                        );
                    },
                );
            },
        );
    });
    app.flush();
    let id = app.find("scroll").unwrap();
    let doc = target.get().unwrap();
    app.update(|cx| doc.scroll_at(cx, Point::new(10., 20.), Point::new(0., 12.5)));
    assert_eq!(app.scroll_offset(id), Some(Point::new(0., 12.5)));
    app.update(|cx| doc.scroll_at(cx, Point::new(155., 20.), Point::new(0., 12.5)));
    app.update(|cx| doc.scroll_at(cx, Point::new(10., 20.), Point::new(0., 1.)));
    assert_eq!(*calls.borrow(), [(0., 3.25), (0., -9.25), (12.5, -10.25)]);
    app.scene();
    assert!(!app.needs_frame());
}

#[test]
fn late_mount_and_controlled_popup_keep_focus_and_selection_distinct() {
    let mut app = App::new(|ui| {
        ui.text("first").test_id("first").focusable();
    });
    app.flush();
    let first = app.find("first");
    app.focus(first);
    let open = app.mount(|ui| {
        let open = ui.state(false);
        ui.compose(
            move |rx| open.get(rx),
            move |out, visible| {
                if !visible {
                    return;
                }
                let mut menu = panel("menu", 150., 72.);
                menu.role = Role::Menu;
                menu.popup = Some(PopupOptions::default());
                out.node(
                    "menu",
                    menu,
                    |view, _| {
                        view.on_event(move |cx, ev| {
                            if *ev == Event::Dismiss {
                                open.set(cx, false);
                                return true;
                            }
                            false
                        });
                    },
                    |out| {
                        let mut group = panel("items", 150., 48.);
                        group.tab_scope = true;
                        out.node(
                            "items",
                            group,
                            |_, _| {},
                            |out| {
                                for name in ["a", "b"] {
                                    let mut item = panel(name, 120., 24.);
                                    item.focusable = true;
                                    item.role = Role::MenuItem;
                                    item.access = Some(std::sync::Arc::new(Accessibility {
                                        active_option: name == "b",
                                        ..Default::default()
                                    }));
                                    out.node(name, item, |_, _| {}, |_| {});
                                }
                            },
                        );
                        let mut footer = panel("footer", 100., 24.);
                        footer.focusable = true;
                        out.node("footer", footer, |_, _| {}, |_| {});
                    },
                );
            },
        );
        open
    });
    app.update(|cx| open.set(cx, true));
    let menu = app.find("menu").unwrap();
    let tree = app.semantics();
    let active = tree
        .iter()
        .find(|s| s.id == menu)
        .unwrap()
        .active_descendant;
    assert_eq!(active, Some(app.find("b").unwrap()));
    for name in ["a", "b", "a"] {
        assert_eq!(app.focused(), Some(app.find(name).unwrap()));
        assert!(app.key_input(KeyInput::press("Tab", Modifiers::default())));
    }
    assert!(app.key_input(KeyInput::press("Escape", Modifiers::default())));
    assert!(app.find("menu").is_none());
    assert_eq!(app.focused(), first);
}

#[test]
fn marks_and_links_reuse_shaping_and_clipped_text_fades_at_the_reading_end() {
    let mut stage = None;
    let mut app = App::new(|ui| {
        let step = ui.state(0);
        stage = Some(step);
        ui.compose(
            move |rx| step.get(rx),
            |out, step| {
                let mut p = panel("line", 62., 30.);
                p.text = Some(
                    if step < 2 {
                        "ordinary text on one line"
                    } else {
                        "אבגדה וזחטי כלמנס עפצקר שת"
                    }
                    .into(),
                );
                p.text_options.fade = 12.5;
                if step == 1 {
                    p.text_marks.push((0..4, Color::RED));
                    p.links.push(0..4);
                }
                if step == 3 {
                    p.layout.size.width = length(500.);
                }
                out.node(1, p, |_, _| {}, |_| {});
            },
        );
    });
    let step = stage.unwrap();
    let mut frame = app.scene();
    let id = app.find("line").unwrap();
    let paragraph = app.text_geometry(id).unwrap();
    let ramp = |s: &Scene| {
        s.items
            .iter()
            .flat_map(|d| d.clips.iter())
            .find(|c| c.fade != 0.)
            .map(|c| c.fade)
    };
    assert_eq!(ramp(&frame), Some(12.5));
    app.update(|cx| step.set(cx, 1));
    assert!(Rc::ptr_eq(
        &paragraph.layout,
        &app.text_geometry(id).unwrap().layout
    ));
    let mark = paragraph.selection(0..4).next().unwrap();
    app.event(Event::PointerMove(Point::new(mark.x + 2., mark.y + 4.)));
    assert_eq!(app.cursor(), Cursor::Pointer);
    frame = app.scene();
    assert!(frame.items.iter().any(|d| matches!(
        d.paint,
        Paint::Quad {
            color: Color::RED,
            ..
        }
    )));
    app.update(|cx| step.set(cx, 2));
    assert_ne!(app.cursor(), Cursor::Pointer);
    assert_eq!(ramp(&app.scene()), Some(-12.5));
    app.update(|cx| step.set(cx, 3));
    assert_eq!(ramp(&app.scene()), None);
}

#[test]
fn reconfiguring_a_layout_keeps_its_children_placeable() {
    struct Center;
    impl Element for Center {
        fn layout(&mut self, bounds: Limits, children: &mut LayoutChildren) -> Size {
            let size = children.measure(0, Limits::loose(bounds.max));
            children.place(0, Rect::from(size).offset(Point::new(5.5, 3.25)));
            bounds.constrain(size)
        }
    }
    let mut app = App::new(|_| {});
    let custom = app.mount(|ui| {
        let custom = ui.state(true);
        ui.compose(
            move |rx| custom.get(rx),
            |out, active| {
                out.node(
                    0,
                    panel("holder", 80., 36.),
                    |mut view, _| {
                        if active {
                            view.set_element(Box::new(Center), true);
                        }
                    },
                    |out| out.node(1, panel("child", 14., 22.), |_, _| {}, |_| {}),
                );
            },
        );
        custom
    });
    app.flush();
    let child = app.find("child").unwrap();
    assert_eq!(app.bounds(child).unwrap().x, 5.5);
    for mode in [false, true] {
        app.update(|cx| custom.set(cx, mode));
        assert_eq!(app.bounds(child).unwrap().x, if mode { 5.5 } else { 0. });
    }
}

#[test]
fn an_absolute_descendant_fills_its_box_inside_a_custom_container() {
    struct Inset;
    impl Element for Inset {
        fn layout(&mut self, limits: Limits, children: &mut LayoutChildren) -> Size {
            children.place(0, Rect::new(6.25, 9.5, 76., 53.));
            limits.constrain(Size::new(96., 80.))
        }
    }
    let mut app = App::new(|ui| {
        ui.compose(
            |_| (),
            |out, ()| {
                out.node(
                    1,
                    panel("outer", 96., 80.),
                    |mut v, _| v.set_element(Box::new(Inset), true),
                    |out| {
                        out.node(
                            2,
                            panel("inner", 76., 53.),
                            |_, _| {},
                            |out| {
                                let mut overlay = Presentation {
                                    test_id: "fill".into(),
                                    ..Default::default()
                                };
                                overlay.layout.position = taffy::Position::Absolute;
                                overlay.layout.inset = taffy::Rect {
                                    left: length(0.),
                                    right: length(0.),
                                    top: length(0.),
                                    bottom: length(0.),
                                };
                                out.node(3, overlay, |_, _| {}, |_| {});
                            },
                        );
                    },
                );
            },
        );
    });
    app.flush();
    let rect = app.bounds(app.find("fill").unwrap()).unwrap();
    assert_eq!(rect, Rect::new(6.25, 9.5, 76., 53.));
}

#[test]
fn configuring_a_preserved_box_can_add_paint_and_reflow_text() {
    let mut app = App::new(|_| {});
    let styled = app.mount(|ui| {
        let styled = ui.state(false);
        ui.compose(
            move |rx| styled.get(rx),
            |out, styled| {
                let mut props = panel("label", 80., 120.);
                props.text = Some("After a change, wrap this long line.".into());
                out.node(
                    0,
                    props,
                    |view, _| {
                        if styled {
                            view.wrap().shadow(Point::new(1., 4.), 3., Color::BLUE);
                        }
                    },
                    |_| {},
                );
            },
        );
        styled
    });
    app.scene();
    let id = app.find("label").unwrap();
    assert_eq!(app.text_geometry(id).unwrap().layout.lines.len(), 1);
    app.update(|cx| styled.set(cx, true));
    let frame = app.scene();
    assert!(app.text_geometry(id).unwrap().layout.lines.len() > 1);
    assert!(
        frame
            .items
            .iter()
            .any(|d| matches!(d.paint, Paint::BoxShadow { .. }))
    );
}

#[test]
fn returning_to_flex_reveals_children_previously_excluded_from_custom_layout() {
    struct Empty;
    impl Element for Empty {
        fn layout(&mut self, limits: Limits, children: &mut LayoutChildren) -> Size {
            assert!(children.is_empty());
            limits.min
        }
    }
    let mut app = App::new(|_| {});
    let hidden = app.mount(|ui| {
        let hidden = ui.state(true);
        ui.compose(
            move |rx| hidden.get(rx),
            |out, hidden| {
                out.node(
                    1,
                    panel("holder", 72., 33.),
                    |mut view, _| {
                        if hidden {
                            view.set_element(Box::new(Empty), true);
                        }
                    },
                    |out| {
                        let mut child = panel("child", 25., 17.);
                        child.hidden = hidden;
                        out.node(2, child, |_, _| {}, |_| {});
                    },
                );
            },
        );
        hidden
    });
    app.flush();
    let child = app.find("child").unwrap();
    assert!(app.bounds(child).is_none());
    app.update(|cx| hidden.set(cx, false));
    assert_eq!(app.bounds(child).unwrap().size(), Size::new(25., 17.));
}

#[test]
fn a_collector_sees_each_presented_fragment_once_even_when_its_key_is_reused() {
    let fragments = Rc::new(RefCell::new(Vec::new()));
    let mut revision = None;
    let mut app = App::new(|ui| {
        let tick = ui.state(0);
        revision = Some(tick);
        let fragments = fragments.clone();
        ui.compose(
            move |rx| tick.get(rx),
            move |branch, _| {
                let mut label = panel("label", 120., 30.);
                label.text = Some("fragment".into());
                branch.node(
                    "segment",
                    label,
                    |v, _| {
                        fragments.borrow_mut().push(v.layout_ref());
                    },
                    |_| {},
                );
            },
        );
    });
    app.flush();
    let id = app.find("label").unwrap();
    assert!(fragments.borrow()[0].text().is_some());
    app.update(|cx| revision.unwrap().set(cx, 1));
    assert_eq!(app.find("label"), Some(id));
    let refs = fragments.borrow();
    assert!(!refs[0].attached());
    assert!(refs[0].text().is_none());
    assert!(refs[1].text().is_some());
}

#[test]
fn auxiliary_actions_can_work_on_a_focused_field_without_blurring_it() {
    let mut state = None;
    let mut app = App::new(|ui| {
        let text = ui.state(String::new());
        let count = ui.state(0);
        state = Some(count);
        ui.text_field(text).test_id("draft").size(140., 32.);
        ui.compose(
            |_| (),
            move |branch, _| {
                let mut menu = panel("edit", 160., 62.);
                menu.popup = Some(PopupOptions {
                    mode: PopupMode::NonModal,
                    placement: Placement::At(Point::new(60., 90.)),
                    ..Default::default()
                });
                branch.node(
                    "menu",
                    menu,
                    |_, _| {},
                    |branch| {
                        let mut action = panel("action", 140., 30.);
                        action.clickable = true;
                        branch.node(
                            "action",
                            action,
                            |v, _| {
                                v.on_event(move |cx, event| {
                                    if *event != Event::Activate {
                                        return false;
                                    }
                                    count.update(cx, |n| *n += 1);
                                    true
                                });
                            },
                            |_| {},
                        );
                        branch.node(
                            "other",
                            panel("other", 140., 30.),
                            |v, _| {
                                v.focusable();
                            },
                            |_| {},
                        );
                    },
                );
            },
        );
    });
    app.flush();
    let field = app.find("draft").unwrap();
    app.focus(Some(field));
    app.event(Event::Preedit {
        text: "abc".into(),
        selection: None,
    });
    let p = app.bounds(app.find("action").unwrap()).unwrap().center();
    for phase in [Touch::Start, Touch::End] {
        app.touch(1, phase, p);
    }
    assert_eq!(app.focused(), Some(field));
    let click = |app: &mut App, position| {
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
    click(&mut app, p);
    assert_eq!(app.focused(), Some(field));
    assert_eq!(app.text_input(field).unwrap().marked, Some(0..3));
    assert_eq!(app.peek(|rx| state.unwrap().get(rx)), 2);
    let other = app.find("other").unwrap();
    let p = app.bounds(other).unwrap().center();
    click(&mut app, p);
    assert_eq!(app.focused(), Some(other));
}

#[test]
fn an_inline_suggestion_can_accept_the_marked_text_before_the_field_blurs() {
    let mut observed = None;
    let mut app = App::new(|ui| {
        let text = ui.state(String::new());
        let field = ui
            .text_field(text)
            .size(150., 30.)
            .test_id("field")
            .target();
        let accepted = ui.state(false);
        observed = Some(accepted);
        ui.compose(
            |_| (),
            move |branch, _| {
                let mut suggestion = panel("suggestion", 150., 24.);
                suggestion.clickable = true;
                branch.node(
                    "row",
                    suggestion,
                    |view, _| {
                        view.on_event(move |cx, event| {
                            if *event == Event::Activate {
                                field.edit(cx, TextEdit::Unmark);
                                accepted.set(cx, true);
                                return true;
                            }
                            false
                        });
                    },
                    |_| {},
                );
            },
        );
        ui.column(|_| {}).size(150., 20.).test_id("space");
    });
    app.flush();
    let field = app.find("field").unwrap();
    app.focus(Some(field));
    app.event(Event::Preedit {
        text: "选".into(),
        selection: None,
    });
    let tap = |app: &mut App, key: &str| {
        let p = app.bounds(app.find(key).unwrap()).unwrap().center();
        app.touch(1, Touch::Start, p);
        app.touch(1, Touch::End, p);
    };
    tap(&mut app, "suggestion");
    assert!(app.peek(|rx| observed.unwrap().get(rx)));
    assert_eq!(app.focused(), Some(field));
    assert_eq!(app.field(field).unwrap().text, "选");
    assert_eq!(app.text_input(field).unwrap().marked, None);
    tap(&mut app, "space");
    assert_eq!(app.focused(), None);
}
