use fuju::*;

#[test]
fn bidi_selection_and_wrap_have_two_carets_at_a_shared_offset() {
    let font = Font {
        size: 10.,
        ..Font::default()
    };
    let mixed = TextLayout::new(&TestFonts, "AאבB", &font, f32::INFINITY);
    let upstream = TextHit {
        offset: 1,
        affinity: Affinity::Upstream,
    };
    assert_eq!(mixed.caret_rect(upstream).x, 6.);
    assert_eq!(mixed.caret(1).x, 26.);
    assert_eq!(mixed.hit(Point::new(16., 5.)), 3);
    let rects: Vec<_> = mixed.selection(0..3).collect();
    assert_eq!(
        rects,
        [Rect::new(0., 0., 6., 12.), Rect::new(16., 0., 10., 12.)]
    );

    let wrapped = TextLayout::new(&TestFonts, "ab\r\n字\u{2028}d", &font, 6.);
    assert_eq!(
        wrapped
            .lines
            .iter()
            .map(|l| l.text.as_ref())
            .collect::<Vec<_>>(),
        ["a", "b", "字", "d"]
    );
    assert_eq!(wrapped.caret_rect(upstream).origin(), Point::new(6., 0.));
    assert_eq!(wrapped.caret(1).origin(), Point::new(0., 12.));
    assert_eq!(wrapped.hit_caret(Point::new(7., 3.)), upstream);
    assert_eq!(wrapped.caret(3).y, 12.);
    assert_eq!(wrapped.caret(7).y, 24.);
}

#[test]
fn attributed_text_keeps_graphemes_and_baselines_across_wrapping_and_paint() {
    let accent = Color::hex(0x345567);
    let strong = Font {
        size: 15.25,
        weight: 650,
        ..Default::default()
    };
    let mut app = App::new(|ui| {
        ui.text("ábcd 漢字 efg")
            .font_size(10.)
            .line_height(19.5)
            .spans(vec![
                TextSpan {
                    range: 0..4,
                    style: TextStyle {
                        font: Some(strong.clone()),
                        ..Default::default()
                    },
                },
                TextSpan {
                    range: 1..5,
                    style: TextStyle {
                        color: Some(accent),
                        underline: Some(true),
                        ..Default::default()
                    },
                },
            ])
            .line_clamp(2)
            .width(32.)
            .test_id("paragraph");
    });
    let scene = app.scene();
    let id = app.find("paragraph").unwrap();
    assert_eq!(app.bounds(id).unwrap().height, 39.);
    let runs: Vec<_> = scene
        .items
        .iter()
        .filter_map(|draw| match &draw.paint {
            Paint::Text {
                origin,
                text,
                font,
                color,
                width,
            } => Some((origin, text.as_ref(), font, color, width)),
            _ => None,
        })
        .collect();
    assert_eq!(runs[0].1, "á");
    assert_eq!(runs[1].1, "b");
    assert_eq!(runs[0].0.y, runs[1].0.y);
    assert_eq!(runs[1].2, &strong);
    assert_eq!(runs[1].3, &accent);
    assert_eq!(runs.last().unwrap().1, "…");
    assert!(
        runs.iter()
            .all(|(origin, _, _, _, width)| origin.x + **width <= 32.001)
    );
}

#[test]
fn links_observe_the_same_transformed_geometry_as_the_pointer() {
    let mut reads = None;
    let mut app = App::new(|ui| {
        let hit = ui.state(None);
        let mut link = ui
            .text("a漢字b")
            .font_size(10.)
            .padding(3.25)
            .width(86.)
            .text_align(TextAlign::Right)
            .transform(Affine::translate(7.25, 12.5))
            .on_event(move |cx, e| {
                if matches!(e, Event::PointerDown { .. }) {
                    let info = cx.event_info().unwrap();
                    hit.set(cx, Some((info.current, info.bounds, info.text_hit)));
                }
                false
            });
        reads = Some((link.text_geometry(), hit));
    });
    app.flush();
    let (geometry, hit) = reads.unwrap();
    let g = app.peek(|rx| geometry.cloned(rx)).unwrap();
    let word = g.selection(1..7).next().unwrap();
    assert_eq!(word.right(), 7.25 + 86. - 3.25 - 6.);
    app.event(Event::PointerDown {
        position: word.origin() + Point::new(9., 3.),
        button: Button::Primary,
        modifiers: Modifiers::default(),
    });
    let (view, bounds, caret) = app.peek(|rx| hit.get(rx)).unwrap();
    assert_eq!(Some(bounds), app.bounds(view));
    assert_eq!(caret.unwrap().offset, 4);
    let scene = app.scene();
    let draw = &scene.items[0];
    let Paint::Text { origin, .. } = draw.paint else {
        panic!("missing linked text")
    };
    assert_eq!(draw.transform.point(origin).x + 6., word.x);
    assert!(!app.needs_frame());
}

