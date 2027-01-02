use fuju::*;
use std::{cell::Cell, rc::Rc, time::Duration};
fn key(name: &str) -> Event {
    Event::Key {
        key: name.into(),
        modifiers: Modifiers::default(),
        down: true,
        repeat: false,
    }
}
fn click(app: &mut App, position: Point) {
    let modifiers = Modifiers::default();
    let button = Button::Primary;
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
}

#[test]
fn nested_targets_capture_then_activate_and_retire_the_focused_branch() {
    let mut app = App::new(|ui| {
        let open = ui.state(true);
        let count = ui.state(0);
        ui.column(|ui| {
            ui.show(open, move |ui| {
                ui.row(|ui| {
                    ui.text("close");
                })
                .on_activate(move |cx| {
                    assert_eq!(count.get(cx), 1);
                    open.set(cx, false);
                })
                .padding(5.25)
                .test_id("close");
            });
            ui.text(count.select(|n| n.to_string()));
        })
        .on_capture(move |cx, event| {
            if matches!(event, Event::Activate) {
                count.update(cx, |n| *n += 1);
            }
            false
        });
    });
    app.flush();
    let close = app.find("close").unwrap();
    click(&mut app, Point::new(10., 9.));
    assert_eq!(app.focused(), None);
    assert!(app.bounds(close).is_none());
    assert!(!app.activate(close));
    assert!(app.semantics().iter().any(|n| n.name == "1"));
}

#[test]
fn composition_is_local_until_commit_and_backspace_deletes_a_grapheme() {
    let mut model = None;
    let mut app = App::new(|ui| {
        let v = ui.state(String::new());
        model = Some(v);
        ui.text_field(v).width(70.).test_id("field").padding(3.25);
        ui.text("disabled").focusable().enabled(false);
        ui.text("next").focusable().test_id("next");
    });
    let v = model.unwrap();
    app.event(key("Tab"));
    let id = app.find("field").unwrap();
    assert_eq!(app.focused(), Some(id));
    let before = app.caret().unwrap();
    app.event(Event::Preedit {
        text: "pin".into(),
        selection: Some(3..3),
    });
    assert!(app.caret().unwrap().x > before.x);
    assert!(app.peek(|rx| v.cloned(rx)).is_empty());
    app.event(Event::Text("拼👩‍💻".into()));
    app.event(key("Backspace"));
    assert_eq!(app.peek(|rx| v.cloned(rx)), "拼");
    app.event(Event::Key {
        key: "a".into(),
        down: true,
        repeat: false,
        modifiers: Modifiers {
            ctrl: true,
            ..Default::default()
        },
    });
    app.event(Event::Cut);
    assert_eq!(app.take_clipboard().as_deref(), Some("拼"));
    let undo = |ctrl, meta, shift| Event::Key {
        key: "z".into(),
        down: true,
        repeat: false,
        modifiers: Modifiers {
            ctrl,
            meta,
            shift,
            ..Default::default()
        },
    };
    assert!(!app.event(undo(false, true, false)));
    assert!(app.event(undo(true, false, false)));
    assert_eq!(app.field(id).unwrap().text, "拼");
    app.set_editing_convention(EditingConvention::Apple);
    assert!(app.event(undo(false, true, true)));
    assert_eq!(app.field(id).unwrap().text, "");
    assert!(app.event(undo(false, true, false)));
    assert_eq!(app.field(id).unwrap().text, "拼");
    assert!(!app.edit(id, "拼".into(), 1..2));
    app.event(key("Tab"));
    assert_eq!(app.focused(), app.find("next"));
}
#[test]
fn subpixel_scrolling_repositions_cached_draws_without_repainting() {
    let draws = Rc::new(Cell::new(0));
    let mut app = App::new(|ui| {
        ui.scroll(|ui| {
            let draws = draws.clone();
            ui.canvas(move |c| {
                draws.set(draws.get() + 1);
                c.fill(c.size.into(), Color::BLACK, 0.);
            })
            .height(90.5)
            .test_id("target");
        })
        .size(80.5, 35.125)
        .transform(Affine::translate(0.125, 0.375))
        .test_id("scroll");
    });
    let a = app.scene();
    assert_eq!(a.items[0].origin, Point::new(0.125, 0.375));
    app.event(Event::Scroll {
        position: Point::new(8., 5.),
        delta: Point::new(0., 2.75),
    });
    app.resize(app.size(), 1.25);
    let b = app.scene();
    assert_eq!(b.items[0].origin.y, -2.375);
    assert_eq!(b.items[0].clip.height, 35.125);
    assert_eq!(draws.get(), 1);
    assert_eq!(app.hit_test(Point::new(3., 10.)), app.find("target"));
    assert_ne!(app.hit_test(Point::new(3., 50.)), app.find("target"));
    assert!(!app.needs_frame());
}
#[test]
fn retarget_animation_uses_previous_interpolated_value_and_goes_idle() {
    let mut target = None;
    let mut app = App::new(|ui| {
        let width = ui.state(10.);
        target = Some(width);
        let animated = ui.animate(width.read(), Duration::from_secs(1), Easing::Linear);
        ui.spacer().width(animated).test_id("animated");
    });
    let id = app.find("animated").unwrap();
    let target = target.unwrap();
    app.update(|cx| target.set(cx, 110.));
    app.advance(Duration::from_millis(500));
    assert_eq!(app.bounds(id).unwrap().width, 60.);
    app.update(|cx| target.set(cx, 20.));
    app.advance(Duration::from_millis(250));
    assert_eq!(app.bounds(id).unwrap().width, 50.);
    app.advance(Duration::from_millis(750));
    app.scene();
    assert_eq!(app.bounds(id).unwrap().width, 20.);
    assert!(!app.needs_frame());
}

#[test]
fn a_popup_flips_above_the_anchor_and_scopes_actions_and_tab() {
    struct Save;
    let mut app = App::new(|ui| {
        let open = ui.state(false);
        ui.spacer();
        let button = ui
            .text("Open")
            .on_activate(move |cx| {
                open.set(cx, true);
            })
            .test_id("anchor")
            .id();
        ui.popup(open, Some(button), |ui| {
            ui.text("Save")
                .on_action::<Save>(|_, _| true)
                .focusable()
                .test_id("save");
        });
    });
    app.resize(Size::new(240., 100.), 1.);
    app.event(key("Tab"));
    let button = app.find("anchor").unwrap();
    app.event(key("Enter"));
    let save = app.find("save").unwrap();
    assert!(app.bounds(save).unwrap().bottom() <= app.bounds(button).unwrap().y + 0.001);
    app.event(key("Tab"));
    assert_eq!(app.focused(), Some(save));
    assert!(app.action(Save));
    app.event(key("Escape"));
    assert_eq!(app.focused(), Some(button));
    assert!(!app.action(Save));
}

