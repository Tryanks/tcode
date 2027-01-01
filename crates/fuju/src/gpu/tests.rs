use super::*;
use crate::{Affine, Color, Draw, Font, Image, NodeId, Paint, Path, Point, Rect, Verb};
#[test]
fn upload_paths_draw_and_rebind_arrays_that_grow() {
    // A software Vulkan adapter is sufficient. No window is required.
    let instance = Instance::new(InstanceDescriptor::new_without_display_handle());
    let adapter =
        pollster::block_on(instance.request_adapter(&RequestAdapterOptions::default())).unwrap();
    let (device, queue) = pollster::block_on(adapter.request_device(&DeviceDescriptor {
        required_limits: required_limits(&adapter, supports_storage(&adapter)),
        ..Default::default()
    }))
    .unwrap();
    let size = Size::new(64., 64.);
    let format = TextureFormat::Rgba8Unorm;
    let view = device
        .create_texture(&TextureDescriptor {
            label: None,
            size: Extent3d {
                width: 80,
                height: 80,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&TextureViewDescriptor::default());
    let r = Rect::new(8.125, 4.625, 22., 38.);
    let draw = |paint| Draw {
        node: NodeId::default(),
        origin: Point::ZERO,
        transform: Affine::translate(0.5, 0.375),
        clip: r,
        clips: Default::default(),
        opacity: 0.9,
        paint,
    };
    let mut scene = Scene::default();
    let shape = draw(Paint::Quad {
        rect: r,
        color: Color::WHITE,
        radius: 3.,
        border_color: Color::BLACK,
        border: 1.,
    });
    scene.items.push(shape.clone());
    let img = Image::rgba(2, 2, vec![255; 16]).unwrap();
    scene.items.push(draw(Paint::Image {
        rect: r,
        image: img,
        radius: 0.,
    }));
    scene.items.push(draw(Paint::Shadow {
        rect: r,
        radius: 5.,
        blur: 2.,
        color: Color::BLACK,
    }));
    scene.items.push(draw(Paint::Path {
        path: Path {
            verbs: vec![
                Verb::Move(Point::ZERO),
                Verb::Line(Point::new(2., 10.)),
                Verb::Line(Point::new(11., 10.)),
                Verb::Close,
            ],
        },
        stroke: 0.,
        color: Color::WHITE,
    }));
    let mut contour = crate::Path::new();
    contour.rounded_rect(r, crate::Corners::all(3.));
    let brush = crate::LinearGradient::new(135., Color::BLACK, Color::WHITE).brush(r);
    let mut gradient = draw(Paint::Vector(
        crate::Vector::fill(contour, brush, crate::FillRule::NonZero).into(),
    ));
    gradient.clips = vec![crate::ClipShape {
        fade: 1.5,
        bounds: r,
        corners: crate::Corners::all(4.),
        transform: Affine::rotate(0.175),
    }]
    .into();
    scene.items.push(gradient);
    scene.items.push(draw(Paint::Text {
        text: "abc".into(),
        origin: Point::new(0., 18.),
        font: Font::default(),
        width: 20.,
        color: Color::BLACK,
    }));
    let mut large = Scene::default();
    large.items.resize(512, shape.clone());
    large.items.push(draw(Paint::Image {
        rect: r,
        image: Image::rgba(1, 1, vec![255; 4]).unwrap(),
        radius: 0.,
    }));
    large.items.push(shape);
    // The quad array crosses a texel row. A final separate batch exercises
    // non-zero first_instance after a change of pipeline.
    for storage in [true, false] {
        if storage && !supports_storage(&adapter) {
            continue;
        }
        let mut painter = Painter::new(
            device.clone(),
            queue.clone(),
            format,
            storage,
            Default::default(),
        )
        .unwrap();
        // The staging stride is larger than an image row at this width.
        let image = painter
            .pixels(&scene, Size::new(61., 43.), 1.25, format)
            .unwrap();
        assert_eq!(
            (image.width, image.height, image.pixels.len()),
            (76, 54, 76 * 54 * 4)
        );
        for next in [&scene, &scene, &large, &scene] {
            painter.paint(next, size, 1.25, &view).unwrap();
            if std::ptr::eq(next, &large) {
                assert_eq!(painter.instances.batches.last().unwrap().start, 512);
            } else {
                assert!(!painter.instances.masks.is_empty());
                assert!(painter.textures.atlas.uploads.is_empty());
            }
        }
        // One RGBA bitmap for this line would exceed the raster budget.
        // Moving deep into the line must still emit only nearby glyphs.
        let mut log = Scene::default();
        log.items.push(draw(Paint::Text {
            text: "W".repeat(9000).into(),
            origin: Point::new(-8192.25, 38.5),
            font: Font {
                size: 36.,
                ..Font::default()
            },
            width: 300_000.,
            color: Color::WHITE,
        }));
        for new in [true, false] {
            painter.paint(&log, size, 1.25, &view).unwrap();
            assert!((1..64).contains(&painter.instances.masks.len()));
            assert_eq!(!painter.textures.atlas.uploads.is_empty(), new);
        }
    }
    device.poll(PollType::wait_indefinitely()).unwrap();
}
