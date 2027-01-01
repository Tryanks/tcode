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
    assert!(app.wheel(p, delta, m, false, Some(Touch::Start)));
    assert_eq!(app.scroll_offset(inner).unwrap().y, 110.);
    app.wheel(Point::new(8., 123.), delta, m, false, Some(Touch::End));
    assert_eq!(app.scroll_offset(outer).unwrap().y, 0.);
    assert!(app.wheel(p, delta, Modifiers { ctrl: true, ..m }, true, None));
    assert_eq!(app.scroll_offset(outer).unwrap().y, 0.);
    app.wheel(p, Point::new(0., 15.), m, true, None);
    assert_eq!(app.scroll_offset(outer).unwrap().y, 15.);
    app.scroll_to(inner, Point::ZERO);
    app.flush();
    assert_eq!(
        *log.borrow(),
        [ScrollSource::Trackpad, ScrollSource::Program]
    );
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
        let origin = ui.middle_scroll();
        ui.scroll(|ui| {
            ui.column(|_| {}).height(1000.).on_event(
                |_, event| matches!(event,Event::PointerDown{position,..} if position.x<10.),
            );
        })
        .size(120., 100.)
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