#[test]
fn a_pan_cancels_activation_even_when_release_is_inside_the_same_row() {
    let taps = Rc::new(Cell::new(0));
    let mut app = App::new(|ui| {
        ui.scroll(|ui| {
            let taps = taps.clone();
            ui.row(|_| {})
                .height(400.)
                .on_activate(move |_| taps.set(taps.get() + 1));
        })
        .height(100.)
        .test_id("list");
    });
    for (i, y) in [48., 27.5].into_iter().enumerate() {
        let id = i as u64;
        app.touch(id, Touch::Start, Point::new(8., 50.));
        app.touch(id, Touch::Move, Point::new(8., y));
        app.touch(id, Touch::End, Point::new(8., y));
        assert_eq!(taps.get(), 1);
    }
    assert_eq!(
        app.scroll_offset(app.find("list").unwrap()).unwrap().y,
        22.5
    );
}

#[test]
fn disabled_content_is_still_inside_an_open_popup() {
    let mut app = App::new(|ui| {
        let open = ui.state(true);
        ui.popup(open, None, |ui| {
            ui.text("Save")
                .enabled(false)
                .test_id("disabled")
                .size(80., 36.);
        });
    });
    app.flush();
    let id = app.find("disabled").unwrap();
    let p = app.bounds(id).unwrap().origin() + Point::new(2., 2.);
    click(&mut app, p);
    assert!(app.bounds(id).is_some());
    click(&mut app, Point::new(0., 0.));
    assert!(app.bounds(id).is_none());
}

#[test]
fn a_handler_can_focus_and_reveal_a_field_without_borrowing_the_layout() {
    let mut app = App::new(|ui| {
        let mut field = None;
        let mut scroller = ui
            .scroll(|ui| {
                ui.text("heading").height(180.);
                let draft = ui.state(String::new());
                field = Some(ui.text_field(draft).height(30.).test_id("input").target());
            })
            .height(90.);
        let offset = scroller.geometry();
        ui.text(offset.select(|g| format!("Offset {:.0}", g.scroll.y)));
        ui.text("Edit")
            .on_activate(move |cx| field.unwrap().focus(cx))
            .test_id("edit");
    });
    app.scene();
    app.activate(app.find("edit").unwrap());
    assert_eq!(app.focused(), app.find("input"));
    assert!(app.semantics().iter().any(|s| s.name == "Offset 120"));
}

#[test]
fn stack_aligns_the_new_branch_when_a_switch_changes() {
    let mut index = None;
    let mut app = App::new(|ui| {
        let active = ui.state(0);
        index = Some(active);
        ui.stack(|ui| {
            ui.text("under").test_id("base");
            ui.switch(active, |ui, key| {
                ui.text(format!("page {key}")).test_id("page");
            });
        });
    });
    app.flush();
    let old = app.find("page").unwrap();
    app.update(|cx| index.unwrap().set(cx, 1));
    let page = app.find("page").unwrap();
    assert_ne!(old, page);
    assert_eq!(
        app.bounds(page).unwrap().origin(),
        app.bounds(app.find("base").unwrap()).unwrap().origin()
    );
}

#[test]
fn inline_children_share_layout_hit_testing_clipping_and_foreground_order() {
    struct Flow;
    impl Element for Flow {
        fn layout(&mut self, limits: Limits, children: &mut LayoutChildren) -> Size {
            let mut size = Size::default();
            for index in 0..children.len() {
                let (s, baseline) = children.measure_with_baseline(index, Limits::UNBOUNDED);
                if index == 0 {
                    children.set_baseline(baseline.unwrap());
                }
                if size.width + s.width <= limits.max.width {
                    children.place_clipped(
                        index,
                        Rect::from(s).offset(Point::new(size.width, 0.)),
                        Rect::new(size.width, 0., s.width - 1., s.height),
                    );
                }
                size.width += s.width;
                size.height = size.height.max(s.height);
            }
            limits.constrain(size)
        }
        fn paint_after(&self, canvas: &mut Canvas) {
            canvas.fill(Rect::new(0., 0., canvas.size.width, 1.), Color::BLACK, 0.);
        }
    }
    let mut signals = None;
    let mut app = App::new(|ui| {
        let value = ui.state("A".to_owned());
        let extra = ui.state(false);
        let width = ui.state(130.);
        let mut geometry = None;
        ui.element_with_children(Flow, |ui| {
            ui.text(value).font_size(10.).test_id("start");
            ui.show(extra, |ui| {
                ui.text("B").font_size(10.);
            });
            let mut link = ui
                .row(|ui| {
                    ui.text("link");
                })
                .size(42.75, 25.)
                .test_id("link")
                .on_activate(move |cx| {
                    extra.set(cx, true);
                });
            geometry = Some(link.geometry());
        })
        .width(width)
        .padding(2.25)
        .test_id("flow")
        .background(Color::WHITE);
        signals = Some((value, width, geometry.unwrap()));
    });
    let scene = app.scene();
    let (value, width, geometry) = signals.unwrap();
    let link = app.find("link").unwrap();
    let flow = app.find("flow").unwrap();
    let rect = app.bounds(link).unwrap();
    assert_eq!(rect, Rect::new(8.25, 2.25, 42.75, 25.));
    assert_eq!(scene.items.first().unwrap().node, flow);
    assert_eq!(scene.items.last().unwrap().node, flow);
    assert_eq!(app.hit_test(Point::new(rect.right() - 0.5, 8.)), Some(flow));
    click(&mut app, rect.origin() + Point::new(1., 1.));
    assert_eq!(app.focused(), Some(link));
    assert_eq!(app.bounds(link).unwrap().x, 14.25);
    app.update(|cx| value.set(cx, "AAAA".into()));
    assert_eq!(app.bounds(link).unwrap().x, 32.25);
    app.update(|cx| width.set(cx, 50.));
    assert_eq!(app.bounds(link), None);
    assert!(app.semantics().iter().all(|n| n.id != link));
    assert_eq!(app.peek(|rx| geometry.get(rx)), Geometry::default());
    assert_eq!(app.focused(), None);
    app.update(|cx| width.set(cx, 150.));
    assert_eq!(app.find("link"), Some(link));
    assert_eq!(app.peek(|rx| geometry.get(rx)).visible.width, 41.75);
}

