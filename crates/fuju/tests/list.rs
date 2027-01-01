use fuju::*;
use std::{cell::Cell, rc::Rc};

fn labels(app: &App) -> Vec<String> {
    app.semantics()
        .into_iter()
        .filter(|n| n.role == Role::Text)
        .map(|n| n.name)
        .collect()
}

#[test]
fn keyed_children_keep_local_state_until_their_entry_disappears() {
    let mut source = None;
    let disposals = Rc::new(Cell::new(0));
    let mut app = App::new(|ui| {
        let rows = ui.keyed::<String, String>();
        source = Some(rows);
        let disposals = disposals.clone();
        ui.column(|ui| {
            ui.each(rows, move |ui, id, label| {
                let disposals = disposals.clone();
                ui.on_dispose(move || disposals.set(disposals.get() + 1));
                ui.text(label).test_id(id);
            });
        });
    });
    let rows = source.unwrap();
    let a = "a".to_owned();
    app.update(|cx| {
        rows.insert(cx, a.clone(), "one".into());
        rows.insert(cx, "b".into(), "two".into());
        rows.insert_at(cx, 1, "c".into(), "three".into());
    });
    assert_eq!(labels(&app), ["one", "three", "two"]);
    let first = app.find("a").unwrap();
    app.update(|cx| {
        rows.insert(cx, a.clone(), "ONE".into());
        rows.move_to(cx, &a, 2);
    });
    assert_eq!(labels(&app), ["three", "two", "ONE"]);
    assert_eq!(app.find("a"), Some(first));
    assert_eq!(disposals.get(), 0);
    app.update(|cx| {
        rows.remove(cx, &a);
        rows.insert(cx, a, "fresh".into());
    });
    assert_eq!(disposals.get(), 1);
    assert_ne!(app.find("a"), Some(first));
    assert_eq!(labels(&app), ["three", "two", "fresh"]);
}

#[test]
fn a_reordered_snapshot_refreshes_values_without_rebuilding_the_row() {
    let mut source = None;
    let mut app = App::new(|ui| {
        let rows = ui.state(vec![(1, "first"), (2, "second")]);
        source = Some(rows);
        ui.each_by(
            rows,
            |r| r.0,
            |ui, id, row| {
                ui.text(row.select(|r| r.1)).test_id(id.to_string());
            },
        );
    });
    app.flush();
    let second = app.find("2").unwrap();
    app.update(|cx| {
        source.unwrap().set(cx, vec![(2, "changed"), (3, "third")]);
    });
    assert_eq!(labels(&app), ["changed", "third"]);
    assert_eq!(app.find("2"), Some(second));
    assert_eq!(app.find("1"), None);
}

fn mounted_list(count: usize, follow: bool) -> (App, NodeId, Keyed<usize, f32>) {
    let mut source = None;
    let mut app = App::new(|ui| {
        let rows = ui.keyed::<usize, f32>();
        source = Some(rows);
        ui.list(rows, |ui, key, height| {
            ui.column(|_| {}).height(height).test_id(key.to_string());
        })
        .grow()
        .estimated_row_height(20.)
        .overscan(50.)
        .follow_tail(follow)
        .test_id("list");
    });
    app.resize(Size::new(200., 100.), 1.25);
    let rows = source.unwrap();
    app.update(|cx| {
        for i in 0..count {
            rows.insert(cx, i, 20.);
        }
    });
    let id = app.find("list").unwrap();
    (app, id, rows)
}

