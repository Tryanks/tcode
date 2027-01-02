use fuju::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

struct Dial(Rc<Cell<u32>>);
impl Element for Dial {
    fn paint(&self, c: &mut Canvas) {
        self.0.set(self.0.get() + 1);
        c.with_transform(Affine::translate(4., 3.), |c| {
            c.with_rounded_clip(Rect::new(0., 0., 25., 19.), Corners::all(4.), |c| {
                c.with_opacity(0.25, |c| c.fill(c.size.into(), Color::BLACK, 0.));
            })
        });
        c.fill(Rect::new(18., 19., 1., 2.), Color::WHITE, 0.);
    }
}

#[test]
fn retained_canvas_replays_clips_in_the_new_window_position() {
    let runs = Rc::new(Cell::new(0));
    let mut transform = None;
    let rotation = Affine::rotate(0.35);
    let mut app = App::new(|ui| {
        let matrix = ui.state(Affine::translate(62., 15.) * rotation);
        transform = Some(matrix);
        ui.row(|ui| {
            ui.element(Dial(runs.clone()))
                .size(40., 40.)
                .test_id("dial");
        })
        .size(40., 40.)
        .transform(matrix)
        .corners(Corners::new(15., 1., 0., 4.))
        .clip();
    });
    let scene = app.scene();
    let id = app.find("dial").unwrap();
    let [first, second] = scene.items.as_slice() else {
        panic!("two operations")
    };
    assert_eq!((first.clips.len(), second.clips.len()), (2, 1));
    assert_eq!(first.opacity, 0.25);
    assert_eq!(second.opacity, 1.);
    assert_eq!(first.transform, first.clips[1].transform);
    assert_eq!(second.transform, first.clips[0].transform);
    let inside = second.transform.point(Point::new(15., 16.));
    let corner = second.transform.point(Point::new(1., 1.));
    assert!(second.clip.contains(corner));
    assert_ne!(app.hit_test(corner), Some(id));
    assert_eq!(app.hit_test(inside), Some(id));
    app.update(|cx| {
        transform
            .unwrap()
            .set(cx, Affine::translate(162., 15.) * rotation)
    });
    let moved = app.scene();
    assert_eq!(runs.get(), 1);
    assert_ne!(app.hit_test(inside), Some(id));
    assert_eq!(app.hit_test(inside + Point::new(100., 0.)), Some(id));
    assert_eq!(
        moved.items[0].clips[1].transform.tx,
        first.clips[1].transform.tx + 100.
    );
}

#[test]
fn fitted_crop_and_stacked_shadows_survive_the_node_cache() {
    let image = Image::rgba(80, 30, vec![255; 80 * 30 * 4]).unwrap();
    let mut app = App::new(|ui| {
        let shadow = BoxShadow {
            color: Color::BLACK,
            spread: 1.,
            ..Default::default()
        };
        ui.image(image)
            .size(40., 40.)
            .borders(Edges::new(2., 0., 1., 0.), Color::BLACK)
            .corners(Corners::new(4., 0., 2., 1.))
            .shadows(vec![
                shadow,
                BoxShadow {
                    inset: true,
                    ..shadow
                },
            ])
            .image_options(ImageOptions {
                fit: ImageFit::Cover,
                source: Some(Rect::new(10., 5., 60., 20.)),
                align: Point::new(1., 0.),
                nearest: true,
                ..Default::default()
            });
    });
    let scene = app.scene();
    let [bottom, panel, photo, top] = scene.items.as_slice() else {
        panic!("box layers")
    };
    assert!(matches!(bottom.paint, Paint::BoxShadow { shadow, .. } if !shadow.inset));
    assert!(matches!(top.paint, Paint::BoxShadow { shadow, .. } if shadow.inset));
    assert!(matches!(panel.paint, Paint::Panel { borders, .. } if borders.right == 1.));
    assert!(
        matches!(photo.paint, Paint::ImageRegion { source, nearest: true, .. }
        if source == Rect::new(50., 5., 20., 20.))
    );
}