#[test]
fn delayed_work_wakes_once_and_cannot_outlive_its_branch() {
    let mut app = App::new(|ui| {
        let value = ui.state(0);
        let open = ui.state(true);
        ui.show(open, move |ui| {
            ui.after(Duration::from_secs(12), move |cx| {
                value.set(cx, 1);
                cx.next_frame(move |cx| {
                    open.set(cx, false);
                    cx.next_frame(|_| panic!("ran after disposal"));
                });
            });
            ui.after(Duration::from_secs(20), |_| panic!("expired timer ran"));
        });
        ui.text(value.select(|i| i.to_string()));
    });
    app.scene();
    assert!(!app.needs_frame() && app.next_wake().is_some());
    app.advance(Duration::from_secs(11));
    assert!(app.semantics().iter().any(|n| n.name == "0"));
    app.advance(Duration::from_secs(1));
    app.scene();
    assert!(app.semantics().iter().any(|n| n.name == "1"));
    assert!(app.needs_frame());
    app.advance(Duration::ZERO);
    app.scene();
    assert!(app.next_wake().is_none());
    app.advance(Duration::from_secs(80));
}

#[test]
fn an_auxiliary_panel_and_a_passive_hint_share_a_locked_dialog() {
    let mut states = None;
    let mut app = App::new(|ui| {
        let dialog = ui.state(true);
        let panel = ui.state(true);
        let hint = ui.state(true);
        let pos = ui.state(Point::new(0., 0.));
        let presses = ui.state(0);
        let outside = ui.state(0);
        states = Some((dialog, panel, pos, presses, outside));
        ui.popup_with(
            dialog,
            PopupOptions {
                dismiss_on_escape: false,
                dismiss_on_outside: false,
                ..Default::default()
            },
            move |ui| {
                ui.text("Apply")
                    .size(80., 40.)
                    .test_id("apply")
                    .on_activate(move |cx| {
                        presses.update(cx, |n| *n += 1);
                    });
                ui.popup_with(
                    panel,
                    PopupOptions {
                        mode: PopupMode::NonModal,
                        placement: Placement::At(Point::new(0., 0.)),
                        ..Default::default()
                    },
                    move |ui| {
                        ui.text("Panel")
                            .size(60., 25.)
                            .on_pointer_down_outside(move |cx, _, _| {
                                outside.update(cx, |n| *n += 1);
                                false
                            });
                    },
                );
                ui.popup_with(
                    hint,
                    bind(move |rx| PopupOptions {
                        mode: PopupMode::Passive,
                        placement: Placement::At(pos.get(rx)),
                        margin: 2.25,
                        ..Default::default()
                    }),
                    |ui| {
                        ui.text("Hint").size(60., 25.).focusable().test_id("hint");
                    },
                );
            },
        );
    });
    let (dialog, panel, pos, presses, outside) = states.unwrap();
    app.resize(Size::new(260., 160.), 1.25);
    app.flush();
    let apply = app.find("apply").unwrap();
    let tip = app.find("hint").unwrap();
    assert_eq!(app.focused(), Some(apply));
    assert_eq!(app.bounds(tip).unwrap().x, 2.25);
    let p = app.bounds(apply).unwrap().origin() + Point::new(10., 10.);
    app.update(|cx| pos.set(cx, p));
    assert_eq!(app.bounds(tip).unwrap().origin(), p);
    assert_eq!(app.hit_test(p), Some(apply));
    click(&mut app, p);
    assert_eq!(
        app.peek(|rx| (panel.get(rx), presses.get(rx), outside.get(rx))),
        (false, 1, 1)
    );
    click(&mut app, Point::ZERO);
    app.event(key("Escape"));
    app.event(key("Tab"));
    assert!(app.peek(|rx| dialog.get(rx)));
    assert_eq!(app.focused(), Some(apply));
}

#[test]
fn an_animation_started_by_a_click_does_not_include_the_previous_idle_period() {
    let started = Rc::new(Cell::new(Duration::ZERO));
    let press = started.clone();
    let mut source = None;
    let mut app = App::new(|ui| {
        source = Some(ui.clock());
        ui.text("Preview")
            .size(120., 48.)
            .test_id("open")
            .on_activate(move |cx| {
                press.set(cx.clock().elapsed().unwrap());
            });
    });
    app.tick();
    let clock = source.unwrap();
    let frame = clock.elapsed().unwrap();
    let idle = std::time::Instant::now();
    app.scene();
    let button = app.find("open").unwrap();
    let position = app.bounds(button).unwrap().center();
    let earliest = frame + idle.elapsed();
    click(&mut app, position);
    assert!(
        started.get() >= earliest,
        "frame {frame:?}, click {:?}, earliest {earliest:?}",
        started.get()
    );
    app.advance(Duration::from_millis(16));
    let simulated = clock.elapsed().unwrap();
    click(&mut app, position);
    assert_eq!(started.get(), simulated);
}

#[test]
fn a_secondary_paint_does_not_complete_geometry_waiters() {
    let step = Rc::new(Cell::new(0));
    let trace = step.clone();
    let mut app = App::new(|ui| {
        let mut view = ui.column(|_| {}).size(128., 40.);
        let bounds = view.geometry();
        let clock = ui.clock();
        let cb = trace.clone();
        ui.after_frame(move |cx| {
            assert_eq!(bounds.get(cx).bounds.size(), Size::new(128., 40.));
            cb.set(cb.get() + 1);
        });
        ui.task(async move {
            let t = clock.after_frame().await.unwrap();
            assert_eq!(t, Duration::from_millis(17));
            trace.set(trace.get() + 2);
            let next = clock.next_frame().await.unwrap();
            assert_eq!(next - t, Duration::from_millis(9));
            trace.set(trace.get() + 4);
        })
    });
    app.advance(Duration::from_millis(17));
    let _ = app.snapshot();
    app.flush();
    assert_eq!(step.get(), 0);
    let _ = app.scene();
    assert_eq!(step.get(), 0);
    app.flush();
    assert_eq!(step.get(), 3);
    assert!(app.needs_frame());
    app.advance(Duration::from_millis(9));
    let _ = app.scene();
    assert_eq!(step.get(), 7);
    assert!(app.next_wake().is_none());
}