#[test]
fn a_virtual_list_preserves_the_top_visible_key_and_fractional_position() {
    let (mut app, list, rows) = mounted_list(10_000, false);
    assert!(app.find("1000").is_none());
    app.scroll_to(list, Point::new(0., 20002.25));
    app.flush();
    let anchor = app.find("1000").unwrap();
    assert!(app.find("0").is_none());
    assert_eq!(app.bounds(anchor).unwrap().y, -2.25);
    let tree = app.semantics();
    let row_id = tree
        .iter()
        .find(|n| n.id == anchor)
        .unwrap()
        .parent
        .unwrap();
    let row = tree.iter().find(|n| n.id == row_id).unwrap();
    assert_eq!(row.role, Role::ListItem);
    assert_eq!(
        (row.info.position, row.info.count),
        (Some(1001), Some(10_000))
    );
    app.update(|cx| {
        rows.insert_at(cx, 0, 10_001, 20.);
        rows.insert(cx, 999, 36.75);
    });
    assert_eq!(app.find("1000"), Some(anchor));
    assert_eq!(app.bounds(anchor).unwrap().y, -2.25);
    assert_eq!(app.scroll_offset(list).unwrap().y, 20039.);
    assert!(
        app.semantics()
            .iter()
            .filter(|n| n.role == Role::ListItem)
            .count()
            < 20
    );
    app.update(|cx| {
        rows.move_to(cx, &1000, 1500);
    });
    assert_eq!(app.find("1000"), Some(anchor));
    assert_eq!(app.bounds(anchor).unwrap().y, -2.25);
}

#[test]
fn following_the_tail_suspends_on_scroll_and_resumes_at_the_end() {
    let (mut app, list, rows) = mounted_list(100, true);
    assert_eq!(app.scroll_offset(list).unwrap().y, 1900.);
    app.update(|cx| {
        rows.insert(cx, 100, 50.5);
    });
    assert_eq!(app.scroll_offset(list).unwrap().y, 1950.5);
    assert_eq!(app.bounds(app.find("100").unwrap()).unwrap().bottom(), 100.);
    app.scroll_to(list, Point::new(0., 1750.));
    app.flush();
    app.update(|cx| {
        rows.insert(cx, 101, 21.);
    });
    assert_eq!(app.scroll_offset(list).unwrap().y, 1750.);
    app.scroll_to(list, Point::new(0., 10000.));
    app.flush();
    app.update(|cx| {
        rows.insert(cx, 102, 30.);
    });
    assert_eq!(app.scroll_offset(list).unwrap().y, 2001.5);
    assert_eq!(app.bounds(app.find("102").unwrap()).unwrap().bottom(), 100.);
}

#[test]
fn wheel_scrolling_respects_fractional_gaps_and_padding() {
    let mut source = None;
    let mut app = App::new(|ui| {
        let rows = ui.keyed::<usize, f32>();
        source = Some(rows);
        ui.list(rows, |ui, key, height| {
            ui.column(|_| {}).height(height).test_id(key.to_string());
        })
        .grow()
        .estimated_row_height(21.5)
        .overscan(0.)
        .gap(2.25)
        .padding(5.5)
        .test_id("list");
    });
    app.resize(Size::new(240., 120.), 1.5);
    let rows = source.unwrap();
    app.update(|cx| {
        for i in 0..100 {
            rows.insert(cx, i, 21.5);
        }
    });
    let list = app.find("list").unwrap();
    assert!(app.event(Event::Scroll {
        position: Point::new(40., 40.),
        delta: Point::new(0., 475.)
    }));
    assert_eq!(app.scroll_offset(list).unwrap().y, 475.);
    assert_eq!(app.bounds(app.find("20").unwrap()).unwrap().y, 5.5);
    assert!(app.event(Event::Scroll {
        position: Point::new(40., 40.),
        delta: Point::new(0., 5000.)
    }));
    let last = app.bounds(app.find("99").unwrap()).unwrap();
    assert_eq!(last.bottom(), 114.5);
    app.update(|cx| {
        for k in 0..100 {
            rows.remove(cx, &k);
        }
    });
    assert!(app.find("99").is_none());
    assert_eq!(app.scroll_offset(list), Some(Point::ZERO));
}

