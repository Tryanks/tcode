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
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        let _ = renderer;
        return mobile::rasterize_svg(svg, scale);
    }

    #[cfg(not(any(target_os = "ios", target_os = "android")))]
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

/// Mobile SVG rasterization with an explicit system font database.
///
/// `gpui-pre`'s `SvgRenderer` relies on `fontdb 0.23`'s `load_system_fonts()`,
/// which only supports Windows, macOS, and Linux: on iOS it falls into the
/// Linux branch (scanning `/usr/share/fonts`) and on Android it does nothing,
/// leaving `usvg` with zero fonts and silently dropping every `<text>` element
/// in Mermaid diagrams and inline SVGs.
#[cfg(any(
    target_os = "ios",
    target_os = "android",
    all(test, not(target_family = "wasm"))
))]
pub(crate) mod mobile {
    use std::path::PathBuf;
    use std::sync::Arc;

    use gpui::{Pixels, RenderImage, Size};
    use resvg::usvg::{self, fontdb};

    /// Matches GPUI's `rasterize_tree` texture dimension cap.
    const MAX_SIZE: f32 = 8192.0;

    #[cfg(any(target_os = "ios", target_os = "android"))]
    pub(crate) fn rasterize_svg(
        svg: &[u8],
        scale: f32,
    ) -> Result<(Arc<RenderImage>, Size<Pixels>), String> {
        use std::sync::LazyLock;

        static OPTIONS: LazyLock<usvg::Options<'static>> = LazyLock::new(|| {
            let db = build_fontdb(&system_font_dirs(), &bundled_fonts());
            build_options(db)
        });

        rasterize_with_options(svg, scale, &OPTIONS)
    }

    #[cfg(target_os = "ios")]
    fn system_font_dirs() -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(root) = std::env::var_os("SIMULATOR_RUNTIME_ROOT") {
            let root = PathBuf::from(root);
            dirs.push(root.join("System/Library/Fonts"));
            dirs.push(root.join("Library/Fonts"));
        }
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        dirs.push(PathBuf::from("/Library/Fonts"));
        if let Ok(entries) = std::fs::read_dir("/System/Library/AssetsV2") {
            for entry in entries.flatten() {
                if entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("com_apple_MobileAsset_Font")
                {
                    dirs.push(entry.path());
                }
            }
        }
        dirs
    }

    #[cfg(target_os = "android")]
    fn system_font_dirs() -> Vec<PathBuf> {
        vec![
            PathBuf::from("/system/fonts"),
            PathBuf::from("/product/fonts"),
            PathBuf::from("/system_ext/fonts"),
        ]
    }

    #[cfg(any(target_os = "ios", target_os = "android"))]
    fn bundled_fonts() -> Vec<&'static [u8]> {
        let mut fonts = Vec::new();
        #[cfg(not(any(target_vendor = "apple", target_os = "windows")))]
        fonts.push(crate::assets::DM_SANS);
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        fonts.push(crate::assets::LILEX_REGULAR);
        fonts
    }

    pub(super) fn build_fontdb(dirs: &[PathBuf], bundled: &[&[u8]]) -> Arc<fontdb::Database> {
        let mut db = fontdb::Database::new();
        for dir in dirs {
            db.load_fonts_dir(dir);
        }
        for bytes in bundled {
            db.load_font_data((*bytes).to_vec());
        }
        configure_generic_families(&mut db);
        Arc::new(db)
    }

    fn first_available(db: &fontdb::Database, candidates: &[&str]) -> Option<String> {
        candidates.iter().find_map(|name| {
            let query = fontdb::Query {
                families: &[fontdb::Family::Name(name)],
                ..Default::default()
            };
            db.query(&query).map(|_| (*name).to_owned())
        })
    }

    fn configure_generic_families(db: &mut fontdb::Database) {
        let sans_candidates: &[&str] = if cfg!(target_os = "ios") {
            &[
                "Helvetica Neue",
                "Helvetica",
                "PingFang SC",
                ".SFUI-Regular",
                "SF Pro",
                "Arial",
                "Lilex",
            ]
        } else if cfg!(target_os = "android") {
            &[
                "Roboto",
                "Noto Sans",
                "Noto Sans CJK SC",
                "DM Sans",
                "Droid Sans",
                "Lilex",
            ]
        } else {
            &[
                "DM Sans",
                "DejaVu Sans",
                "Liberation Sans",
                "Noto Sans",
                "Helvetica Neue",
                "Helvetica",
                "Arial",
                "Segoe UI",
                "Lilex",
            ]
        };

        let serif_candidates: &[&str] = if cfg!(target_os = "ios") {
            &["Times New Roman", "Georgia", "Songti SC"]
        } else if cfg!(target_os = "android") {
            &["Noto Serif", "Droid Serif"]
        } else {
            &[
                "Times New Roman",
                "DejaVu Serif",
                "Liberation Serif",
                "Georgia",
            ]
        };

        let mono_candidates: &[&str] = if cfg!(target_os = "ios") {
            &["Menlo", "Courier New", "Courier", "Lilex"]
        } else if cfg!(target_os = "android") {
            &["Droid Sans Mono", "Roboto Mono", "Cutive Mono", "Lilex"]
        } else {
            &[
                "Lilex",
                "DejaVu Sans Mono",
                "Menlo",
                "Consolas",
                "Courier New",
            ]
        };

        let any_family = || {
            db.faces()
                .find_map(|face| face.families.first().map(|(name, _)| name.clone()))
        };

        if let Some(sans) = first_available(db, sans_candidates).or_else(any_family) {
            db.set_sans_serif_family(sans.clone());
            let serif = first_available(db, serif_candidates).unwrap_or_else(|| sans.clone());
            db.set_serif_family(serif);
            let mono = first_available(db, mono_candidates).unwrap_or_else(|| sans.clone());
            db.set_monospace_family(mono);
            db.set_cursive_family(sans.clone());
            db.set_fantasy_family(sans);
        }
    }

    pub(super) fn build_options(fontdb: Arc<fontdb::Database>) -> usvg::Options<'static> {
        let default_font_selector = usvg::FontResolver::default_font_selector();
        let select_font = Box::new(move |font: &usvg::Font, db: &mut Arc<fontdb::Database>| {
            default_font_selector(font, db).or_else(|| {
                let sans_query = fontdb::Query {
                    families: &[fontdb::Family::SansSerif],
                    ..Default::default()
                };
                db.query(&sans_query)
                    .or_else(|| db.faces().next().map(|face| face.id))
            })
        });
        let default_family = fontdb
            .query(&fontdb::Query {
                families: &[fontdb::Family::SansSerif],
                ..Default::default()
            })
            .and_then(|id| fontdb.face(id))
            .and_then(|face| face.families.first().map(|(name, _)| name.clone()))
            .unwrap_or_else(|| "sans-serif".to_owned());

        usvg::Options {
            font_family: default_family,
            fontdb,
            font_resolver: usvg::FontResolver {
                select_font,
                select_fallback: usvg::FontResolver::default_fallback_selector(),
            },
            ..Default::default()
        }
    }

    pub(super) fn rasterize_with_options(
        svg: &[u8],
        scale: f32,
        options: &usvg::Options<'_>,
    ) -> Result<(Arc<RenderImage>, Size<Pixels>), String> {
        let tree = usvg::Tree::from_data(svg, options).map_err(|error| error.to_string())?;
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
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::mobile;
    use resvg::usvg::fontdb;
    use std::sync::Arc;

    const MERMAID_TEXT_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="60" viewBox="0 0 240 60">
  <text x="120" y="34" text-anchor="middle" font-family="Inter, ui-sans-serif, system-ui, -apple-system, sans-serif" font-size="16" fill="#0F172A">tcode_control 69%</text>
</svg>"##;

    const CJK_TEXT_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="60" viewBox="0 0 240 60">
  <text x="120" y="34" text-anchor="middle" font-family="'trebuchet ms', verdana, arial, sans-serif" font-size="16" fill="#e0dfdf">新建普通线程</text>
</svg>"##;

    fn visible_pixels(image: &gpui::RenderImage) -> usize {
        image
            .as_bytes(0)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] > 0)
            .count()
    }

    #[test]
    fn mobile_svg_rasterizer_draws_text_when_fontdb_is_populated() {
        let empty = mobile::build_options(Arc::new(fontdb::Database::new()));
        let (blank, _) =
            mobile::rasterize_with_options(MERMAID_TEXT_SVG.as_bytes(), 2.0, &empty).unwrap();
        assert_eq!(
            visible_pixels(&blank),
            0,
            "an empty fontdb drops SVG <text> nodes"
        );

        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let bundled = vec![crate::assets::LILEX_REGULAR];
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let bundled: Vec<&[u8]> = Vec::new();
        for bytes in &bundled {
            db.load_font_data((*bytes).to_vec());
        }
        let has_cjk = db.faces().any(|face| {
            face.families.iter().any(|(name, _)| {
                name.contains("CJK")
                    || name.contains("PingFang")
                    || name.contains("WenQuanYi")
                    || name.contains("YaHei")
                    || name.contains("Songti")
                    || name.contains("Heiti")
            })
        });
        let db = Arc::new(db);
        let populated = mobile::build_options(db);
        let (drawn, shown) =
            mobile::rasterize_with_options(MERMAID_TEXT_SVG.as_bytes(), 2.0, &populated).unwrap();
        assert!(
            visible_pixels(&drawn) > 0,
            "populated fontdb must render SVG <text> glyphs"
        );
        assert_eq!(shown.width, gpui::px(240.0));
        assert_eq!(shown.height, gpui::px(60.0));

        if has_cjk {
            let (cjk, _) =
                mobile::rasterize_with_options(CJK_TEXT_SVG.as_bytes(), 2.0, &populated).unwrap();
            assert!(
                visible_pixels(&cjk) > 0,
                "CJK glyphs must fall back to a loaded CJK face"
            );
        }

        if !bundled.is_empty() {
            let db = mobile::build_fontdb(&[], &bundled);
            let options = mobile::build_options(db);
            let (bundled_drawn, _) =
                mobile::rasterize_with_options(MERMAID_TEXT_SVG.as_bytes(), 2.0, &options).unwrap();
            assert!(
                visible_pixels(&bundled_drawn) > 0,
                "generic sans-serif fallback should draw text from bundled fonts alone"
            );
        }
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