#[test]
fn custom_layout_inherits_clips_and_input_through_conditional_children() {
    struct Overlay;
    impl Element for Overlay {}
    let mut mode = None;
    let mut app = App::new(|ui| {
        let policy = ui.state(PointerEvents::Auto);
        mode = Some(policy);
        ui.element_with_children(Overlay, |ui| {
            ui.show(true, |ui| {
                ui.column(|_| {})
                    .size(40., 40.)
                    .background(Color::BLACK)
                    .test_id("child");
            });
        })
        .size(40., 40.)
        .radius(15.)
        .clip()
        .pointer_events(policy);
    });
    let scene = app.scene();
    let child = app.find("child").unwrap();
    let center = Point::new(20., 20.);
    assert_eq!(app.hit_test(center), Some(child));
    assert_ne!(app.hit_test(Point::new(1., 1.)), Some(child));
    assert_eq!(
        scene
            .items
            .iter()
            .find(|i| i.node == child)
            .unwrap()
            .clips
            .len(),
        1
    );
    app.update(|cx| mode.unwrap().set(cx, PointerEvents::None));
    assert_ne!(app.hit_test(center), Some(child));
}

#[test]
fn adjusted_children_publish_unscrolled_boxes_and_final_hit_positions() {
    let paints = Rc::new(Cell::new(0));
    let mut controls = None;
    let mut app = App::new(|ui| {
        let extra = ui.state(false);
        let left = ui.state(8.25);
        let mut port = ui
            .scroll(|ui| {
                ui.show(extra, |ui| {
                    ui.text("prefix").height(8.);
                });
                let paints = paints.clone();
                ui.canvas(move |c| {
                    paints.set(paints.get() + 1);
                    c.fill(c.size.into(), Color::WHITE, 0.);
                })
                .test_id("note")
                .size(40., 90.)
                .place_with(left, |a, dx: &f32| {
                    a.translate(Point::new(*dx, 0.));
                    a.clip = a.clip.intersection(Rect::new(*dx, 0., 32., 104.));
                })
                .place(|a| a.translate(Point::new(4., 0.)));
            })
            .size(80., 60.)
            .transform(Affine::scale(1.5, 1.5));
        controls = Some((port.id(), port.child_geometry(), left, extra));
    });
    let (port, children, left, extra) = controls.unwrap();
    app.scene();
    let id = app.find("note").unwrap();
    let first = app.peek(|rx| children.cloned(rx));
    assert_eq!(first[0].id, id);
    assert_eq!(first[0].geometry.bounds, Rect::new(12.25, 0., 60., 135.));
    assert_eq!(first[0].geometry.visible, Rect::new(12.25, 0., 28., 90.));
    app.scroll_to(port, Point::new(0., 10.5));
    app.update(|cx| left.set(cx, 16.75));
    let scene = app.scene();
    let next = app.peek(|rx| children.cloned(rx));
    assert_eq!(first[0].layout, next[0].layout);
    assert_eq!(next[0].geometry.bounds, Rect::new(20.75, -15.75, 60., 135.));
    assert_eq!(next[0].geometry, app.geometry(id).unwrap());
    let p = Point::new(26.75, 5.25);
    assert_eq!(app.hit_test(p), Some(id));
    let local = next[0].geometry.local(p).unwrap();
    assert!((local.x - 4.).abs() < 1e-5 && (local.y - 14.).abs() < 1e-5);
    assert_ne!(app.hit_test(Point::new(49., 1.)), Some(id));
    assert_eq!(scene.items[0].transform, next[0].geometry.transform);
    assert_eq!(paints.get(), 1);
    app.update(|cx| extra.set(cx, true));
    let mut last = app.child_geometry(port).unwrap();
    assert_eq!(last.len(), 2);
    assert_eq!(last.pop().unwrap().layout.y, 8.);
    app.update(|cx| extra.set(cx, false));
    assert_eq!(app.peek(|rx| children.cloned(rx)), next);
}

#[test]
fn measuring_for_input_and_taking_a_snapshot_do_not_repeat_settled_placement() {
    let placements = Rc::new(Cell::new(0));
    let mut app = App::new(|ui| {
        let count = placements.clone();
        let mut v = ui
            .column(|_| {})
            .size(83., 41.)
            .place(move |_| count.set(count.get() + 1));
        v.geometry();
    });
    app.flush();
    assert!(app.needs_frame());
    app.flush();
    app.snapshot();
    assert!(app.needs_frame());
    app.scene();
    assert!(!app.needs_frame());
    assert_eq!(placements.get(), 1);
}

#[test]
fn refreshing_the_same_destination_does_not_extend_an_animation() {
    let mut handles = None;
    let mut app = App::new(|ui| {
        let width = ui.state(0.);
        let shown = ui.animate(width.read(), Duration::from_secs(1), Easing::Linear);
        handles = Some((width, shown));
    });
    let (width, shown) = handles.unwrap();
    app.update(|cx| width.set(cx, 80.));
    app.advance(Duration::from_millis(250));
    app.update(|cx| width.update(cx, |w| *w = 80.));
    app.advance(Duration::from_millis(750));
    assert_eq!(app.peek(|rx| shown.get(rx)), 80.);
    app.scene();
    assert_eq!(app.next_wake(), None);
}