#[test]
fn a_large_overestimate_still_fills_the_viewport_at_either_end() {
    for follow in [false, true] {
        let mut source = None;
        let mut app = App::new(|ui| {
            let rows = ui.keyed::<usize, ()>();
            source = Some(rows);
            ui.list(rows, |ui, key, _| {
                ui.column(|_| {}).height(1.5).test_id(key.to_string());
            })
            .grow()
            .estimated_row_height(1024.)
            .overscan(0.)
            .follow_tail(follow);
        });
        app.resize(Size::new(200., 240.), 1.);
        let rows = source.unwrap();
        app.update(|cx| {
            for i in 0..1000 {
                rows.insert(cx, i, ());
            }
        });
        let first = if follow { 840 } else { 0 };
        let last = first + 159;
        let top = app.bounds(app.find(&first.to_string()).unwrap()).unwrap();
        let bottom = app.bounds(app.find(&last.to_string()).unwrap()).unwrap();
        assert_eq!(top.y, 0.);
        assert_eq!(bottom.bottom(), 240.);
    }
}

#[test]
fn following_fractional_rows_does_not_keep_requesting_layout() {
    let mut source = None;
    let mut app = App::new(|ui| {
        let rows = ui.keyed::<usize, ()>();
        source = Some(rows);
        ui.list(rows, |ui, _, _| {
            ui.column(|_| {}).height(15.01);
        })
        .grow()
        .estimated_row_height(15.01)
        .gap(0.2)
        .follow_tail(true);
    });
    app.resize(Size::new(210., 153.3), 1.5);
    let rows = source.unwrap();
    app.update(|cx| {
        for i in 0..100 {
            rows.insert(cx, i, ());
        }
    });
    app.scene();
    assert!(!app.needs_frame());
}

#[test]
fn an_outer_scroll_view_limits_the_materialized_range() {
    let mut source = None;
    let mut app = App::new(|ui| {
        let rows = ui.keyed::<usize, ()>();
        source = Some(rows);
        ui.scroll(|ui| {
            ui.list(rows, |ui, key, _| {
                ui.column(|_| {}).height(20.).test_id(key.to_string());
            })
            .estimated_row_height(20.)
            .height(20_000.)
            .layout(|style| style.flex_shrink = 0.);
        })
        .grow()
        .test_id("outer");
    });
    app.resize(Size::new(200., 100.), 1.);
    let rows = source.unwrap();
    app.update(|cx| {
        for i in 0..1000 {
            rows.insert(cx, i, ());
        }
    });
    assert!(app.find("500").is_none());
    app.scroll_to(app.find("outer").unwrap(), Point::new(0., 10_000.));
    app.flush();
    assert_eq!(app.bounds(app.find("500").unwrap()).unwrap().y, 0.);
    assert!(app.find("0").is_none());
}

