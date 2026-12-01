//! Pictures Tcode rasterizes itself from SVG: how large one is drawn and how
//! many drawn ones are kept, for Mermaid diagrams and for the SVG of an HTML
//! visual alike. `markdown::mermaid` says why they are rasterized here and
//! not by GPUI's `img`.

use std::{collections::VecDeque, rc::Rc, sync::Arc};

use gpui::{App, ImageSource, Pixels, RenderImage, Size, SvgRenderer};

/// The most pixels a picture is rasterized with, so a huge one does not
/// take hundreds of megabytes; it is shown far smaller than that anyway.
pub(crate) const MAX_PIXELS: f32 = 16_000_000.;

/// The scale a picture of `natural` size is rasterized at when it is shown
/// at up to `shown` times that size: twice what it is shown at, as GPUI
/// rasterizes SVG, and within [`MAX_PIXELS`].
pub(crate) fn scale(natural: Size<f32>, shown: f32) -> f32 {
    if natural.width <= 0. || natural.height <= 0. {
        return gpui::SMOOTH_SVG_SCALE_FACTOR;
    }
    let mut scale = gpui::SMOOTH_SVG_SCALE_FACTOR * shown;
    let pixels = natural.width * natural.height * scale * scale;
    if pixels > MAX_PIXELS {
        scale *= (MAX_PIXELS / pixels).sqrt();
    }
    scale
}

/// `svg` drawn at `scale`, and the size it is shown at.
pub(crate) fn rasterize(
    svg: &[u8],
    scale: f32,
    renderer: &SvgRenderer,
) -> Result<(Arc<RenderImage>, Size<Pixels>), String> {
    #[cfg(target_os = "android")]
    {
        let _ = renderer;
        android::rasterize_svg(svg, scale)
    }

    #[cfg(not(target_os = "android"))]
    {
        let image = renderer
            .render_single_frame(svg, scale / gpui::SMOOTH_SVG_SCALE_FACTOR)
            .map_err(|error| error.to_string())?;
        let device = image.size(0);
        let shown = gpui::size(
            gpui::px(device.width.0 as f32 / scale),
            gpui::px(device.height.0 as f32 / scale),
        );
        Ok((image, shown))
    }
}

/// SVG rasterized with a font database read from Android's font directories.
///
/// GPUI's `SvgRenderer` takes its fonts from fontdb's `load_system_fonts()`,
/// which loads nothing on Android (fontdb 0.24), so every `<text>` of a
/// Mermaid diagram or an inline SVG was dropped there. Remove this once
/// fontdb reads Android's fonts.
#[cfg(target_os = "android")]
pub(crate) mod android {
    use std::path::Path;
    use std::sync::{Arc, LazyLock};

    use gpui::{Pixels, RenderImage, Size};
    use resvg::usvg::{self, fontdb};

    /// GPUI's `rasterize_tree` texture dimension cap.
    const MAX_SIZE: f32 = 8192.0;

    const FONT_DIRS: [&str; 3] = ["/system/fonts", "/product/fonts", "/system_ext/fonts"];

    pub(crate) fn rasterize_svg(
        svg: &[u8],
        scale: f32,
    ) -> Result<(Arc<RenderImage>, Size<Pixels>), String> {
        static OPTIONS: LazyLock<usvg::Options<'static>> = LazyLock::new(options);
        let tree = usvg::Tree::from_data(svg, &OPTIONS).map_err(|error| error.to_string())?;
        let svg_size = tree.size();
        let mut width = svg_size.width() * scale;
        let mut height = svg_size.height() * scale;
        let clamp = (MAX_SIZE / width).min(MAX_SIZE / height).min(1.0);
        width *= clamp;
        height *= clamp;

        let mut pixmap = resvg::tiny_skia::Pixmap::new(width as u32, height as u32)
            .ok_or_else(|| usvg::Error::InvalidSize.to_string())?;
        let transform = resvg::tiny_skia::Transform::from_scale(
            width / svg_size.width(),
            height / svg_size.height(),
        );
        resvg::render(&tree, transform, &mut pixmap.as_mut());

        let mut buffer =
            image::ImageBuffer::from_raw(pixmap.width(), pixmap.height(), pixmap.take())
                .ok_or_else(|| "SVG pixmap dimensions mismatched buffer length".to_owned())?;
        for pixel in buffer.as_chunks_mut::<4>().0 {
            gpui::swap_rgba_pa_to_bgra(pixel);
        }

        let image = RenderImage::new(vec![image::Frame::new(buffer)]);
        let device = image.size(0);
        let shown = gpui::size(
            gpui::px(device.width.0 as f32 / scale),
            gpui::px(device.height.0 as f32 / scale),
        );
        Ok((Arc::new(image), shown))
    }