#[test]
fn a_selection_popup_flips_with_the_keyboard_without_losing_its_contents() {
    let mut saved = None;
    let caret = Rect::new(10., 100.25, 1., 20.);
    let mut app = App::new(|ui| {
        let bounds = ui.state(Some(caret));
        saved = Some(bounds);
        let open = ui.state(true);
        let window = ui.window().info();
        ui.popup_with(
            open,
            bind(move |rx| PopupOptions {
                placement: Placement::Relative {
                    bounds: bounds.get(rx),
                    side: Side::Bottom,
                },
                align: PopupAlign::Center,
                gap: 2.5,
                margin: 3.,
                work_area: Some(window.get(rx).visual_viewport()),
                ..Default::default()
            }),
            |ui| {
                ui.text("Actions")
                    .size(80., 30.)
                    .focusable()
                    .test_id("actions");
            },
        );
    });
    app.update_window(|w| {
        w.size = Size::new(240., 260.);
        w.safe_area = Edges::new(6.25, 14., 0., 5.);
    });
    app.flush();
    let menu = app.find("actions").unwrap();
    assert_eq!(app.bounds(menu).unwrap().origin(), Point::new(9.25, 122.75));
    app.update_window(|w| w.keyboard.bottom = 123.);
    app.flush();
    assert_eq!(app.bounds(menu).unwrap().origin(), Point::new(9.25, 67.75));
    assert_eq!(app.focused(), Some(menu));
    let anchor = saved.unwrap();
    app.update(|cx| anchor.set(cx, None));
    assert!(app.bounds(menu).is_none());
    assert_ne!(app.focused(), Some(menu));
    app.update(|cx| anchor.set(cx, Some(caret)));
    assert_eq!(app.focused(), Some(menu));
}

#[test]
fn the_keyboard_keeps_a_visible_caret_in_view_until_the_user_scrolls_away() {
    let mut app = App::new(|ui| {
        let info = ui.window().info();
        ui.column(|ui| {
            ui.scroll(|ui| {
                ui.text("heading").height(220.);
                let draft = ui.state("First line\n".to_owned());
                ui.text_field(draft)
                    .multiline()
                    .height(120.)
                    .test_id("input");
            })
            .grow()
            .test_id("port");
        })
        .fill()
        .padding_edges(info.select(|w| w.keyboard));
    });
    app.resize(Size::new(312., 365.), 1.5);
    app.flush();
    let input = app.find("input").unwrap();
    let port = app.find("port").unwrap();
    app.focus(Some(input));
    app.event(Event::Preedit {
        text: "pin".into(),
        selection: None,
    });
    let before = app.caret().unwrap();
    assert!(before.y >= 220. && before.bottom() <= 365.);
    app.update_window(|w| w.keyboard.bottom = 200.);
    app.flush();
    assert!(app.caret().unwrap().bottom() <= 165.01);
    app.resize(Size::new(312., 285.), 2.);
    app.flush();
    let caret = app.caret().unwrap();
    assert!(caret.y >= 0. && caret.bottom() <= 85.01);
    assert!(app.text_input(input).unwrap().marked.is_some());

    app.scroll_to(port, Point::ZERO);
    app.flush();
    app.update_window(|w| w.keyboard.bottom = 210.);
    app.flush();
    assert_eq!(app.geometry(port).unwrap().scroll, Point::ZERO);
    app.event(Event::Text("拼".into()));
    assert!(app.caret().unwrap().bottom() <= 75.01);
}

#[test]
fn observing_geometry_does_not_drain_the_next_batch_while_placing_a_frame() {
    let mut start = None;
    let mut app = App::new(|ui| {
        let height = ui.state(10.);
        let mut view = ui.column(|_| {}).height(height);
        let geometry = view.geometry();
        ui.text(geometry.select(|g| g.size.height.to_string()));
        let next = ui.inbox(move |cx, ()| {
            height.set(cx, 30.);
        });
        start = Some(ui.inbox(move |cx, ()| {
            height.set(cx, 20.);
            next.send(()).unwrap();
        }));
    });
    app.scene();
    start.unwrap().send(()).unwrap();
    app.flush();
    assert!(app.semantics().iter().any(|entry| entry.name == "20"));
    app.flush();
    assert!(app.semantics().iter().any(|entry| entry.name == "30"));
}

#[test]
fn a_parent_anchored_popup_tracks_the_enclosing_box_across_a_fragment() {
    let mut app = App::new(|ui| {
        ui.scroll(|ui| {
            ui.column(|ui| {
                ui.show(true, |ui| {
                    let open = ui.state(true);
                    ui.popup_with(
                        open,
                        PopupOptions {
                            mode: PopupMode::NonModal,
                            placement: Placement::Parent(Side::Bottom),
                            align: PopupAlign::End,
                            gap: 2.5,
                            ..Default::default()
                        },
                        |ui| {
                            ui.column(|_| {}).size(40., 20.).test_id("popup");
                        },
                    );
                });
            })
            .size(100., 37.)
            .transform(Affine::translate(7.25, 3.75))
            .test_id("parent");
            ui.column(|_| {}).height(400.);
        })
        .height(100.)
        .test_id("scroller");
    });
    app.resize(Size::new(280., 200.), 1.5);
    app.flush();
    let parent = app.find("parent").unwrap();
    let scroller = app.find("scroller").unwrap();
    let popup = app.find("popup").unwrap();
    for dy in [0., 7.75, 80., 2.] {
        app.scroll_to(scroller, Point::new(0., dy));
        app.flush();
        let rect = app.bounds(parent).unwrap();
        if rect.bottom() <= 0. {
            assert!(app.bounds(popup).is_none());
        } else {
            let placed = app.bounds(popup).unwrap();
            assert_eq!(placed.right(), rect.right());
            assert_eq!(placed.y, rect.bottom() + 2.5);
        }
    }
}

#[test]
fn menu_cleanup_sees_focus_and_layout_from_the_command_it_dispatched() {
    struct Edit;
    let mut result = None;
    let mut app = App::new(|ui| {
        let window = ui.window();
        let open = ui.state(true);
        let done = ui.state(false);
        result = Some(done);
        let value = ui.state(String::new());
        let mut field = ui.text_field(value).height(24.);
        let target = field.target();
        let geometry = field.geometry();
        ui.show(open, move |ui| {
            let item = ui.state(());
            ui.text("Edit").test_id("edit").on_activate(move |cx| {
                window.after_requests(cx, move |cx| {
                    assert!(item.try_with(cx, |_| ()).is_err());
                    done.set(cx, true);
                });
                open.set(cx, false);
            });
        });
        ui.root().on_action(move |cx, _: &Edit| {
            target.focus(cx);
            true
        });
        ui.text("Go").test_id("go").on_activate(move |cx| {
            assert!(done.get(cx));
            done.set(cx, false);
            window.action(cx, Edit);
            window.after_requests(cx, move |cx| {
                assert_eq!(window.input().get(cx).focused, Some(target.id()));
                assert!(geometry.get(cx).arranged);
                target.blur(cx);
                window.after_requests(cx, move |cx| {
                    assert_eq!(window.input().get(cx).focused, None);
                    done.set(cx, true);
                });
            });
        });
    });
    app.flush();
    app.activate(app.find("edit").unwrap());
    app.activate(app.find("go").unwrap());
    assert!(app.peek(|rx| result.unwrap().get(rx)));
    assert!(app.focused().is_none());
}