#[test]
fn a_variable_height_jump_lands_on_the_measured_row_and_restores_the_reading_position() {
    let mut handles = None;
    let mut app = App::new(|ui| {
        let rows = ui.keyed::<String, f32>();
        let mut list = ui
            .list(rows, |ui, k, height| {
                ui.column(|_| {}).height(height).test_id(k);
            })
            .grow()
            .gap(1.5)
            .padding(4.5)
            .estimated_row_height(42.)
            .overscan(24.);
        handles = Some((rows, list.target(), list.list_info(), list.list_metrics()))
    });
    let (rows, target, info, metrics) = handles.unwrap();
    app.resize(Size::new(222., 148.), 1.5);
    let source = |i: usize| (i.to_string(), 15.25 + (i % 7) as f32 * 4.);
    app.update(|cx| {
        rows.reconcile(cx, (0..5000).map(source));
        target.scroll_to_row(cx, 3210, ListAlign::End);
    });
    let read = app.peek(|rx| info.cloned(rx));
    assert_eq!(read.count, 5000);
    assert!(read.rows.len() < 20);
    assert_eq!(read.visible().last().unwrap().visible.height, 3.);
    assert_eq!(read.row(3210).unwrap().bounds.bottom(), 143.5);
    let pos = read.top.unwrap();
    let anchored = read.row(pos.index).unwrap().clone();
    assert_eq!(metrics.offset(pos), Some(read.offset));
    assert_eq!(metrics.position(read.offset), Some(pos));
    assert_eq!(metrics.extent(), Some(read.max_offset + 139.));
    assert_eq!(metrics.measured(3210), Some(true));
    let range = metrics.row(3210).unwrap();
    assert_eq!(range.end - range.start, f64::from(source(3210).1));
    assert_eq!(metrics.position(range.end + 1.).unwrap().index, 3210);
    assert_eq!(metrics.position(range.end + 1.5).unwrap().index, 3211);
    assert_eq!(metrics.measured(1000), Some(false));
    let estimate = metrics.row(1000).unwrap();
    assert_eq!(estimate.end - estimate.start, 42.);
    assert!(app.find("1000").is_none());
    app.update(|cx| target.follow_tail(cx, true));
    assert!(app.peek(|rx| info.with(rx, |i| i.following_tail)));
    assert_eq!(
        app.bounds(app.find("4999").unwrap()).unwrap().bottom(),
        143.5
    );
    app.update(|cx| {
        target.follow_tail(cx, false);
        target.restore_position(cx, pos);
    });
    let id = app.find(&pos.index.to_string()).unwrap();
    assert_eq!(app.bounds(id).unwrap().y, anchored.bounds.y);
    app.update(|cx| {
        rows.reconcile(cx, (0..5000).map(source).rev());
    });
    assert_eq!(app.bounds(id).unwrap().y, anchored.bounds.y);
    assert_eq!(
        app.peek(|rx| info.with(rx, |i| i.top.unwrap().index)),
        4999 - pos.index
    );
    app.update(|cx| {
        target.remeasure(cx, 0..5000);
        target.scroll_to_row(cx, 11, ListAlign::Center);
    });
    let r = app.peek(|rx| info.with(rx, |i| i.row(11).unwrap().bounds));
    assert_eq!(r.y + r.height * 0.5, 74.);
    assert_eq!(metrics.measured(3210), Some(false));
    assert_eq!(metrics.measured(11), Some(true));
    assert_eq!(
        metrics.row(11),
        app.list_metrics(target.id()).unwrap().row(11)
    );
    drop(app);
    assert_eq!(metrics.extent(), None);
}

#[test]
fn a_long_document_keeps_fractional_row_origins_and_small_scroll_deltas() {
    let mut app = App::new(|ui| {
        let pages = ui.keyed::<usize, ()>();
        ui.effect(
            |_| (),
            move |cx, ()| {
                for i in 0..10_000 {
                    pages.insert(cx, i, ());
                }
            },
        );
        ui.list(pages, |ui, _, _| {
            ui.column(|_| {}).height(1024.375);
        })
        .gap(3.25)
        .grow()
        .overscan(100.)
        .estimated_row_height(1024.375)
        .test_id("pages");
    });
    app.resize(Size::new(904., 2150.), 1.5);
    app.flush();
    let id = app.find("pages").unwrap();
    app.scroll_to_row(id, 9001, ListAlign::Start);
    let top = |app: &App, index| app.list_info(id).unwrap().row(index).unwrap().bounds.y;
    assert_eq!(top(&app, 9001), 0.);
    assert_eq!(top(&app, 9002), 1027.625);
    for i in 1..=8 {
        app.event(Event::Scroll {
            position: Point::new(10., 20.),
            delta: Point::new(0., 0.125),
        });
        assert_eq!(top(&app, 9001), -(i as f32) * 0.125);
    }
    app.scroll_to_row(id, 9999, ListAlign::End);
    assert_eq!(top(&app, 9999) + 1024.375, 2150.);
    app.scene();
    assert!(!app.needs_frame());
}