#[test]
fn custom_measurements_see_the_mounted_font_system_and_follow_replacements() {
    struct Metrics(f32);
    impl TextSystem for Metrics {
        fn measure(&self, text: &str, font: &Font) -> TextMetrics {
            TestFonts.measure(
                text,
                &Font {
                    size: self.0,
                    ..font.clone()
                },
            )
        }
    }
    let mut app = App::with_text_system(Metrics(15.), |ui| {
        let fonts = ui.window().text_system();
        let width = |s: &std::rc::Rc<dyn TextSystem>| s.measure("00", &Font::default()).width;
        assert_eq!(ui.peek(|rx| fonts.with(rx, width)), 18.);
        ui.column(|_| {})
            .width(fonts.select(width))
            .height(1.)
            .test_id("ruler");
    });
    app.flush();
    let id = app.find("ruler").unwrap();
    assert_eq!(app.bounds(id).unwrap().width, 18.);
    app.set_text_system(Metrics(25.));
    app.flush();
    let measured = app.text_system().measure("00", &Font::default());
    assert!((app.bounds(id).unwrap().width - 30.).abs() < 0.001);
    assert_eq!(app.bounds(id).unwrap().width, measured.width);
}

#[test]
fn changing_one_paragraph_preserves_surrounding_runs_and_old_geometry() {
    use std::{cell::RefCell, rc::Rc};
    struct Count(Rc<RefCell<Vec<String>>>);
    impl TextSystem for Count {
        fn measure(&self, text: &str, font: &Font) -> TextMetrics {
            self.0.borrow_mut().push(text.to_owned());
            TestFonts.measure(text, font)
        }
    }
    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut value = None;
    let before = "first\nold\r\nlast";
    let mut app = App::with_text_system(Count(calls.clone()), |ui| {
        let text = ui.state(before.to_owned());
        value = Some(text);
        ui.text(text).width(64.).wrap().test_id("text");
    });
    app.flush();
    let id = app.find("text").unwrap();
    let old = app.text_geometry(id).unwrap().layout;
    calls.borrow_mut().clear();
    let after = "first\nnew text with wrapping א🪷\r\nlast";
    app.update(|cx| value.unwrap().set(cx, after.to_owned()));
    let layout = app.text_geometry(id).unwrap().layout;
    assert!(calls.borrow().iter().all(|s| s != "first" && s != "last"));
    assert_eq!(old.lines[1].text.as_ref(), "old");
    let compare = TextLayout::new(&TestFonts, after, &Font::default(), 64.);
    assert_eq!(layout.size, compare.size);
    assert_eq!(layout.lines.len(), compare.lines.len());
    for (line, fresh) in layout.lines.iter().zip(compare.lines.iter()) {
        assert_eq!((line.top, line.baseline), (fresh.top, fresh.baseline));
        assert_eq!(line.range, fresh.range);
        assert_eq!(line.text, fresh.text);
        assert_eq!(line.runs[0].range, fresh.runs[0].range);
    }
}

#[test]
fn appending_to_a_long_wrapped_run_measures_only_short_changed_fragments() {
    use std::{cell::Cell, rc::Rc};
    struct Probe(Rc<Cell<usize>>);
    impl TextSystem for Probe {
        fn measure(&self, text: &str, font: &Font) -> TextMetrics {
            assert!(text.len() < 1024);
            self.0.set(self.0.get() + text.len());
            TestFonts.measure(text, font)
        }
    }
    let bytes = Rc::new(Cell::new(0));
    let mut source = None;
    let mut app = App::with_text_system(Probe(bytes.clone()), |ui| {
        let body = (0..512).map(|i| format!("id{i} 木🪷 ")).collect::<String>();
        let text = ui.state(body);
        source = Some(text);
        ui.text(text).wrap().width(170.).test_id("body");
    });
    app.flush();
    bytes.set(0);
    app.update(|cx| source.unwrap().update(cx, |s| s.push_str("done")));
    assert!(bytes.get() < 1024);
    let layout = app.text_geometry(app.find("body").unwrap()).unwrap().layout;
    assert!(layout.lines.last().unwrap().text.ends_with("done"));
}