#[test]
fn a_landing_slot_can_discount_ancestor_adjustments_without_losing_scroll_or_padding() {
    let seen = Rc::new(Cell::new((Point::ZERO, Point::ZERO)));
    let mut app = App::new(|ui| {
        let seen = seen.clone();
        ui.scroll(|ui| {
            ui.column(|ui| {
                ui.text("first").height(45.);
                ui.text("slot").test_id("slot").height(25.).place(move |p| {
                    seen.set((p.placement_offset, p.bounds().origin() - p.placement_offset));
                });
                ui.text("last").height(120.);
            })
            .padding(5.)
            .place(|p| p.translate(Point::new(-2.5, 3.5)));
        })
        .height(100.)
        .test_id("list")
        .transform(Affine::translate(4., 7.))
        .place(|p| p.translate(Point::new(8., -6.)));
    });
    app.flush();
    app.scroll_to(app.find("list").unwrap(), Point::new(0., 20.5));
    app.flush();
    let (adjustment, slot) = seen.get();
    assert_eq!(adjustment, Point::new(5.5, -2.5));
    assert_eq!(slot, Point::new(9., 36.5));
    assert_eq!(
        app.bounds(app.find("slot").unwrap()).unwrap().origin(),
        slot + adjustment
    );
}

#[test]
fn consuming_an_outside_press_also_consumes_its_release_and_long_press() {
    let mut handles = None;
    let mut app = App::new(|ui| {
        let open = ui.state(true);
        let taps = ui.state(0);
        handles = Some((open, taps));
        ui.text("behind")
            .size(140., 38.)
            .on_event(move |cx, event| {
                if matches!(
                    event,
                    Event::PointerUp { .. }
                        | Event::LongPress { .. }
                        | Event::Touch {
                            phase: Touch::Start,
                            ..
                        }
                ) {
                    taps.update(cx, |n| *n += 1);
                }
                false
            });
        ui.show(open, move |ui| {
            ui.text("dismiss").on_pointer_down_outside(move |cx, _, _| {
                open.set(cx, false);
                true
            });
        });
    });
    let (open, taps) = handles.unwrap();
    let p = Point::new(12., 16.);
    click(&mut app, p);
    assert_eq!(app.peek(|rx| taps.get(rx)), 0);
    app.update(|cx| open.set(cx, true));
    app.touch(1, Touch::Start, p);
    app.advance(Duration::from_secs(1));
    app.touch(1, Touch::End, p);
    assert!(!app.peek(|rx| open.get(rx)));
    assert_eq!(app.peek(|rx| taps.get(rx)), 0);
    click(&mut app, p);
    assert_eq!(app.peek(|rx| taps.get(rx)), 1);
}

#[test]
fn repeated_test_ids_follow_visible_document_order_across_remounts() {
    let mut handles = None;
    let mut app = App::new(|ui| {
        let open = ui.state(true);
        let mut first = None;
        let mut second = None;
        let list = ui
            .scroll(|ui| {
                first = Some(ui.text("a").height(50.).test_id("title").id());
                ui.show(open, |ui| {
                    ui.text("b").height(50.).test_id("title");
                });
                second = Some(ui.text("c").height(50.).test_id("title").id());
            })
            .height(50.)
            .id();
        handles = Some((list, first.unwrap(), second.unwrap(), open));
    });
    let (list, first, last, open) = handles.unwrap();
    app.flush();
    assert_eq!(app.find("title"), Some(first));
    app.scroll_to(list, Point::new(0., 50.));
    app.flush();
    let middle = app.find("title").unwrap();
    assert_ne!(middle, first);
    assert_ne!(middle, last);
    app.update(|cx| open.set(cx, false));
    assert_eq!(app.find("title"), Some(last));
    app.update(|cx| open.set(cx, true));
    let fresh = app.find("title").unwrap();
    assert!(![first, middle, last].contains(&fresh));
}

#[test]
fn measuring_a_filling_child_tracks_its_parent_as_the_panel_opens_and_closes() {
    struct Panel;
    impl Element for Panel {
        fn layout(&mut self, limits: Limits, children: &mut LayoutChildren) -> Size {
            if children.is_final() {
                let child = children.measure(
                    0,
                    Limits {
                        min: Size::new(limits.min.width, 0.),
                        max: Size::new(limits.min.width, f32::INFINITY),
                    },
                );
                if child.height > 0. {
                    children.place(0, child.into());
                }
            }
            limits.min
        }
    }

    let mut height = None;
    let mut app = App::new(|ui| {
        let expanded = ui.state(0.);
        height = Some(expanded);
        ui.element_with_children(Panel, |ui| {
            ui.scroll(|ui| {
                ui.text("Details");
            })
            .fill()
            .test_id("body");
        })
        .width(220.)
        .height(expanded);
    });
    app.flush();
    let body = app.find("body").unwrap();
    assert_eq!(app.bounds(body), None);
    for h in [640., 190.25, 0., 83.5] {
        app.update(|cx| height.unwrap().set(cx, h));
        assert_eq!(app.bounds(body).map(|r| r.height), (h > 0.).then_some(h));
    }
}

#[test]
fn placement_observers_follow_siblings_even_when_the_first_mounts_later() {
    let bottom = Rc::new(Cell::new(0.));
    let space = Rc::new(Cell::new(0.));
    let mut shown = None;
    let mut app = App::new(|ui| {
        let open = ui.state(false);
        shown = Some(open);
        ui.column(|ui| {
            let preceding = bottom.clone();
            ui.show(open, move |ui| {
                let preceding = preceding.clone();
                let mut card = ui.column(|_| {}).height(72.);
                card.observe_geometry(move |_, g| preceding.set(g.bounds.bottom()));
            });
            let gap = space.clone();
            let mut footer = ui.column(|_| {}).height(19.);
            footer.observe_geometry(move |_, g| gap.set(g.bounds.y - bottom.get()));
        })
        .gap(8.);
    });
    app.flush();
    app.update(|cx| shown.unwrap().set(cx, true));
    assert_eq!(space.get(), 8.);
}