#[test]
fn virtual_row_offsets_reuse_measured_heights_across_a_prepend_and_jump() {
    let mut handles = None;
    let mut app = App::new(|ui| {
        let rows = ui.keyed::<u64, f32>();
        let list = ui
            .list(rows, |ui, _, height| {
                ui.column(|_| {}).height(height);
            })
            .grow()
            .estimated_row_height(20.)
            .test_id("history");
        handles = Some((rows, list.list_metrics(), list.target()));
    });
    app.resize(Size::new(200., 100.), 1.25);
    let (rows, metrics, target) = handles.unwrap();
    app.update(|cx| {
        for i in 0..10_000 {
            rows.insert(cx, i, if i == 1 { 36.25 } else { 20. });
        }
    });
    assert_eq!(metrics.row(1), Some(20.0..56.25));
    assert_eq!(metrics.row(10_000), None);
    assert_eq!(metrics.extent(), Some(200016.25));
    let position = ListPosition {
        index: 5000,
        offset: 3.25,
    };
    assert_eq!(metrics.offset(position), Some(100019.5));
    assert_eq!(metrics.position(100019.5), Some(position));
    app.update(|cx| target.restore_position(cx, position));
    let list = app.find("history").unwrap();
    assert_eq!(app.list_info(list).unwrap().top, Some(position));
    app.update(|cx| rows.insert_at(cx, 0, 10001, 20.));
    let after = app.list_info(list).unwrap();
    assert_eq!(
        after.top,
        Some(ListPosition {
            index: 5001,
            ..position
        })
    );
    assert_eq!(metrics.offset(after.top.unwrap()), Some(after.offset));
    app.update(|cx| {
        target.remeasure(cx, 1..3);
        target.restore_position(cx, position);
    });
    assert_eq!(metrics.extent(), Some(200020.));
    assert_eq!(
        metrics.position(app.list_info(list).unwrap().offset),
        Some(position)
    );
    app.update(|cx| {
        rows.insert(cx, 10001, 1018.5);
        target.remeasure_with_estimate(cx, 0..1, 1020.);
    });
    assert_eq!(metrics.measured(0), Some(false));
    assert_eq!(metrics.extent(), Some(201020.));
    app.resize(Size::new(360., 100.), 1.25);
    app.update(|cx| target.remeasure_with_estimate(cx, 0..1, 1020.));
    assert_eq!(metrics.measured(0), Some(false));
    assert_eq!(metrics.extent(), Some(201020.));
    assert_eq!(app.list_info(list).unwrap().top, Some(position));
    app.update(|cx| target.restore_position(cx, ListPosition::default()));
    assert_eq!(metrics.measured(0), Some(true));
    assert_eq!(metrics.row(0), Some(0.0..1018.5));
    assert_eq!(metrics.extent(), Some(201018.5));
}