#[test]
fn a_gradient_follows_the_resized_box_while_strokes_keep_local_coordinates() {
    let mut size = None;
    let mut app = App::new(|ui| {
        let width = ui.state(90.5);
        size = Some(width);
        ui.canvas(|c| {
            let mut path = Path::new();
            path.arc(Point::new(12., 12.), 8., 0., std::f32::consts::PI);
            c.stroke_path(
                path,
                Color::WHITE,
                Stroke {
                    width: 2.,
                    join: LineJoin::Round,
                    cap: LineCap::Round,
                    dash: vec![4., 2., 1.],
                    ..Stroke::default()
                },
            );
        })
        .width(width)
        .height(40.)
        .gradient(LinearGradient::new(90., Color::WHITE, Color::BLACK));
    });
    for w in [90.5, 148.25] {
        app.update(|cx| size.unwrap().set(cx, w));
        let scene = app.scene();
        let (Paint::Vector(bg), Paint::Vector(arc)) =
            (&scene.items[0].paint, &scene.items[1].paint)
        else {
            panic!("background precedes canvas")
        };
        let Brush::Linear { start, end, .. } = bg.brush() else {
            panic!("gradient")
        };
        assert!((start.x).abs() < 0.001 && (end.x - w).abs() < 0.001);
        assert_eq!(arc.stroke_style().unwrap().dash, [4., 2., 1., 4., 2., 1.]);
        let (bounds, image) = arc.rasterize(1.5).unwrap();
        assert!(bounds.contains(Point::new(12., 21.)));
        assert!(image.is_valid() && bounds.width < 30.);
    }
}

#[test]
fn a_secondary_capture_crops_local_clips_without_consuming_the_pending_frame() {
    let runs = Rc::new(Cell::new(0));
    let mut app = App::new(|ui| {
        ui.element(Dial(runs.clone()))
            .size(40., 40.)
            .position(Point::new(20., 30.));
    });
    let full = app.snapshot();
    let crop = app.snapshot().crop(Rect::new(25.5, 34., 13.5, 12.));
    assert!(app.needs_frame());
    assert_eq!(crop.items[0].origin, Point::new(-1.5, -1.));
    assert_eq!(crop.items[0].clip, Rect::new(0., 0., 13.5, 12.));
    assert_eq!(crop.items[0].clips[0].transform, crop.items[0].transform);
    assert_eq!(full.items[0].origin, Point::new(24., 33.));
    assert_eq!(app.scene().items, full.items);
    assert!(!app.needs_frame());
    let _ = app.snapshot();
    assert!(!app.needs_frame());
    assert_eq!(runs.get(), 1);
}

#[test]
fn component_defaults_cannot_overwrite_later_application_properties() {
    let mut handles = None;
    let mut app = App::new(|ui| {
        let base = ui.state(20.);
        let family = ui.state(Font {
            family: "First".into(),
            weight: 660,
            ..Font::default()
        });
        let fields = ui.state(FieldOptions::default());
        let style = ui.state(TextOptions::default());
        let value = ui.state("abc".to_owned());
        ui.column(|ui| {
            ui.text_field(value)
                .width(base)
                .width(115.)
                .name(bind(move |rx| format!("inner {}", base.get(rx))))
                .name("Outer")
                .font_size(18.)
                .field_options(fields)
                .read_only(true)
                .text_options(style)
                .text_align(TextAlign::Center)
                .line_height(33.)
                .test_id("subject");
        })
        .font(family);
        handles = Some((base, family, fields, style));
    });
    app.scene();
    let (base, family, fields, style) = handles.unwrap();
    let id = app.find("subject").unwrap();
    app.update(|cx| base.set(cx, 204.));
    assert_eq!(app.bounds(id).unwrap().width, 115.);
    assert!(
        app.semantics()
            .iter()
            .any(|n| n.id == id && n.name == "Outer")
    );
    assert!(!app.needs_frame());
    app.update(|cx| {
        family.update(cx, |f| f.family = "Second".into());
        fields.update(cx, |f| f.purpose = InputPurpose::Email);
        style.update(cx, |s| s.wrap = true);
    });
    let field = app.field(id).unwrap();
    assert!(field.options.read_only);
    assert_eq!(field.options.purpose, InputPurpose::Email);
    assert_eq!(field.line_height, 33.);
    assert_eq!(field.align, TextAlign::Center);
    assert_eq!(field.font.family.as_ref(), "Second");
    assert_eq!(field.font.weight, 660);
    assert_eq!(field.font.size, 18.);
}

