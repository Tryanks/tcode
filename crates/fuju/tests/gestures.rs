use fuju::*;
use std::{cell::RefCell, rc::Rc, time::Duration};

#[test]
fn scroll_ownership_and_zoom_obey_the_event_source() {
    let log = Rc::new(RefCell::new(vec![]));
    let mut app = App::new(|ui| {
        let events = log.clone();
        ui.scroll(|ui| {
            ui.scroll(|ui| {
                ui.column(|_| {}).height(200.);
            })
            .height(90.)
            .layout(|s| s.flex_shrink = 0.)
            .test_id("inner")
            .on_event(move |_, e| {
                if let Event::Scrolled { source, .. } = e {
                    events.borrow_mut().push(*source);
                }
                false
            });
            ui.column(|_| {}).height(400.);
        })
        .height(150.)
        .test_id("outer")
        .on_event(|cx, e| {
            matches!(e, Event::Scroll { .. }) && cx.event_info().unwrap().modifiers.ctrl
        });
    });
    let p = Point::new(4., 6.);
    let delta = Point::new(0., 150.);
    let inner = app.find("inner").unwrap();
    let outer = app.find("outer").unwrap();
    let m = Modifiers::default();
    assert!(app.wheel(p, delta, m, WheelInput::Trackpad(Touch::Start)));
    assert_eq!(app.scroll_offset(inner).unwrap().y, 110.);
    app.wheel(
        Point::new(8., 123.),
        delta,
        m,
        WheelInput::Trackpad(Touch::End),
    );
    assert_eq!(app.scroll_offset(outer).unwrap().y, 0.);
    for phase in [Touch::Start, Touch::Move, Touch::End] {
        assert!(app.wheel(Point::new(8., 123.), delta, m, WheelInput::Momentum(phase)));
        assert_eq!(app.scroll_offset(outer).unwrap().y, 0.);
    }
    assert!(app.wheel(p, delta, Modifiers { ctrl: true, ..m }, WheelInput::Notch));
    assert_eq!(app.scroll_offset(outer).unwrap().y, 0.);
    app.wheel(p, Point::new(0., 15.), m, WheelInput::Notch);
    assert_eq!(app.scroll_offset(outer).unwrap().y, 15.);
    app.scroll_to(inner, Point::ZERO);
    app.flush();
    assert_eq!(
        *log.borrow(),
        [ScrollSource::Trackpad, ScrollSource::Program]
    );
}

#[test]
fn a_precise_wheel_stays_with_the_handler_that_consumed_the_first_delta() {
    let accepted = Rc::new(RefCell::new(0.));
    let mut app = App::new(|ui| {
        let received = accepted.clone();
        ui.scroll(|ui| {
            ui.column(|_| {}).size(100., 80.).on_event(move |_, event| {
                if let Event::Scroll { delta, .. } = event {
                    *received.borrow_mut() += delta.y;
                    return true;
                }
                false
            });
            ui.column(|_| {}).size(100., 400.);
        })
        .size(100., 150.)
        .test_id("page");
    });
    let page = app.find("page").unwrap();
    let delta = Point::new(0., 21.);
    for (y, phase) in [(20., Touch::Start), (120., Touch::Move), (120., Touch::End)] {
        assert!(app.wheel(
            Point::new(20., y),
            delta,
            Modifiers::default(),
            WheelInput::Trackpad(phase)
        ));
    }
    assert_eq!(*accepted.borrow(), 63.);
    assert_eq!(app.scroll_offset(page), Some(Point::ZERO));
}

#[test]
fn pixel_scroll_packets_without_phases_stop_chaining_until_the_next_gesture() {
    let mut app = App::new(|ui| {
        ui.scroll(|ui| {
            ui.scroll(|ui| {
                ui.column(|_| {}).size(100., 130.);
            })
            .size(100., 80.)
            .layout(|s| s.flex_shrink = 0.)
            .test_id("nested");
            ui.column(|_| {}).size(100., 400.);
        })
        .size(100., 150.)
        .test_id("page");
    });
    let inner = app.find("nested").unwrap();
    let outer = app.find("page").unwrap();
    let scroll = |app: &mut App, ms| {
        app.wheel(
            Point::new(30., 30.),
            Point::new(0., 60.),
            Modifiers::default(),
            WheelInput::Pixels(Duration::from_millis(ms)),
        )
    };
    scroll(&mut app, 0);
    assert_eq!(app.scroll_offset(inner).unwrap().y, 50.);
    app.advance(Duration::from_secs(1));
    scroll(&mut app, 16);
    assert_eq!(app.scroll_offset(outer).unwrap().y, 0.);
    scroll(&mut app, 1000);
    assert_eq!(app.scroll_offset(outer).unwrap().y, 60.);
}