#[test]
fn a_toolbar_button_can_leave_pointer_focus_alone_and_still_accept_tab() {
    let clicks = Rc::new(Cell::new(0));
    let mut app = App::new(|ui| {
        let value = ui.state(String::from("text"));
        ui.text_field(value).size(130., 32.).test_id("editor");
        let count = clicks.clone();
        ui.text("Bold")
            .on_activate(move |_| count.set(count.get() + 1))
            .focus_on_press(false)
            .test_id("bold");
    });
    app.flush();
    let field = app.find("editor").unwrap();
    let bold = app.find("bold").unwrap();
    app.focus(Some(field));
    let selection = TextSelection::new(4, 0);
    app.apply_edit(field, TextEdit::Select(selection));
    let p = app.bounds(bold).unwrap().center();
    click(&mut app, p);
    assert_eq!(clicks.get(), 1);
    assert_eq!(app.focused(), Some(field));
    assert_eq!(app.text_input(field).unwrap().selection, selection);
    app.event(key("Tab"));
    assert_eq!(app.focused(), Some(bold));
    app.event(key("Enter"));
    assert_eq!(clicks.get(), 2);
}

#[test]
fn a_press_handler_can_protect_focus_until_touch_release() {
    let keep = Rc::new(Cell::new(true));
    let taps = Rc::new(Cell::new(0));
    let mut app = App::new(|ui| {
        ui.text("Editor").focusable().test_id("editor");
        let guard = keep.clone();
        let taps = taps.clone();
        ui.column(|ui| {
            ui.text("Find")
                .on_activate(move |_| taps.set(taps.get() + 1))
                .test_id("find");
        })
        .on_capture(move |cx, event| {
            if matches!(event, Event::PointerDown { .. }) && guard.get() {
                cx.keep_focus_on_press();
                return true;
            }
            false
        });
    });
    app.flush();
    let editor = app.find("editor").unwrap();
    let button = app.find("find").unwrap();
    let p = app.bounds(button).unwrap().center();
    app.focus(Some(editor));
    app.touch(7, Touch::Start, p);
    app.touch(7, Touch::End, p);
    assert_eq!(app.focused(), Some(editor));
    click(&mut app, p);
    assert_eq!(app.focused(), Some(editor));
    assert_eq!(taps.get(), 2);
    keep.set(false);
    click(&mut app, p);
    assert_eq!(app.focused(), Some(button));
}

#[test]
fn keyboard_insets_can_arrive_before_a_scroll_view_shrinks() {
    let mut size = None;
    let mut app = App::new(|ui| {
        let h = ui.state(360.);
        size = Some(h);
        ui.scroll(|ui| {
            ui.text("Heading").height(280.);
            let draft = ui.state("Composing".to_owned());
            ui.text_field(draft).height(40.).test_id("input");
            ui.text("Footer").height(40.);
        })
        .height(h)
        .test_id("panel");
    });
    app.resize(Size::new(320., 360.), 1.);
    let input = app.find("input").unwrap();
    let panel = app.find("panel").unwrap();
    app.focus(Some(input));
    app.event(Event::Preedit {
        text: "pin".into(),
        selection: None,
    });
    let height = size.unwrap();
    app.update_window(|w| w.keyboard.bottom = 220.);
    app.flush();
    assert_eq!(app.scroll_offset(panel), Some(Point::ZERO));
    assert!(app.caret().unwrap().y > 140.);
    app.scene();
    assert!(!app.needs_frame());
    let resize = |app: &mut App, h| app.update(|cx| height.set(cx, h));
    resize(&mut app, 300.);
    resize(&mut app, 200.);
    resize(&mut app, 140.);
    assert!(app.caret().unwrap().bottom() <= 140.01);
    resize(&mut app, 96.);
    assert!(app.bounds(input).unwrap().bottom() <= 96.01);
    resize(&mut app, 24.);
    let caret = app.caret().unwrap();
    assert!(caret.y >= 0. && caret.bottom() <= 24.01);
    app.scene();
    assert!(!app.needs_frame());
    assert!(app.text_input(input).unwrap().marked.is_some());

    app.update_window(|w| w.keyboard.bottom = 0.);
    resize(&mut app, 360.);
    app.update_window(|w| w.keyboard.bottom = 220.);
    app.flush();
    resize(&mut app, 300.);
    app.scroll_to(panel, Point::new(0., 12.));
    app.flush();
    resize(&mut app, 140.);
    assert_eq!(app.scroll_offset(panel).unwrap().y, 12.);
}

#[test]
fn keyboard_scrolling_runs_after_actions_and_hands_edges_to_the_outer_view() {
    let changes = Rc::new(std::cell::RefCell::new(Vec::new()));
    let presses = Rc::new(Cell::new(0));
    let mut scrolling = None;
    let mut app = App::new(|ui| {
        let enabled = ui.state(true);
        scrolling = Some(enabled);
        ui.scroll(|ui| {
            let presses = presses.clone();
            let log = changes.clone();
            ui.scroll(|ui| {
                ui.text("Open")
                    .height(20.)
                    .on_activate(move |_| presses.set(presses.get() + 1))
                    .test_id("button");
                ui.text("body").height(300.);
            })
            .size(160., 80.)
            .layout(|s| s.flex_shrink = 0.)
            .user_scroll(enabled)
            .on_event(move |_, event| {
                if let Event::Scrolled { offset, source } = event {
                    log.borrow_mut().push((offset.y, *source));
                }
                matches!(event, Event::Key { key, .. } if key=="ArrowDown")
            })
            .test_id("inner");
            ui.text("end").height(320.);
        })
        .size(160., 120.)
        .test_id("outer");
    });
    let inner = app.find("inner").unwrap();
    let outer = app.find("outer").unwrap();
    app.focus(app.find("button"));
    let offset = |app: &App, id| app.scroll_offset(id).unwrap().y;
    assert!(app.event(key(" ")));
    assert_eq!(presses.get(), 1);
    assert!(app.event(key("ArrowDown")));
    assert_eq!(offset(&app, inner), 0.);
    assert_eq!(offset(&app, outer), 0.);
    assert!(app.event(key("PageDown")));
    assert_eq!(offset(&app, inner), 70.);
    assert_eq!(&*changes.borrow(), &[(70., ScrollSource::Keyboard)]);
    assert!(app.event(key("PageUp")));
    assert_eq!(offset(&app, inner), 0.);
    assert!(app.event(key("End")));
    assert_eq!(offset(&app, inner), 240.);
    assert!(app.event(key("PageDown")));
    assert_eq!(offset(&app, outer), 105.);
    assert!(app.event(key("Home")));
    assert_eq!(offset(&app, inner), 0.);
    assert!(app.event(key("Home")));
    assert_eq!(offset(&app, outer), 0.);
    assert!(!app.event(key("Home")));
    app.update(|cx| scrolling.unwrap().set(cx, false));
    assert!(app.event(key("PageDown")));
    assert_eq!(offset(&app, inner), 0.);
    assert_eq!(offset(&app, outer), 105.);
}

