//! HarfRust shaping and system font discovery for Linux, Android and the headless server.
use super::*;
use crate::Rect;
use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, Weight, Wrap};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

type FaceId = cosmic_text::fontdb::ID;

/// Fallback spans are made before the shaper sees a run. Avoid a linear scan
/// of the installed fonts on every measurement, including for missing names.
#[derive(Default)]
struct Families(HashMap<(Arc<str>, u16, bool), Option<FaceId>>);

impl Families {
    fn lookup(&mut self, fs: &FontSystem, name: &Arc<str>, attrs: &Attrs<'_>) -> Option<FaceId> {
        if self.0.len() >= 512 {
            self.0.clear()
        }
        let key = (name.clone(), attrs.weight.0, attrs.style == Style::Italic);
        *self.0.entry(key).or_insert_with(|| {
            let explicit = [Family::Name(name)];
            let defaults = [
                Family::SansSerif,
                Family::Name("Arial"),
                Family::Name("Noto Sans"),
                Family::Name("DejaVu Sans"),
                Family::Name("Liberation Sans"),
                Family::Name("Roboto"),
            ];
            fs.db().query(&cosmic_text::fontdb::Query {
                families: if name.is_empty() {
                    &defaults
                } else {
                    &explicit
                },
                weight: attrs.weight,
                stretch: attrs.stretch,
                style: attrs.style,
            })
        })
    }
}

/// A clone shares the same font inventory, shaping cache and fallback choices.
#[derive(Clone)]
pub struct PortableFonts {
    pub(crate) system: Rc<RefCell<FontSystem>>,
    families: Rc<RefCell<Families>>,
}
impl Default for PortableFonts {
    fn default() -> Self {
        Self::with_faces(std::iter::empty())
    }
}
impl PortableFonts {
    /// Register application faces before building shaping and fallback caches.
    /// Font data is shared when several UI instances use the same face.
    pub fn with_faces<'a>(faces: impl IntoIterator<Item = &'a Typeface>) -> Self {
        let system = FontSystem::new_with_fonts(faces.into_iter().map(Typeface::source));
        #[cfg(target_os = "android")]
        let system = {
            // fontdb's Unix discovery excludes Android. Load the platform
            // families before cosmic-text builds its font indices.
            let (locale, mut db) = system.into_locale_and_db();
            for dir in [
                "/system/fonts",
                "/product/fonts",
                "/system_ext/fonts",
                "/vendor/fonts",
            ] {
                db.load_fonts_dir(dir);
            }
            db.set_sans_serif_family("Roboto");
            db.set_serif_family("Noto Serif");
            db.set_monospace_family("Droid Sans Mono");
            FontSystem::new_with_locale_and_db(locale, db)
        };
        Self::from_system(system)
    }
}
impl PortableFonts {
    #[cfg(feature = "remote-web")]
    pub(crate) fn for_page(locale: &str, faces: &[(Typeface, String)]) -> Self {
        let Some((primary, _)) = faces.first() else {
            return Self::default();
        };
        let mut fonts = cosmic_text::fontdb::Database::new();
        for (face, _) in faces {
            fonts.load_font_source(face.source());
        }
        fonts.set_sans_serif_family(primary.family());
        Self::from_system(FontSystem::new_with_locale_and_db(locale.to_owned(), fonts))
    }

    pub fn from_system(fonts: FontSystem) -> Self {
        Self {
            system: Rc::new(RefCell::new(fonts)),
            families: Rc::default(),
        }
    }
    /// Register fonts before the first layout and rasterization.
    pub fn add_font(&mut self, bytes: Vec<u8>) {
        self.families.borrow_mut().0.clear();
        self.system.borrow_mut().db_mut().load_font_data(bytes)
    }
    pub(crate) fn buffer(&self, text: &str, font: &Font, scale: f32) -> Option<Buffer> {
        let mut fs = self.system.borrow_mut();
        if fs.db().is_empty() {
            return None;
        }
        let size = (font.size * scale).max(0.1);
        let mut buf = Buffer::new(&mut fs, Metrics::new(size, size * 1.2));
        buf.set_wrap(Wrap::None);
        let mut features = cosmic_text::FontFeatures::new();
        for feature in font.features.iter() {
            features.set(cosmic_text::FeatureTag::new(&feature.tag), feature.value);
        }
        let attrs = Attrs::new()
            .font_features(features)
            .family(if font.family.is_empty() {
                Family::SansSerif
            } else {
                Family::Name(&font.family)
            })
            .weight(Weight(font.weight))
            .style(if font.italic {
                Style::Italic
            } else {
                Style::Normal
            });
        if font.fallbacks.is_empty() || text.is_empty() {
            buf.set_text(text, &attrs, Shaping::Advanced, None);
        } else {
            let spans = fallback_runs(&mut fs, &mut self.families.borrow_mut(), text, font, &attrs);
            buf.set_rich_text(spans, &attrs, Shaping::Advanced, None);
        }
        buf.shape_until_scroll(&mut fs, false);
        Some(buf)
    }
}
impl TextSystem for PortableFonts {
    fn advance(&self, text: &str, font: &Font) -> f32 {
        self.buffer(text, font, 1.)
            .and_then(|buf| {
                buf.layout_runs()
                    .next()
                    .filter(|r| !r.glyphs.is_empty())
                    .map(|r| r.line_w)
            })
            .unwrap_or_else(|| TestFonts.advance(text, font))
    }