#[test]
fn scrolling_a_document_replaces_the_painted_lines_but_keeps_all_caret_positions() {
    let mut app = App::new(|ui| {
        ui.scroll(|ui| {
            let text = (0..1000).map(|i| format!("L{i}\n")).collect::<String>();
            ui.text(text)
                .line_height(20.)
                .width(120.)
                .test_id("document");
        })
        .test_id("view")
        .size(120., 100.);
    });
    let id = app.find("document").unwrap();
    let viewport = app.find("view").unwrap();
    let runs = |app: &mut App| {
        app.scene()
            .items
            .into_iter()
            .filter_map(|d| match d.paint {
                Paint::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let first = runs(&mut app);
    assert!(first.len() < 64);
    assert_eq!(&*first[0], "L0");
    let old = app.text_geometry(id).unwrap();
    assert_eq!(old.layout.lines.len(), 1001);
    app.scroll_to(viewport, Point::new(0., 15_000.5));
    let middle = runs(&mut app);
    assert!(middle.len() < 64 && middle.iter().any(|s| &**s == "L750"));
    let current = app.text_geometry(id).unwrap();
    assert!(std::rc::Rc::ptr_eq(&current.layout, &old.layout));
    assert_eq!(
        current.hit(Point::new(0., 0.)).unwrap().offset,
        old.layout.lines[750].range.start
    );
}

#[test]
fn a_document_can_sample_many_text_boxes_without_keeping_removed_rows_alive() {
    use std::{cell::RefCell, rc::Rc};
    let rows = Rc::new(RefCell::new(Vec::new()));
    let mut flags = None;
    let mut app = App::new(|ui| {
        let mounted = ui.state(true);
        let visible = ui.state(true);
        flags = Some((mounted, visible));
        ui.show(mounted, {
            let rows = rows.clone();
            move |ui| {
                rows.borrow_mut().push(
                    ui.text("a漢אב")
                        .font_size(10.)
                        .width(28.)
                        .clip()
                        .transform(Affine::translate(2.25, 3.25))
                        .visible(visible)
                        .layout_ref(),
                );
            }
        });
    });
    app.flush();
    let (mounted, visible) = flags.unwrap();
    let first = rows.borrow()[0].clone();
    let g = first.text().unwrap();
    let at = |x| g.transform.point(Point::new(x, 5.));
    assert_eq!(g.hit(at(5.)).unwrap().offset, 1);
    assert_eq!(g.character_at(at(5.)), Some(0));
    assert_eq!(g.character_at(at(14.)), Some(1));
    assert_eq!(g.character_at(at(17.)), Some(6));
    assert_eq!(g.character_at(at(26.)), Some(4));
    assert_eq!(g.character_at(at(29.)), None);
    assert_eq!(g.character_at(at(-1.)), None);
    app.update(|cx| visible.set(cx, false));
    assert!(first.attached());
    assert!(first.geometry().is_none() && first.text().is_none());
    app.update(|cx| mounted.set(cx, false));
    app.update(|cx| {
        visible.set(cx, true);
        mounted.set(cx, true);
    });
    assert!(!first.attached() && first.text().is_none());
    assert_eq!(rows.borrow()[1].geometry().unwrap().bounds.width, 28.);
    drop(app);
    assert!(!rows.borrow()[1].attached());
}

#[test]
fn spanning_styles_survive_line_breaks_and_stop_before_the_next_grapheme() {
    let span = |range, color| TextSpan {
        range,
        style: TextStyle {
            color: Some(color),
            ..Default::default()
        },
    };
    let layout = TextLayout::styled(
        &TestFonts,
        "one\n\ntwo\nx\u{0301}y\nz",
        &Font::default(),
        120.,
        Default::default(),
        &[span(5..14, Color::BLUE), span(0..10, Color::RED)],
    );
    assert_eq!(layout.lines[2].runs[0].style.color, Some(Color::RED));
    assert_eq!(layout.lines[3].runs[0].text.as_ref(), "x\u{0301}");
    assert_eq!(layout.lines[3].runs[0].style.color, Some(Color::RED));
    assert_eq!(layout.lines[3].runs[1].style.color, Some(Color::BLUE));
    assert_eq!(layout.lines[4].runs[0].style.color, None);
}

#[test]
fn inline_objects_wrap_like_characters_and_keep_separate_boxes() {
    let object = InlineObject {
        baseline: Some(15.25),
        ..InlineObject::new(Size::new(23.5, 18.5))
    };
    let text = "xx\u{fffc}\u{fffc}\u{0301}z";
    let spans = vec![TextSpan::object(2, object), TextSpan::object(5, object)];
    let mut app = App::new(|ui| {
        ui.text(text)
            .font_size(10.)
            .width(30.)
            .line_height(12.)
            .wrap()
            .spans(spans)
            .test_id("annotated");
    });
    let scene = app.scene();
    let p = app.text_geometry(app.find("annotated").unwrap()).unwrap();
    let a = p.layout.object_rect(2).unwrap();
    let b = p.layout.object_rect(5).unwrap();
    assert_eq!(a.size(), object.size);
    assert_eq!(b.size(), object.size);
    assert!(a.y >= 12. && b.y >= a.bottom());
    assert_eq!(a.y + 15.25, p.layout.line_at(2).unwrap().baseline);
    assert_eq!(p.layout.character_at(b.center()), Some(5));
    assert_eq!(p.layout.selection(2..8).count(), 2);
    assert_eq!(p.layout.selection(5..8).next().unwrap().width, 23.5);
    assert!(p.layout.object_rect(8).is_none());
    assert!(scene.items.iter().all(
        |item| !matches!(&item.paint, Paint::Text { text, .. } if text.contains(OBJECT_REPLACEMENT))
    ));
    let clipped = TextLayout::styled(
        &TestFonts,
        text,
        &Font {
            size: 10.,
            ..Default::default()
        },
        22.,
        TextOptions {
            ellipsis: true,
            ..Default::default()
        },
        &[TextSpan::object(2, object)],
    );
    assert!(clipped.object_rect(2).is_none());
    assert_eq!(&*clipped.lines[0].runs.last().unwrap().text, "…");
}

#[test]
fn inline_views_keep_their_identity_and_pointer_bounds_through_reflow_and_elision() {
    let mut controls = None;
    let mut app = App::new(|ui| {
        let width = ui.state(110.);
        let icon_width = ui.state(21.25);
        let at = ui.state(3_usize);
        let pressed = ui.state(false);
        ui.text("AA \u{fffc} BB \u{fffc} end")
            .inline_children(|ui| {
                ui.row(|_| {})
                    .width(icon_width)
                    .height(16.)
                    .inline_at(at, InlineAlign::Center)
                    .on_activate(move |cx| {
                        pressed.set(cx, true);
                    })
                    .test_id("item");
            })
            .font_size(10.)
            .padding(2.25)
            .line_clamp(2)
            .width(width)
            .test_id("line");
        controls = Some((width, icon_width, at, pressed));
    });
    app.flush();
    let (width, icon_width, at, pressed) = controls.unwrap();
    let item = app.find("item").unwrap();
    let line = app.find("line").unwrap();
    let old = app.bounds(item).unwrap();
    assert_eq!(old.width, 21.25);
    assert_eq!(app.text_geometry(line).unwrap().object_rect(3), Some(old));
    app.update(|cx| {
        at.set(cx, 10);
        width.set(cx, 67.);
        icon_width.set(cx, 34.5);
    });
    assert_eq!(app.find("item"), Some(item));
    let bounds = app.bounds(item).unwrap();
    assert_eq!(bounds.width, 34.5);
    assert!(bounds.y > old.y);
    assert_eq!(
        app.text_geometry(line).unwrap().object_rect(10),
        Some(bounds)
    );
    let position = bounds.center();
    assert_eq!(app.hit_test(position), Some(item));
    app.event(Event::PointerDown {
        position,
        button: Button::Primary,
        modifiers: Modifiers::default(),
    });
    app.event(Event::PointerUp {
        position,
        button: Button::Primary,
        modifiers: Modifiers::default(),
    });
    assert!(app.peek(|rx| pressed.get(rx)));
    app.update(|cx| width.set(cx, 25.));
    assert!(!app.geometry(item).unwrap().arranged);
    assert_ne!(app.hit_test(position), Some(item));
    app.update(|cx| width.set(cx, 150.));
    assert_eq!(app.bounds(item).unwrap().width, 34.5);
}

#[test]
fn resizing_a_long_unwrapped_label_repositions_existing_runs() {
    use std::{cell::Cell, rc::Rc};
    struct Probe(Rc<Cell<usize>>);
    impl TextSystem for Probe {
        fn measure(&self, text: &str, font: &Font) -> TextMetrics {
            self.0.set(self.0.get() + text.len());
            TestFonts.measure(text, font)
        }
    }
    let calls = Rc::new(Cell::new(0));
    let mut width = None;
    let mut app = App::with_text_system(Probe(calls.clone()), |ui| {
        let constraint = ui.state(100.);
        width = Some(constraint);
        ui.text("אב abc ".repeat(300))
            .text_align(TextAlign::Right)
            .width(constraint)
            .test_id("log");
    });
    app.flush();
    let id = app.find("log").unwrap();
    let first = app.text_geometry(id).unwrap().layout;
    assert!(first.truncated);
    calls.set(0);
    app.update(|cx| width.unwrap().set(cx, first.size.width + 31.));
    let second = app.text_geometry(id).unwrap().layout;
    assert!(!second.truncated);
    assert_eq!(second.lines[0].left, 31.);
    assert_eq!(second.lines[0].runs[0].left, 31.);
    assert_eq!(first.lines[0].runs[0].left, 0.);
    assert_eq!(calls.get(), 0);
}

#[test]
fn replacement_ranges_survive_wrapping_bidi_and_elision_in_source_offsets() {
    let mention = format!("[名字](id-{})", "123456789".repeat(70));
    let text = format!("x{mention}a\nשלום {mention}!");
    let object = InlineObject::new(Size::new(40., 16.));
    let ranges: Vec<_> = text
        .match_indices(&mention)
        .map(|(at, s)| at..at + s.len())
        .collect();
    let mut spans: Vec<_> = ranges
        .iter()
        .map(|r| TextSpan::replacement(r.clone(), object))
        .collect();
    let tail = text.len() - 1;
    spans.push(TextSpan {
        range: tail..text.len(),
        style: TextStyle {
            color: Some(Color::RED),
            ..Default::default()
        },
    });
    let font = Font::default();
    let layout = TextLayout::styled(
        &TestFonts,
        &text,
        &font,
        40.,
        TextOptions {
            wrap: true,
            ..Default::default()
        },
        &spans,
    );
    for range in &ranges {
        let r = layout.object_rect(range.start).unwrap();
        assert_eq!(r.width, 40.);
        assert_eq!(layout.character_at(r.center()), Some(range.start));
        let l = layout.line_at(range.start).unwrap();
        assert_eq!(&*l.text, mention);
        assert_eq!(l.range, *range);
        assert_eq!(l.metrics.carets.len(), 2);
        assert_eq!(l.metrics.carets[1].0, range.len());
        let partial = range.start + 1..range.start + 4;
        assert_eq!(layout.selection(partial).next().unwrap().width, r.width);
        assert_eq!(
            layout.selection(range.clone()).next().unwrap().width,
            r.width
        );
    }
    let rtl = layout.line_at(ranges[1].start).unwrap();
    assert!(rtl.rtl);
    assert!(rtl.x(rtl.range.start) > rtl.x(rtl.range.end));
    let last = layout.line_at(tail).unwrap();
    assert_eq!(last.runs.last().unwrap().style.color, Some(Color::RED));
    let elided = TextLayout::styled(
        &TestFonts,
        &text,
        &font,
        36.,
        TextOptions {
            ellipsis: true,
            max_lines: 1,
            ..Default::default()
        },
        &spans,
    );
    assert!(elided.truncated);
    assert_eq!(elided.lines[0].range, 0..1);
    assert!(elided.object_rect(1).is_none());
}
