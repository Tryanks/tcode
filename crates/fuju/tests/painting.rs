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