#[test]
fn holding_or_pinching_a_surface_cancels_its_tap() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut app = App::new(|ui| {
        let log = log.clone();
        ui.column(|_| {})
            .size(200., 100.)
            .on_activate(|_| panic!("tap must be cancelled"))
            .on_event(move |cx, e| match e {
                Event::LongPress { .. } => {
                    assert_eq!(cx.event_info().unwrap().pointer, PointerKind::Touch);
                    log.borrow_mut().push(0.);
                    true
                }
                Event::Pinch {
                    phase: Touch::Move,
                    scale,
                    ..
                } => {
                    log.borrow_mut().push(*scale);
                    true
                }
                _ => false,
            });
    });
    let p = Point::new(10., 10.);
    app.touch(1, Touch::Start, p);
    app.advance(Duration::from_secs(1));
    app.touch(1, Touch::End, p);
    app.touch(2, Touch::Start, p);
    app.touch(3, Touch::Start, Point::new(30., 10.));
    app.touch(3, Touch::Move, Point::new(60., 10.));
    app.touch(2, Touch::End, p);
    app.touch(3, Touch::End, p);
    assert_eq!(*log.borrow(), [0., 2.5]);
    assert!(app.focused().is_none());
}

#[test]
fn a_window_handler_can_address_a_focus_scope_without_stealing_focus() {
    let mut app = App::new(|ui| {
        let value = ui.state(0);
        let target = ui
            .column(|ui| {
                ui.text("one").tab_index(2).test_id("one");
                ui.text("two").tab_index(1).test_id("two");
            })
            .on_action(move |cx, n: &i32| value.set(cx, *n))
            .target();
        ui.text(value.select(i32::to_string));
        ui.root()
            .on_shortcut("F2", Modifiers::default(), move |cx| target.action(cx, 14));
    });
    let key = |name: &str| Event::Key {
        key: name.into(),
        down: true,
        repeat: false,
        modifiers: Modifiers::default(),
    };
    assert!(app.event(key("F2")));
    assert!(app.semantics().iter().any(|n| n.name == "14"));
    assert!(app.focused().is_none());
    app.event(key("Tab"));
    assert_eq!(app.focused(), app.find("two"));
    app.event(key("Tab"));
    assert_eq!(app.focused(), app.find("one"));
}

#[test]
fn a_drag_survives_unmounting_its_source_and_drops_in_target_coordinates() {
    let mut app = App::new(|ui| {
        let source = ui.state(true);
        let result = ui.state(String::new());
        let drag = ui.window().drag();
        let pointer = ui.window().pointer();
        ui.show(drag.select(Option::is_some), move |ui| {
            ui.text(drag.select(|payload| {
                format!("{:?}", payload.as_ref().and_then(|d| d.get::<usize>()))
            }))
            .position(pointer.select(|p| p.unwrap_or_default()))
            .pointer_events(PointerEvents::None)
            .test_id("preview");
        });
        ui.show(source, move |ui| {
            ui.text("source")
                .size(50., 40.)
                .test_id("source")
                .drag_source(move |cx, _| {
                    source.set(cx, false);
                    Some(42usize)
                })
                .on_activate(|_| panic!("drag activated the source"));
        });
        ui.text(result)
            .position(Point::new(75.5, 12.))
            .size(80., 36.)
            .on_drop(move |cx, value: &usize, p| result.set(cx, format!("{value} at {}", p.x)));
    });
    let button = Button::Primary;
    let modifiers = Modifiers::default();
    app.event(Event::PointerDown {
        position: Point::new(10., 15.),
        button,
        modifiers,
    });
    let position = Point::new(85., 20.);
    app.event(Event::PointerMove(position));
    assert!(app.find("source").is_none());
    assert_eq!(app.drag_data().unwrap().get::<usize>(), Some(&42));
    let preview = app.find("preview").unwrap();
    assert_eq!(app.bounds(preview).unwrap().origin(), position);
    app.event(Event::PointerUp {
        position,
        button,
        modifiers,
    });
    assert!(app.drag_data().is_none());
    assert!(app.bounds(preview).is_none());
    assert!(app.semantics().iter().any(|n| n.name == "42 at 9.5"));
}