#[test]
fn a_fade_and_transform_reuse_local_paint_and_tint_keeps_text_measurements() {
    struct Metrics(Rc<Cell<usize>>);
    impl TextSystem for Metrics {
        fn measure(&self, text: &str, font: &Font) -> fuju::TextMetrics {
            self.0.set(self.0.get() + 1);
            fuju::TestFonts.measure(text, font)
        }
    }
    let measures = Rc::new(Cell::new(0));
    let paints = Rc::new(Cell::new(0));
    let mut signals = None;
    let mut app = App::with_text_system(Metrics(measures.clone()), |ui| {
        let progress = ui.state(1.);
        let ink = ui.state(Color::BLACK);
        ui.element(Dial(paints.clone()))
            .size(42., 38.)
            .opacity(progress)
            .transform(progress.select(|p| Affine::translate(12.75 * p, 4.)));
        ui.column(|ui| {
            ui.text("Slide");
        })
        .color(ink);
        signals = Some((progress, ink));
    });
    app.scene();
    let first = measures.get();
    let (progress, ink) = signals.unwrap();
    app.update(|cx| {
        progress.set(cx, 0.5);
        ink.set(cx, Color::WHITE);
    });
    let scene = app.scene();
    assert_eq!(scene.items[1].opacity, 0.5);
    assert_eq!(scene.items[1].transform.tx, 6.375);
    assert!(scene.items.iter().any(|i| matches!(
        &i.paint,
        Paint::Text {
            color: Color::WHITE,
            ..
        }
    )));
    assert_eq!(paints.get(), 1);
    assert_eq!(measures.get(), first);
}

#[test]
fn repeated_canvas_runs_share_width_until_shaping_inputs_or_fonts_change() {
    struct Fonts(Rc<Cell<u32>>, f32);
    impl TextSystem for Fonts {
        fn measure(&self, text: &str, font: &Font) -> fuju::TextMetrics {
            let mut m = fuju::TestFonts.measure(text, font);
            if text == "log" {
                self.0.set(self.0.get() + 1);
                m.width = font.size + self.1;
            }
            m
        }
    }
    let count = Rc::new(Cell::new(0));
    let mut app = App::with_text_system(Fonts(count.clone(), 0.), |ui| {
        ui.canvas(|c| {
            for i in 0..20 {
                let font = Font {
                    size: if i % 2 == 0 { 12. } else { 16. },
                    ..Font::default()
                };
                c.text(
                    Point::new(0., (i * 20 + 15) as f32),
                    "log",
                    font,
                    Color::WHITE,
                );
            }
        })
        .fill();
    });
    let widths = |app: &mut App| {
        app.scene()
            .items
            .into_iter()
            .filter_map(|i| match i.paint {
                Paint::Text { width, .. } => Some(width),
                _ => None,
            })
            .take(2)
            .collect::<Vec<_>>()
    };
    assert_eq!(widths(&mut app), [12., 16.]);
    app.resize(Size::new(300., 480.), 1.);
    assert_eq!(widths(&mut app), [12., 16.]);
    assert_eq!(count.get(), 2);
    app.set_text_system(Fonts(count.clone(), 3.));
    assert_eq!(widths(&mut app), [15., 19.]);
    assert_eq!(count.get(), 4);
}

#[test]
fn a_local_paint_change_wakes_the_window_without_repeating_placement() {
    let placements = Rc::new(Cell::new(0));
    let mut app = App::new(|_| {});
    let color = app.mount(|ui| {
        let color = ui.state(Color::BLACK);
        ui.column(|_| {}).size(20., 20.).background(color);
        let count = placements.clone();
        ui.column(|_| {})
            .size(20., 20.)
            .place(move |_| count.set(count.get() + 1));
        color
    });
    app.scene();
    let first = placements.get();
    assert!(first > 0);
    app.update(|cx| color.set(cx, Color::WHITE));
    assert!(app.needs_frame());
    let mut snapshot = fuju::Scene::default();
    app.paint_snapshot(&mut snapshot);
    assert!(matches!(
        snapshot.items[0].paint,
        Paint::Quad {
            color: Color::WHITE,
            ..
        }
    ));
    assert!(app.needs_frame());
    let scene = app.scene();
    assert_eq!(scene.items, snapshot.items);
    assert!(!app.needs_frame());
    assert_eq!(placements.get(), first);
}