#[test]
fn nested_sibling_keys_move_a_live_composition_and_revoke_removed_children() {
    struct Label(String);

    let mut model = None;
    let disposed = Rc::new(Cell::new(0));
    let mut app = App::new(|ui| {
        let step = ui.state(0);
        model = Some(step);
        let disposed = disposed.clone();
        ui.compose(
            move |rx| step.get(rx),
            move |out, i| {
                if i == 3 {
                    out.once("main", |ui| {
                        ui.text("done");
                    });
                    return;
                }
                if i > 0 {
                    out.bind("label", i, |ui, v| {
                        ui.text(v.select(|v| format!("Step {v}")));
                    });
                }
                out.group(
                    "main",
                    i != 0,
                    |ui, large| {
                        ui.column(|_| {})
                            .width(large.select(|l| if *l { 200. } else { 120. }))
                            .test_id("pane")
                    },
                    |nested| {
                        let label = |out: &mut Branch<&'static str>| {
                            out.bind_by(
                                "label",
                                Label(i.to_string()),
                                |a, b| a.0 == b.0,
                                |ui, text| {
                                    ui.text(text.select(|v| v.0.clone())).test_id("label");
                                },
                            );
                        };
                        if i > 0 {
                            label(nested);
                        }
                        let disposed = disposed.clone();
                        nested.once("edit", |ui| {
                            let draft = ui.state(String::new());
                            ui.on_dispose(move || disposed.set(disposed.get() + 1));
                            ui.text_field(draft).height(24.).test_id("edit");
                        });
                        if i == 0 {
                            label(nested);
                        }
                    },
                );
            },
        );
    });
    app.flush();
    let field = app.find("edit").unwrap();
    let label = app.find("label").unwrap();
    let pane = app.find("pane").unwrap();
    assert!(app.bounds(field).unwrap().y < app.bounds(label).unwrap().y);
    app.focus(Some(field));
    assert!(app.apply_edit(
        field,
        TextEdit::Mark {
            range: None,
            text: "pin".into(),
            selection: None,
        }
    ));
    for i in 1..=2 {
        app.update(|cx| model.unwrap().set(cx, i));
        assert_eq!(app.focused(), Some(field));
        assert_eq!(app.text_input(field).unwrap().marked, Some(0..3));
        assert_eq!(app.find("label"), Some(label));
        assert_eq!(app.bounds(pane).unwrap().width, 200.);
        assert!(app.bounds(field).unwrap().y > app.bounds(label).unwrap().y);
        assert_eq!(labels(&app), [format!("Step {i}"), i.to_string()]);
    }
    app.update(|cx| model.unwrap().set(cx, 3));
    assert_eq!(disposed.get(), 1);
    assert_eq!(app.focused(), None);
    assert_eq!(labels(&app), ["done"]);
    assert!(app.bounds(field).is_none());
}

#[test]
fn placement_and_scroll_callbacks_see_the_new_viewport_and_row_measurements_together() {
    let limit = Rc::new(Cell::new(0.0));
    let reported = Rc::new(Cell::new(0.0));
    let mut inputs = None;
    let mut app = App::new(|ui| {
        let rows = ui.keyed::<usize, f32>();
        let height = ui.state(60.);
        inputs = Some((rows, height));
        let mut list = ui
            .list(rows, |ui, _, h| {
                ui.column(|_| {}).height(h);
            })
            .estimated_row_height(20.)
            .height(height)
            .test_id("rows");
        let info = list.list_info();
        let metrics = list.list_metrics();
        let last = limit.clone();
        list.effect(
            move |rx| info.with(rx, |s| s.max_offset),
            move |_, max| last.set(max),
        );
        let last = limit.clone();
        list.observe_geometry(move |_, g| {
            if g.arranged {
                let end = (metrics.extent().unwrap_or(0.) - f64::from(g.bounds.height)).max(0.);
                assert_eq!(last.get(), end);
            }
        });
        let reported = reported.clone();
        list.on_event(move |cx, event| {
            if let Event::Scrolled { offset, .. } = event {
                let published = info.with(cx, |s| s.offset);
                assert_eq!(published as f32, offset.y);
                reported.set(published);
            }
            false
        });
    });
    let (rows, height) = inputs.unwrap();
    app.update(|cx| {
        for i in 0..10 {
            rows.insert(cx, i, 20.);
        }
        height.set(cx, 75.);
    });
    assert_eq!(limit.get(), 125.);
    app.scroll_to(app.find("rows").unwrap(), Point::new(0., 100.));
    app.flush();
    assert_eq!(reported.get(), 100.);
    app.update(|cx| height.set(cx, 140.));
    assert_eq!(limit.get(), 60.);
    assert_eq!(reported.get(), 60.);
}