#[test]
fn escape_reports_cancellation_even_if_the_dragged_row_is_gone() {
    let results = Rc::new(RefCell::new(Vec::new()));
    let mut app = App::new(|ui| {
        let result = results.clone();
        ui.root().on_capture(move |_, event| {
            if let Event::DragFinished { accepted } = event {
                result.borrow_mut().push(*accepted);
            }
            false
        });
        let shown = ui.state(true);
        ui.show(shown, move |ui| {
            ui.text("Move")
                .test_id("row")
                .size(80., 44.)
                .drag_source(move |cx, _| {
                    shown.set(cx, false);
                    Some(1usize)
                });
        });
    });
    let modifiers = Modifiers::default();
    let button = Button::Primary;
    app.event(Event::PointerDown {
        position: Point::new(12., 6.),
        button,
        modifiers,
    });
    let position = Point::new(45., 64.);
    app.event(Event::PointerMove(position));
    assert!(app.find("row").is_none());
    assert!(app.drag_data().is_some());
    assert!(app.event(Event::Key {
        key: "Escape".to_owned(),
        down: true,
        modifiers,
        repeat: false
    }));
    app.event(Event::PointerUp {
        position,
        button,
        modifiers,
    });
    assert!(app.drag_data().is_none());
    assert_eq!(&*results.borrow(), &[false]);
}

#[test]
fn window_input_signals_separate_pointer_motion_from_changes_of_modality() {
    let updates = Rc::new(std::cell::Cell::new(0));
    let mut app = App::new(|ui| {
        let input = ui.window().input();
        let updates = updates.clone();
        ui.effect(
            move |rx| input.get(rx),
            move |_, _| updates.set(updates.get() + 1),
        );
        ui.text("area").size(200., 100.).on_activate(|_| {});
    });
    let input = app.window().input();
    let pointer = app.window().pointer();
    let status = |app: &App| app.peek(|rx| input.get(rx));
    let position = |app: &App| app.peek(|rx| pointer.get(rx));
    app.event(Event::PointerMove(Point::new(5., 5.)));
    let before = updates.get();
    let p = Point::new(18., 16.);
    app.event(Event::PointerMove(p));
    assert_eq!(position(&app), Some(p));
    assert_eq!(updates.get(), before);
    app.event(Event::PointerLeave);
    assert_eq!(position(&app), None);
    app.touch(19, Touch::Start, p);
    app.touch(19, Touch::End, p);
    assert_eq!(position(&app), None);
    assert_eq!(
        status(&app).device,
        Some(InputDevice::Pointer(PointerKind::Touch))
    );
    assert_eq!(status(&app).focused, app.hit_test(p));
    let modifiers = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    app.key_input(KeyInput::press("Alt", modifiers));
    assert_eq!(status(&app).device, Some(InputDevice::Keyboard));
    assert_eq!(status(&app).modifiers, modifiers);
    app.event(Event::WindowFocus(false));
    assert_eq!(status(&app).modifiers, Modifiers::default());
}

#[test]
fn middle_scroll_stays_over_the_original_target_and_respects_claimed_presses() {
    let mut app = App::new(|ui| {
        let origin = ui.window().middle_scroll();
        ui.scroll(|ui| {
            ui.column(|_| {}).height(1000.).on_event(
                |_, event| matches!(event,Event::PointerDown{position,..} if position.x<10.),
            );
        })
        .size(120., 100.)
        .middle_scroll(true)
        .test_id("long");
        ui.text(bind(move |rx: &Rx| {
            if origin.get(rx).is_some() {
                "panning"
            } else {
                "idle"
            }
            .to_owned()
        }));
    });
    let list = app.find("long").unwrap();
    let button = Button::Middle;
    let modifiers = Modifiers::default();
    let to = Point::new(140., 180.);
    let press = |app: &mut App, x| {
        app.event(Event::PointerDown {
            position: Point::new(x, 20.),
            button,
            modifiers,
        });
        app.event(Event::PointerMove(to));
        app.advance(std::time::Duration::from_millis(20));
    };
    press(&mut app, 4.);
    assert_eq!(app.scroll_offset(list), Some(Point::ZERO));
    app.event(Event::PointerUp {
        position: to,
        button,
        modifiers,
    });
    press(&mut app, 30.);
    assert!(app.semantics().iter().any(|n| n.name == "panning"));
    let offset = app.scroll_offset(list).unwrap();
    assert!(offset.y > 0.);
    app.event(Event::PointerUp {
        position: to,
        button,
        modifiers,
    });
    app.advance(std::time::Duration::from_millis(50));
    assert_eq!(app.scroll_offset(list), Some(offset));
    assert!(app.semantics().iter().any(|n| n.name == "idle"));
}