#[test]
fn typing_spaces_in_a_scroller_does_not_turn_the_page() {
    let mut app = App::new(|ui| {
        ui.scroll(|ui| {
            let v = ui.state(String::new());
            ui.text_field(v).height(30.).test_id("draft");
            ui.text("tail").height(500.);
        })
        .size(200., 80.)
        .test_id("page");
    });
    let page = app.find("page").unwrap();
    let field = app.find("draft").unwrap();
    app.focus(Some(field));
    assert!(!app.event(key(" ")));
    assert!(app.event(Event::Text(" ".into())));
    assert_eq!(app.field(field).unwrap().text, " ");
    assert_eq!(app.scroll_offset(page).unwrap().y, 0.);
    assert!(app.event(key("PageDown")));
    assert_eq!(app.scroll_offset(page).unwrap().y, 70.);
}

#[test]
fn horizontal_key_scrolls_follow_direction_and_respect_modifiers() {
    let mut app = App::new(|ui| {
        ui.scroll_x(|ui| {
            ui.text("wide").size(560., 40.).test_id("wide");
        })
        .size(160., 40.)
        .layout(|s| s.direction = taffy::Direction::Rtl)
        .focusable()
        .test_id("strip");
    });
    let strip = app.find("strip").unwrap();
    app.focus(Some(strip));
    let x = |app: &App| app.scroll_offset(strip).unwrap().x;
    let child = app.find("wide").unwrap();
    let check = |app: &App, offset: f32| {
        assert_eq!(x(app), offset);
        let geometry = app.geometry(strip).unwrap();
        let item = app.child_geometry(strip).unwrap()[0];
        assert_eq!(item.layout.x, 0.);
        assert_eq!(app.bounds(child).unwrap().x, -offset);
        assert_eq!(
            geometry.content_to_window(item.layout.origin()),
            item.geometry.bounds.origin()
        );
        assert_eq!(app.hit_test(Point::new(20., 20.)), Some(child));
    };
    check(&app, 400.);
    assert!(app.event(key("ArrowLeft")));
    check(&app, 360.);
    assert!(app.event(key(" ")));
    check(&app, 220.);
    let mut control = key("End");
    if let Event::Key { modifiers, .. } = &mut control {
        modifiers.ctrl = true;
    }
    assert!(!app.event(control));
    check(&app, 220.);
    let mut shift_space = key("Space");
    if let Event::Key { modifiers, .. } = &mut shift_space {
        modifiers.shift = true;
    }
    assert!(app.event(shift_space));
    check(&app, 360.);
    assert!(app.event(key("ArrowRight")));
    check(&app, 400.);
    assert!(app.event(key("End")));
    check(&app, 0.);
    assert!(app.event(key("Home")));
    check(&app, 400.);
}

#[test]
fn queued_host_work_cannot_reenter_an_app_after_a_panicking_callback() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let mut app = App::new(|ui| {
        ui.text("exit")
            .test_id("exit")
            .on_activate(|_| panic!("callback failed"));
        ui.on_close_requested(|_| panic!("late close request"));
        ui.canvas(|_| panic!("late paint")).size(100., 20.);
    });
    let button = app.find("exit").unwrap();
    app.focus(Some(button));
    assert!(catch_unwind(AssertUnwindSafe(|| app.event(key("Enter")))).is_err());
    app.flush();
    app.tick();
    app.advance(Duration::from_millis(500));
    assert_eq!(app.next_wake(), None);
    assert!(!app.event(key("Enter")));
    assert!(!app.activate(button));
    assert!(!app.wheel(
        Point::ZERO,
        Point::new(0., 40.),
        Modifiers::default(),
        WheelInput::Notch
    ));
    assert!(app.scene().items.is_empty());
    assert!(app.snapshot().items.is_empty());
    assert!(app.allow_close());
}

#[test]
fn a_late_child_observes_the_live_container_through_structural_branches() {
    let mut app = App::new(|_| {});
    let (rows, open) = app.mount(|ui| {
        let rows = ui.keyed::<i32, ()>();
        let open = ui.state(false);
        ui.row(|ui| {
            ui.text("label").height(24.);
            ui.show(open, move |ui| {
                ui.each(rows, |ui, _, _| {
                    let mut row = ui.parent();
                    let over = row.interaction();
                    let geometry = row.geometry();
                    let target = row.target();
                    ui.show(over.select(|s| s.hovered), move |ui| {
                        ui.text(geometry.select(|g| format!("{}", g.size.width)))
                            .test_id("more")
                            .on_activate(move |cx| target.focus(cx));
                    });
                });
            });
        })
        .size(200., 40.)
        .focusable()
        .test_id("row");
        (rows, open)
    });
    app.event(Event::PointerMove(Point::new(10., 10.)));
    app.update(|cx| {
        rows.insert(cx, 1, ());
        open.set(cx, true);
    });
    let more = app.find("more").unwrap();
    assert!(
        app.semantics()
            .iter()
            .any(|s| s.id == more && s.name == "200")
    );
    assert!(app.activate(more));
    assert_eq!(app.focused(), app.find("row"));
    app.update(|cx| open.set(cx, false));
    assert!(app.find("more").is_none());
    app.event(Event::PointerLeave);
    app.update(|cx| open.set(cx, true));
    assert!(app.find("more").is_none());
    app.event(Event::PointerMove(Point::new(10., 10.)));
    assert!(app.find("more").is_some());
    app.event(Event::PointerLeave);
    assert!(app.find("more").is_none());
}
