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
                    hit.set(cx, info.text_hit);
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
    assert_eq!(app.peek(|rx| hit.get(rx).unwrap().offset), 4);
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