#[test]
fn replacing_rows_preserves_geometry_but_invalidates_old_targets() {
    let mut out = None;
    let mut app = App::new(|ui| {
        let rows = ui.keyed::<usize, f32>();
        let mut list = ui
            .list(rows, |ui, _, height| {
                ui.column(|_| {}).height(height);
            })
            .height(52.);
        out = Some((rows, list.list_info()));
    });
    let (rows, info) = out.unwrap();
    let read = |app: &App| app.peek(|rx| info.cloned(rx));
    app.update(|cx| rows.reconcile(cx, [(1, 20.), (2, 20.)]));
    let before = read(&app);
    app.update(|cx| rows.reconcile(cx, [(3, 20.), (4, 20.)]));
    let after = read(&app);
    assert!(before.same_layout(&after));
    assert_ne!(before, after);
    assert!(app.bounds(before.row(0).unwrap().id).is_none());
    app.update(|cx| rows.reconcile(cx, [(3, 19.75), (4, 20.25)]));
    assert!(!after.same_layout(&read(&app)));
}

#[test]
fn a_programmatic_row_jump_overrides_keyboard_follow_without_unmounting_the_editor() {
    let mut handles = None;
    let mut app = App::new(|ui| {
        let rows = ui.keyed::<usize, ()>();
        let list = ui
            .list(rows, |ui, &i, _| {
                if i == 0 {
                    let draft = ui.state(String::from("Draft"));
                    ui.text_field(draft).height(40.).test_id("draft");
                } else {
                    ui.column(|_| {}).height(40.);
                }
            })
            .estimated_row_height(40.)
            .overscan(300.)
            .height(100.);
        handles = Some((rows, list.target()));
    });
    let (rows, list) = handles.unwrap();
    app.resize(Size::new(320., 200.), 1.);
    app.update(|cx| rows.reconcile(cx, (0..6).map(|i| (i, ()))));
    let field = app.find("draft").unwrap();
    app.focus(Some(field));
    app.update_window(|w| w.keyboard.bottom = 100.);
    app.flush();
    app.update(|cx| list.scroll_to_row(cx, 3, ListAlign::Start));
    assert_eq!(app.focused(), Some(field));
    assert_eq!(app.scroll_offset(list.id()).unwrap().y, 120.);
}

#[test]
fn a_focused_row_keeps_its_composition_without_mounting_the_interval_to_it() {
    let built = Rc::new(Cell::new(0));
    let mut out = None;
    let mut app = App::new(|ui| {
        let rows = ui.keyed::<usize, ()>();
        let built = built.clone();
        let mut list = ui
            .list(rows, move |ui, &i, _| {
                built.set(built.get() + 1);
                if i == 500 {
                    let draft = ui.state(String::new());
                    ui.text_field(draft).height(32.5).test_id("field");
                } else {
                    ui.column(|_| {}).height(20.5);
                }
            })
            .estimated_row_height(20.5)
            .gap(1.25)
            .overscan(0.)
            .height(100.);
        out = Some((rows, list.target(), list.list_info()));
    });
    let (rows, target, info) = out.unwrap();
    app.update(|cx| {
        rows.reconcile(cx, (0..1000).map(|i| (i, ())));
        target.scroll_to_row(cx, 500, ListAlign::Start);
    });
    let field = app.find("field").unwrap();
    app.focus(Some(field));
    app.event(Event::Preedit {
        text: "pin".into(),
        selection: None,
    });
    let initial = app.peek(|rx| info.cloned(rx));
    let row = initial.row(500).unwrap().id;
    for index in [0, 970, 500, 0] {
        app.update(|cx| target.scroll_to_row(cx, index, ListAlign::Start));
        let state = app.peek(|rx| info.cloned(rx));
        assert_eq!(state.max_offset, initial.max_offset);
        assert_eq!(state.top.unwrap().index, index);
        assert_eq!(state.row(index).unwrap().bounds.y, 0.);
        assert!(state.layout_range.contains(&index));
        assert_eq!(state.layout_range.contains(&500), index == 500);
        assert_eq!(
            state.layout_range.len() + usize::from(index != 500),
            state.rows.len()
        );
        assert_eq!(state.row(500).unwrap().id, row);
        assert_eq!(state.row(500).unwrap().visible.is_empty(), index != 500);
        assert_eq!(app.focused(), Some(field));
        assert_eq!(app.text_input(field).unwrap().marked, Some(0..3));
        assert!(built.get() < 60);
    }
    app.update(|cx| rows.move_to(cx, &500, 650));
    let moved = app.peek(|rx| info.cloned(rx));
    assert_eq!(moved.row(650).unwrap().id, row);
    assert!(moved.row(500).is_none());
    assert_eq!(moved.row(650).unwrap().bounds.y, 650. * 21.75);
    app.focus(None);
    assert!(app.find("field").is_none());
    assert!(app.peek(|rx| info.with(rx, |i| i.row(650).is_none())));
}