#[test]
fn horizontal_pans_can_claim_a_contact_without_a_tap_or_vertical_scroll() {
    for trackpad in [true, false] {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut app = App::new(|ui| {
            let log = log.clone();
            ui.scroll(|ui| {
                ui.text("Swipe")
                    .width(140.)
                    .on_activate(|_| panic!("drag activated the row"))
                    .height(80.)
                    .on_capture(move |_, event| {
                        if let Event::Pan {
                            phase,
                            origin,
                            travel,
                        } = event
                        {
                            log.borrow_mut().push((*phase, *origin, *travel));
                            return travel.x.abs() > 10.;
                        }
                        false
                    });
                ui.column(|_| {}).height(300.);
            })
            .height(120.)
            .test_id("list");
        });
        let start = Point::new(32., 32.);
        let moved = Point::new(-25., -11.);
        if trackpad {
            for (phase, delta) in [
                (Touch::Start, Point::ZERO),
                (Touch::Move, Point::ZERO - moved),
                (Touch::End, Point::ZERO),
            ] {
                app.wheel(
                    start,
                    delta,
                    Modifiers::default(),
                    WheelInput::Trackpad(phase),
                );
            }
            app.wheel(
                start,
                Point::ZERO - moved,
                Modifiers::default(),
                WheelInput::Momentum(Touch::Start),
            );
        } else {
            app.touch(1, Touch::Start, start);
            app.touch(1, Touch::Move, start + moved);
            app.touch(1, Touch::End, start + moved);
        }
        assert_eq!(
            *log.borrow(),
            if trackpad {
                vec![
                    (Touch::Start, start, Point::ZERO),
                    (Touch::Move, start, moved),
                    (Touch::End, start, moved),
                ]
            } else {
                vec![(Touch::Start, start, moved), (Touch::End, start, moved)]
            }
        );
        let list = app.find("list").unwrap();
        assert_eq!(app.scroll_offset(list), Some(Point::ZERO));
    }
}

#[test]
fn middle_pan_stays_in_the_pressed_viewport_and_stops_when_the_owner_leaves() {
    let mut mounted = None;
    let mut app = App::new(|ui| {
        let open = ui.state(true);
        mounted = Some(open);
        ui.scroll(|ui| {
            ui.show(open, |ui| {
                ui.scroll(|ui| {
                    let field = ui.state(String::new());
                    ui.text_field(field).size(70., 24.);
                    ui.column(|_| {}).height(300.);
                })
                .middle_scroll(true)
                .on_event(|_, ev| {
                    if let Event::Scrolled { source, .. } = ev {
                        assert_eq!(*source, ScrollSource::MiddleButton);
                    }
                    false
                })
                .height(100.)
                .layout(|s| s.flex_shrink = 0.)
                .test_id("inner");
            });
            ui.column(|_| {}).height(600.);
        })
        .height(250.)
        .middle_scroll(true)
        .test_id("outer");
    });
    let inner = app.find("inner").unwrap();
    let outer = app.find("outer").unwrap();
    let pan = app.window().middle_scroll();
    let origin = |app: &App| app.peek(|rx| pan.get(rx));
    let down = |y| Event::PointerDown {
        button: Button::Middle,
        position: Point::new(10., y),
        modifiers: Modifiers::default(),
    };
    app.event(down(5.));
    assert_eq!(origin(&app), None);
    assert!(app.event(down(60.)));
    let marker = origin(&app).unwrap();
    assert_eq!(marker.target, inner);
    assert!(marker.vertical && !marker.horizontal);
    let frame = Duration::from_millis(16);
    app.event(Event::PointerMove(Point::new(190., 61.)));
    app.advance(frame);
    assert_eq!(app.scroll_offset(inner), Some(Point::ZERO));
    let position = Point::new(14., 206.);
    app.event(Event::PointerMove(position));
    app.advance(frame);
    let first = app.scroll_offset(inner).unwrap().y;
    assert!(first > 0.);
    app.advance(frame);
    let second = app.scroll_offset(inner).unwrap().y;
    assert!(second > first);
    app.event(Event::PointerUp {
        position,
        button: Button::Middle,
        modifiers: Modifiers::default(),
    });
    app.advance(frame);
    assert_eq!(origin(&app), None);
    assert_eq!(app.scroll_offset(inner).unwrap().y, second);
    assert!(app.event(down(60.)));
    app.event(Event::PointerMove(position));
    app.update(|cx| mounted.unwrap().set(cx, false));
    assert_eq!(origin(&app), None);
    app.advance(frame);
    assert_eq!(app.scroll_offset(outer), Some(Point::ZERO));
}