#[test]
fn only_the_painted_caret_blinks_and_every_edit_starts_it_lit() {
    use std::time::Duration;
    const HALF: Duration = Duration::from_millis(500);
    let placements = Rc::new(Cell::new(0));
    let mut app = App::new(|_| {});
    let id = app.mount(|ui| {
        let count = placements.clone();
        ui.column(|_| {})
            .size(10., 10.)
            .place(move |_| count.set(count.get() + 1));
        let text = ui.state("hello".to_string());
        ui.text_field(text).size(220., 30.).id()
    });
    app.focus(Some(id));
    app.advance(Duration::ZERO);
    let lit = app.scene();
    let caret = app.caret().unwrap();
    let paints_caret = |scene: &fuju::Scene| {
        scene.items.iter().any(|item| {
            item.node == id
                && matches!(item.paint, Paint::Quad {rect, ..} if item.transform.bounds(rect) == caret)
        })
    };
    assert!(paints_caret(&lit));
    assert_eq!(app.next_wake(), None);
    app.set_caret_blink(Some(HALF));
    let first = placements.get();
    app.scene();
    assert_eq!(app.next_wake(), Some(HALF));
    app.advance(HALF / 2);
    assert_eq!(app.next_wake(), Some(HALF / 2));
    app.advance(HALF / 2);
    assert!(app.needs_frame());
    let dim = app.scene();
    assert!(!paints_caret(&dim));
    assert_eq!(dim.items.len() + 1, lit.items.len());
    assert_eq!(app.caret(), Some(caret));
    assert_eq!(app.text_rects(id, 0..0), [caret]);
    assert_eq!(app.next_wake(), Some(HALF));
    app.advance(HALF);
    assert_eq!(app.scene().items, lit.items);
    assert_eq!(placements.get(), first);
    app.advance(HALF);
    app.apply_edit(id, TextEdit::Select(TextSelection::caret(2)));
    assert_eq!(app.scene().items.len(), lit.items.len());
    app.advance(HALF);
    app.apply_edit(
        id,
        TextEdit::Replace {
            range: None,
            text: "A".into(),
        },
    );
    assert_eq!(app.scene().items.len(), lit.items.len());
    app.advance(HALF);
    app.apply_edit(
        id,
        TextEdit::Mark {
            range: None,
            text: "ni".into(),
            selection: None,
        },
    );
    app.scene();
    assert_eq!(app.next_wake(), None);
    app.apply_edit(id, TextEdit::Cancel);
    assert_eq!(app.scene().items.len(), lit.items.len());
    assert_eq!(app.next_wake(), Some(HALF));
    app.advance(HALF);
    app.set_caret_blink(None);
    assert_eq!(app.scene().items.len(), lit.items.len());
    assert_eq!(app.next_wake(), None);
}

#[test]
fn a_caret_only_wakes_an_active_window_in_sight_and_ready_to_type() {
    use std::time::Duration;
    const HALF: Duration = Duration::from_millis(500);
    let mut app = App::new(|_| {});
    let (read_only, visible, port) = app.mount(|ui| {
        let read_only = ui.state(false);
        let visible = ui.state(true);
        let port = ui
            .scroll(|ui| {
                let text = ui.state("visible".to_string());
                ui.text_field(text)
                    .size(140., 24.)
                    .read_only(read_only)
                    .visible(visible)
                    .test_id("edit");
                ui.column(|_| {}).size(140., 400.);
            })
            .size(160., 66.)
            .id();
        (read_only, visible, port)
    });
    app.advance(Duration::ZERO);
    app.set_caret_blink(Some(HALF));
    let idle = |app: &mut App| {
        app.scene();
        assert_eq!(app.next_wake(), None);
    };
    idle(&mut app);
    let id = app.find("edit").unwrap();
    app.focus(Some(id));
    let lit = app.scene();
    assert_eq!(app.next_wake(), Some(HALF));
    for blocked in [
        |w: &mut WindowInfo, v: bool| w.focused = !v,
        |w: &mut WindowInfo, v: bool| w.occluded = v,
        |w: &mut WindowInfo, v: bool| w.suspended = v,
    ] {
        app.advance(HALF);
        app.scene();
        app.update_window(|w| blocked(w, true));
        idle(&mut app);
        app.update_window(|w| blocked(w, false));
        assert_eq!(app.scene().items, lit.items);
        assert_eq!(app.next_wake(), Some(HALF));
    }
    app.apply_edit(id, TextEdit::SelectAll);
    idle(&mut app);
    app.apply_edit(id, TextEdit::Select(TextSelection::caret(0)));
    app.scroll_to(port, Point::new(0., 130.));
    idle(&mut app);
    app.scroll_to(port, Point::ZERO);
    app.scene();
    assert_eq!(app.next_wake(), Some(HALF));
    app.update(|cx| read_only.set(cx, true));
    idle(&mut app);
    app.update(|cx| read_only.set(cx, false));
    app.scene();
    assert_eq!(app.next_wake(), Some(HALF));
    app.update(|cx| visible.set(cx, false));
    idle(&mut app);
}