#[test]
fn an_offscreen_reservation_keeps_the_anchor_until_real_content_takes_its_place() {
    let mut out = None;
    let mut app = App::new(|ui| {
        let rows = ui.keyed::<usize, f32>();
        let list = ui
            .list(rows, |ui, key, height| {
                ui.column(|_| {}).height(height).test_id(key.to_string());
            })
            .estimated_row_height(20.)
            .gap(0.5)
            .follow_tail(true)
            .overscan(0.)
            .height(100.);
        out = Some((rows, list.target(), list.list_metrics()));
    });
    let (rows, target, metrics) = out.unwrap();
    app.resize(Size::new(800., 240.), 1.);
    app.update(|cx| {
        rows.reconcile(
            cx,
            (0..1000).map(|i| (i, if i == 0 { 15122.5 } else { 20. })),
        );
        target.remeasure_with_estimate(cx, 0..1, 15000.25);
    });
    assert!(app.find("0").is_none());
    assert_eq!(metrics.row(0), Some(0.0..15000.25));
    assert_eq!(metrics.measured(0), Some(false));
    assert_eq!(metrics.row(1).unwrap().start, 15000.75);

    app.resize(Size::new(1024., 240.), 1.);
    app.flush();
    assert_eq!(app.bounds(target.id()).unwrap().width, 1024.);
    assert_eq!(metrics.row(0), Some(0.0..20.0));
    app.update(|cx| target.remeasure_with_estimate(cx, 0..1, 14800.25));
    assert_eq!(metrics.row(0), Some(0.0..14800.25));
    assert!(app.find("0").is_none());
    let before = app.list_info(target.id()).unwrap();
    assert_eq!(before.offset, before.max_offset);
    app.update(|cx| {
        target.follow_tail(cx, false);
        target.remeasure(cx, 0..1000);
        target.remeasure_with_estimate(cx, 0..1, 15100.75);
    });
    let after = app.list_info(target.id()).unwrap();
    assert_eq!(after.top, before.top);
    assert_eq!(after.offset, before.offset + 300.5);
    app.update(|cx| rows.move_to(cx, &0, 32));
    assert_eq!(metrics.row(32).unwrap().start, 32. * 20.5);
    assert_eq!(metrics.row(33).unwrap().start, 32. * 20.5 + 15101.25);
    app.update(|cx| target.scroll_to_row(cx, 32, ListAlign::Start));
    assert_eq!(metrics.measured(32), Some(true));
    assert_eq!(metrics.row(33).unwrap().start, 32. * 20.5 + 15123.);
    assert_eq!(app.bounds(app.find("0").unwrap()).unwrap().y, 0.);
    app.update(|cx| target.remeasure_with_estimate(cx, 32..usize::MAX, 50.));
    assert_eq!(metrics.measured(32), Some(true));
    let next = metrics.row(33).unwrap();
    assert_eq!(next.start, 32. * 20.5 + 15123.);
    assert_eq!(next.end - next.start, 50.);
    assert_eq!(metrics.measured(33), Some(false));
}