#[test]
fn a_captured_swipe_follows_the_owner_after_the_hit_child_leaves() {
    let log = Rc::new(RefCell::new(Vec::new()));
    let mut app = App::new(|ui| {
        let events = log.clone();
        ui.scroll(|ui| {
            let show = ui.state(true);
            ui.column(|ui| {
                ui.show(show, |ui| {
                    ui.text("row")
                        .size(120., 64.)
                        .on_activate(|_| panic!("swipe became a tap"))
                        .test_id("child");
                });
            })
            .height(600.)
            .on_capture(move |cx, event| {
                if let Event::Pan {
                    phase,
                    origin,
                    travel,
                } = *event
                {
                    if phase == Touch::Start {
                        if travel.x.abs() <= travel.y.abs() {
                            return false;
                        }
                        show.set(cx, false);
                    }
                    events.borrow_mut().push((phase, origin, travel));
                    return true;
                }
                false
            });
        })
        .size(120., 150.)
        .test_id("list");
    });
    let list = app.find("list").unwrap();
    let origin = Point::new(11., 50.);
    app.touch(1, Touch::Start, origin);
    app.touch(1, Touch::Move, Point::new(14., 48.));
    assert!(log.borrow().is_empty());
    app.touch(1, Touch::Move, Point::new(40., 49.));
    assert!(app.find("child").is_none());
    app.touch(1, Touch::Move, Point::new(192., 25.));
    app.touch(1, Touch::End, Point::new(220., 18.));
    assert_eq!(
        *log.borrow(),
        [
            (Touch::Start, origin, Point::new(29., -1.)),
            (Touch::Move, origin, Point::new(181., -25.)),
            (Touch::End, origin, Point::new(209., -32.)),
        ]
    );
    assert_eq!(app.scroll_offset(list), Some(Point::ZERO));
    app.touch(2, Touch::Start, origin);
    app.touch(2, Touch::Move, Point::new(12., 10.));
    app.touch(2, Touch::End, Point::new(12., 10.));
    assert_eq!(app.scroll_offset(list).unwrap().y, 40.);
    app.touch(3, Touch::Start, origin);
    app.touch(3, Touch::Move, Point::new(30., 50.));
    app.event(Event::WindowFocus(false));
    assert_eq!(log.borrow().last().unwrap().0, Touch::Cancel);
    assert!(!app.touch(3, Touch::End, origin));
}

#[test]
fn interrupting_a_swipe_with_a_pinch_ends_each_stream_once() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut app = App::new(|ui| {
        let events = trace.clone();
        ui.column(|_| {}).size(240., 240.).on_event(move |_, ev| {
            let item = match *ev {
                Event::Touch { phase, .. } => ("raw", phase),
                Event::Pan { phase, .. } => ("pan", phase),
                Event::Pinch { phase, .. } => ("pinch", phase),
                _ => return false,
            };
            events.borrow_mut().push(item);
            item.0 != "raw"
        });
    });
    let at = |x| Point::new(x, 20.);
    app.touch(1, Touch::Start, at(20.));
    app.touch(1, Touch::Move, at(40.));
    app.touch(2, Touch::Start, at(100.));
    app.touch(2, Touch::Move, at(120.));
    app.event(Event::PointerCancel);
    app.touch(2, Touch::End, at(120.));
    app.touch(1, Touch::End, at(40.));
    assert_eq!(
        *trace.borrow(),
        [
            ("raw", Touch::Start),
            ("raw", Touch::Move),
            ("pan", Touch::Start),
            ("raw", Touch::Cancel),
            ("pan", Touch::Cancel),
            ("pinch", Touch::Start),
            ("pinch", Touch::Move),
            ("pinch", Touch::Cancel),
        ]
    );
}