    fn measure(&self, text: &str, font: &Font) -> TextMetrics {
        let Some(buf) = self.buffer(text, font, 1.) else {
            return TestFonts.measure(text, font);
        };
        let Some(run) = buf.layout_runs().next().filter(|r| !r.glyphs.is_empty()) else {
            return TestFonts.measure(text, font);
        };
        let mut carets = Vec::with_capacity(text.len() + 1);
        let mut i = 0;
        while i < run.glyphs.len() {
            let g = &run.glyphs[i];
            let mut right = g.x + g.w;
            i += 1;
            while i < run.glyphs.len() && run.glyphs[i].start == g.start {
                right = run.glyphs[i].x + run.glyphs[i].w;
                i += 1;
            }
            let (a, b) = if g.level.is_rtl() {
                (right, g.x)
            } else {
                (g.x, right)
            };
            let cluster = &text[g.start..g.end];
            let n = cluster.graphemes(true).count().max(1);
            for (j, (k, _)) in cluster.grapheme_indices(true).enumerate() {
                carets.push((g.start + k, a + (b - a) * j as f32 / n as f32));
            }
            carets.push((g.end, b));
        }
        carets.sort_by_key(|c| c.0);
        carets.dedup_by_key(|c| c.0);
        TextMetrics {
            width: run.line_w,
            ascent: run.line_y,
            descent: (run.line_height - run.line_y).max(0.),
            carets,
        }
    }
}
impl PortableFonts {
    /// A single shaped line, with its bitmap positioned relative to the baseline.
    pub fn raster(
        &self,
        text: &str,
        font: &Font,
        scale: f32,
        color: crate::Color,
    ) -> Option<(Rect, crate::Image)> {
        if text.is_empty() || !scale.is_finite() || scale <= 0. {
            return None;
        }
        let mut buf = self.buffer(text, font, scale)?;
        let run = buf.layout_runs().next()?;
        let pad = (font.size * scale).ceil().max(1.) as u32;
        let baseline = run.line_y;
        let w = (run.line_w.ceil() as u32).checked_add(pad.checked_mul(2)?)?;
        let h = (run.line_height.ceil() as u32).checked_add(pad.checked_mul(2)?)?;
        if w as u64 * h as u64 > 16_777_216 {
            return None;
        }
        let mut bytes = vec![0; w as usize * h as usize * 4];
        let tint = cosmic_text::Color::rgba(color.r, color.g, color.b, color.a);
        buf.draw(
            &mut self.system.borrow_mut(),
            &mut cosmic_text::SwashCache::new(),
            tint,
            |x, y, width, height, c| {
                let (x, y) = (x + pad as i32, y + pad as i32);
                for row in y.max(0)..(y + height as i32).min(h as i32) {
                    for col in x.max(0)..(x + width as i32).min(w as i32) {
                        let i = (row as usize * w as usize + col as usize) * 4;
                        let mut pixel = c.as_rgba();
                        pixel[3] += ((255 - pixel[3]) as u16 * bytes[i + 3] as u16 / 255) as u8;
                        bytes[i..i + 4].copy_from_slice(&pixel);
                    }
                }
            },
        );
        Some((
            Rect::new(
                -(pad as f32) / scale,
                -(baseline + pad as f32) / scale,
                w as f32 / scale,
                h as f32 / scale,
            ),
            crate::Image::rgba(w, h, bytes).ok()?,
        ))
    }
}

// Prefer explicit fallback families for whole graphemes. Adjacent choices
// share a shaping run so kerning and ligatures are still available.
fn fallback_runs<'a>(
    fs: &mut FontSystem,
    cache: &mut Families,
    text: &'a str,
    font: &'a Font,
    attrs: &Attrs<'a>,
) -> Vec<(&'a str, Attrs<'a>)> {
    let mut families = Vec::with_capacity(1 + font.fallbacks.len());
    if let Some(id) = cache.lookup(fs, &font.family, attrs) {
        families.push((attrs.family, id));
    }
    for name in font.fallbacks.iter().filter(|name| !name.is_empty()) {
        if let Some(id) = cache.lookup(fs, name, attrs) {
            families.push((Family::Name(name), id));
        }
    }
    let mut start = 0;
    let mut current = attrs.family;
    let mut spans = Vec::new();
    for (i, grapheme) in text.grapheme_indices(true) {
        let chars = grapheme.chars().count();
        let choice = families
            .iter()
            .find(|(_, id)| {
                fs.get_font_supported_codepoints_in_word(*id, attrs.weight, grapheme) == Some(chars)
            })
            .map_or(attrs.family, |(family, _)| *family);
        if choice != current {
            if i > start {
                spans.push((&text[start..i], attrs.clone().family(current)));
            }
            current = choice;
            start = i;
        }
    }
    spans.push((&text[start..], attrs.clone().family(current)));
    spans
}

#[test]
fn a_server_with_no_font_files_keeps_its_carets_on_graphemes() {
    let system =
        FontSystem::new_with_locale_and_db("en-US".into(), cosmic_text::fontdb::Database::new());
    let fonts = PortableFonts::from_system(system);
    let text = "e\u{301}中";
    let f = Font::default().with_fallbacks(["Absent"]);
    let m = fonts.measure(text, &f);
    assert_eq!(m.carets.iter().map(|c| c.0).collect::<Vec<_>>(), [0, 3, 6]);
    assert!(m.width > 0.);
    assert!(fonts.raster(text, &f, 1., crate::Color::WHITE).is_none());
}
