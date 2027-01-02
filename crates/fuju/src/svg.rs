use crate::Image;
pub use resvg::usvg;
use std::sync::{Arc, LazyLock};
use usvg::{fontdb, roxmltree};

pub fn system_fonts() -> Arc<fontdb::Database> {
    static SYSTEM: LazyLock<Arc<fontdb::Database>> = LazyLock::new(|| {
        let mut db = fontdb::Database::new();
        #[cfg(target_os = "android")]
        for dir in ["/system/fonts", "/product/fonts", "/system_ext/fonts"] {
            db.load_fonts_dir(dir);
        }
        #[cfg(not(target_os = "android"))]
        db.load_system_fonts();
        Arc::new(db)
    });
    SYSTEM.clone()
}

pub fn parse(
    bytes: &[u8],
    fonts: impl FnOnce() -> Arc<fontdb::Database> + Send,
) -> Result<usvg::Tree, String> {
    const MAX_NESTED_SVGS: u8 = 16;
    let fonts = LazyLock::new(fonts);
    document(bytes, &|| Arc::clone(&fonts), MAX_NESTED_SVGS)
}

fn document(
    bytes: &[u8],
    fonts: &(dyn Fn() -> Arc<fontdb::Database> + Sync),
    remaining_depth: u8,
) -> Result<usvg::Tree, String> {
    let xml = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    let doc = roxmltree::Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;
    let raster = usvg::ImageHrefResolver::default_data_resolver();
    let mut options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _| None),
            resolve_data: Box::new(move |mime, data, options| {
                let xml = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&data);
                if mime == "image/svg+xml"
                    || (mime == "text/plain" && xml.trim_ascii_start().starts_with(b"<"))
                {
                    let depth = remaining_depth.checked_sub(1)?;
                    return document(&data, fonts, depth).ok().map(usvg::ImageKind::SVG);
                }
                raster(mime, data, options)
            }),
        },
        ..Default::default()
    };
    if doc.descendants().any(|node| node.has_tag_name("text")) {
        options.fontdb = fonts();
        let db = &options.fontdb;
        options.font_family = sans(db)
            .and_then(|id| db.face(id))
            .and_then(|face| face.families.first().map(|(name, _)| name.clone()))
            .unwrap_or_else(|| "sans-serif".to_owned());
        let select = usvg::FontResolver::default_font_selector();
        options.font_resolver.select_font = Box::new(move |font, db| {
            select(font, db)
                .or_else(|| sans(db))
                .or_else(|| db.faces().next().map(|face| face.id))
        });
        #[cfg(all(target_vendor = "apple", feature = "native"))]
        {
            options.font_resolver.select_fallback = crate::apple::svg::fallback(&doc);
        }
    }
    usvg::Tree::from_xmltree(&doc, &options).map_err(|e| e.to_string())
}

fn sans(db: &fontdb::Database) -> Option<fontdb::ID> {
    db.query(&fontdb::Query {
        families: &[fontdb::Family::SansSerif],
        ..Default::default()
    })
}

impl Image {
    pub fn svg(bytes: &[u8], scale: f32) -> Result<Self, String> {
        let tree = parse(bytes, system_fonts)?;
        let w = (tree.size().width() * scale).ceil() as u32;
        let h = (tree.size().height() * scale).ceil() as u32;
        rasterize(&tree, w, h, tiny_skia::Transform::from_scale(scale, scale))
    }
}

pub fn render(tree: &usvg::Tree, width: u32, height: u32) -> Result<Image, String> {
    let transform = tiny_skia::Transform::from_scale(
        width as f32 / tree.size().width(),
        height as f32 / tree.size().height(),
    );
    rasterize(tree, width, height, transform)
}

fn rasterize(
    tree: &usvg::Tree,
    width: u32,
    height: u32,
    transform: tiny_skia::Transform,
) -> Result<Image, String> {
    if u64::from(width) * u64::from(height) > 67_108_864 {
        return Err("SVG too large".into());
    }
    let mut pixmap = tiny_skia::Pixmap::new(width, height).ok_or("Invalid SVG size")?;
    resvg::render(tree, transform, &mut pixmap.as_mut());
    let mut pixels = pixmap.take();
    for rgba in pixels.as_chunks_mut::<4>().0 {
        let a = u32::from(rgba[3]);
        if a > 0 && a < 255 {
            for channel in &mut rgba[..3] {
                *channel = ((u32::from(*channel) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Image::rgba(width, height, pixels)
}