#[test]
fn an_outside_press_consumes_the_whole_contact() {
    let mut states = None;
    let mut app = App::new(|ui| {
        let open = ui.state(true);
        let holds = ui.state(0);
        states = Some((open, holds));
        ui.text("underneath")
            .size(100., 80.)
            .on_activate(|_| panic!("a dismissal became a tap"))
            .on_event(move |cx, e| {
                if matches!(e, Event::LongPress { .. }) {
                    holds.update(cx, |count| *count += 1);
                    return true;
                }
                false
            });
        ui.show(open, move |ui| {
            ui.text("another control")
                .on_pointer_down_outside(move |cx, _, _| {
                    open.set(cx, false);
                    true
                });
        });
    });
    let (open, holds) = states.unwrap();
    let p = Point::new(5., 5.);
    for id in 1..=2 {
        app.touch(id, Touch::Start, p);
        app.advance(Duration::from_secs(1));
        app.touch(id, Touch::End, p);
        assert!(!app.peek(|rx| open.get(rx)));
        assert_eq!(app.peek(|rx| holds.get(rx)), id - 1);
    }
}

#[test]
fn a_layout_that_only_hits_children_leaves_the_contact_with_the_pressed_child() {
    struct Stack;
    impl Element for Stack {}
    let moves = Rc::new(RefCell::new(Vec::new()));
    let mut app = App::new(|ui| {
        let record = moves.clone();
        ui.element_with_children(Stack, |ui| {
            ui.row(|_| {}).size(80., 24.).on_event(move |_, event| {
                if let Event::PointerMove(point) = event {
                    record.borrow_mut().push(*point);
                }
                false
            });
        })
        .pointer_events(PointerEvents::Children);
    });
    app.event(Event::PointerDown {
        position: Point::new(5., 10.),
        button: Button::Primary,
        modifiers: Modifiers::default(),
    });
    let outside = Point::new(90., 10.);
    app.event(Event::PointerMove(outside));
    assert_eq!(*moves.borrow(), [outside]);
}

#[test]
fn tracking_a_passive_ancestor_does_not_take_the_drag_from_selectable_text() {
    let mut seen = None;
    let mut app = App::new(|ui| {
        let events = ui.state(Vec::<Point>::new());
        seen = Some(events);
        let mut panel = ui
            .column(|ui| {
                ui.text("selectable")
                    .size(110., 26.)
                    .on_event(move |cx, e| {
                        if let Event::PointerMove(p) | Event::PointerUp { position: p, .. } = *e {
                            events.update(cx, |v| v.push(p));
                        }
                        true
                    });
            })
            .pointer_events(PointerEvents::Children);
        let _ = panel.interaction();
    });
    let button = Button::Primary;
    let modifiers = Modifiers::default();
    app.event(Event::PointerDown {
        position: Point::new(8., 12.),
        button,
        modifiers,
    });
    let end = Point::new(172., 14.);
    app.event(Event::PointerMove(end));
    app.event(Event::PointerUp {
        position: end,
        button,
        modifiers,
    });
    assert_eq!(app.peek(|rx| seen.unwrap().cloned(rx)), [end, end]);
}

#[test]
fn a_toolbar_press_can_activate_without_moving_the_caret() {
    let clicks = Rc::new(std::cell::Cell::new(0));
    let record = clicks.clone();
    let mut app = App::new(|ui| {
        ui.text("draft").test_id("draft").focusable().size(90., 24.);
        ui.text("action")
            .test_id("action")
            .focusable()
            .size(90., 24.)
            .focus_on_press(false)
            .on_activate(move |_| record.set(record.get() + 1));
        ui.text("other").test_id("other").focusable().size(90., 24.);
    });
    app.flush();
    let draft = app.find("draft").unwrap();
    app.focus(Some(draft));
    let position = app.bounds(app.find("action").unwrap()).unwrap().center();
    let modifiers = Modifiers::default();
    let button = Button::Primary;
    app.event(Event::PointerDown {
        position,
        modifiers,
        button,
    });
    assert_eq!(app.focused(), Some(draft));
    app.event(Event::PointerUp {
        position,
        modifiers,
        button,
    });
    assert_eq!(clicks.get(), 1);
    app.touch(1, Touch::Start, position);
    app.touch(1, Touch::End, position);
    assert_eq!(clicks.get(), 2);
    assert_eq!(app.focused(), Some(draft));
    let other = app.find("other").unwrap();
    let position = app.bounds(other).unwrap().center();
    app.event(Event::PointerDown {
        position,
        modifiers,
        button,
    });
    assert_eq!(app.focused(), Some(other));
}