    fn options() -> usvg::Options<'static> {
        let mut db = fontdb::Database::new();
        for dir in FONT_DIRS {
            db.load_fonts_dir(Path::new(dir));
        }
        db.load_font_data(crate::assets::DM_SANS.to_vec());
        db.load_font_data(crate::assets::LILEX_REGULAR.to_vec());
        set_generic_families(&mut db);

        let default_family = db
            .query(&fontdb::Query {
                families: &[fontdb::Family::SansSerif],
                ..Default::default()
            })
            .and_then(|id| db.face(id))
            .and_then(|face| face.families.first().map(|(name, _)| name.clone()))
            .unwrap_or_else(|| "sans-serif".to_owned());
        let default_font_selector = usvg::FontResolver::default_font_selector();
        // CSS keywords such as `system-ui` name no family fontdb knows.
        let select_font = Box::new(move |font: &usvg::Font, db: &mut Arc<fontdb::Database>| {
            default_font_selector(font, db).or_else(|| {
                db.query(&fontdb::Query {
                    families: &[fontdb::Family::SansSerif],
                    ..Default::default()
                })
                .or_else(|| db.faces().next().map(|face| face.id))
            })
        });
        usvg::Options {
            font_family: default_family,
            fontdb: Arc::new(db),
            font_resolver: usvg::FontResolver {
                select_font,
                select_fallback: usvg::FontResolver::default_fallback_selector(),
            },
            ..Default::default()
        }
    }

    /// fontdb names Microsoft's families for the generic ones, which Android
    /// does not have.
    fn set_generic_families(db: &mut fontdb::Database) {
        let first = |db: &fontdb::Database, names: &[&str]| {
            names.iter().find_map(|name| {
                db.query(&fontdb::Query {
                    families: &[fontdb::Family::Name(name)],
                    ..Default::default()
                })
                .map(|_| (*name).to_owned())
            })
        };
        let Some(sans) = first(db, &["Roboto", "Noto Sans", "Noto Sans CJK SC", "DM Sans"]) else {
            return;
        };
        let serif = first(db, &["Noto Serif", "Droid Serif"]).unwrap_or_else(|| sans.clone());
        let mono = first(
            db,
            &["Droid Sans Mono", "Roboto Mono", "Cutive Mono", "Lilex"],
        )
        .unwrap_or_else(|| sans.clone());
        db.set_serif_family(serif);
        db.set_monospace_family(mono);
        db.set_cursive_family(sans.clone());
        db.set_fantasy_family(sans.clone());
        db.set_sans_serif_family(sans);
    }
}

/// A rasterized picture.
#[derive(Clone)]
pub(crate) struct Picture(Rc<PictureData>);

struct PictureData {
    image: crate::store::images::Owned,
    size: Size<Pixels>,
}

impl Picture {
    pub(crate) fn new(image: Arc<RenderImage>, size: Size<Pixels>, cx: &mut App) -> Self {
        Self(Rc::new(PictureData {
            image: crate::store::images::Owned::new(image, cx),
            size,
        }))
    }

    pub(crate) fn size(&self) -> Size<Pixels> {
        self.0.size
    }

    pub(crate) fn source(&self) -> ImageSource {
        self.0.image.source()
    }

    pub(crate) fn bytes(&self) -> usize {
        let device = self.0.image.image().size(0);
        device.width.0.max(0) as usize * device.height.0.max(0) as usize * 4
    }
}

const RECENT_CAPACITY: usize = 32;
const RECENT_BYTES: usize = 64 * 1024 * 1024;

/// The most recent results of drawing pictures, for a document rebuilt or
/// opened again and for a theme switched back: the last
/// [`RECENT_CAPACITY`], within [`RECENT_BYTES`] of pixels.
pub(crate) struct Recent<K, V> {
    entries: VecDeque<(K, V)>,
    bytes: usize,
    weigh: fn(&V) -> usize,
}

impl<K: PartialEq, V: Clone> Recent<K, V> {
    /// `weigh` is the bytes of pixels a result holds.
    pub(crate) fn new(weigh: fn(&V) -> usize) -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
            weigh,
        }
    }

    pub(crate) fn get(&mut self, key: &K) -> Option<V> {
        let ix = self.entries.iter().position(|(entry, _)| entry == key)?;
        let entry = self.entries.remove(ix)?;
        let value = entry.1.clone();
        self.entries.push_back(entry);
        Some(value)
    }

    pub(crate) fn insert(&mut self, key: K, value: V) {
        if let Some(ix) = self.entries.iter().position(|(entry, _)| *entry == key)
            && let Some((_, old)) = self.entries.remove(ix)
        {
            self.bytes -= (self.weigh)(&old);
        }
        self.bytes += (self.weigh)(&value);
        self.entries.push_back((key, value));
        while self.entries.len() > 1
            && (self.entries.len() > RECENT_CAPACITY || self.bytes > RECENT_BYTES)
        {
            if let Some((_, old)) = self.entries.pop_front() {
                self.bytes -= (self.weigh)(&old);
            }
        }
    }
}
