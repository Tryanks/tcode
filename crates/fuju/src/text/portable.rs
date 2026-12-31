//! HarfRust shaping and system font discovery for Linux, Android and the headless server.
use super::*;
use crate::Rect;
use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, Weight, Wrap};
use std::{cell::RefCell, rc::Rc};

/// A clone shares the same font inventory, shaping cache and fallback choices.
#[derive(Clone)]
pub struct PortableFonts {
    system: Rc<RefCell<FontSystem>>,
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
    pub fn from_system(fonts: FontSystem) -> Self {
        Self {
            system: Rc::new(RefCell::new(fonts)),
        }
    }
    /// Register fonts before the first layout and rasterization.
    pub fn add_font(&mut self, bytes: Vec<u8>) {
        self.system.borrow_mut().db_mut().load_font_data(bytes)
    }
    pub(crate) fn buffer(&self, text: &str, font: &Font, scale: f32) -> Buffer {
        let mut fs = self.system.borrow_mut();
        let size = (font.size * scale).max(0.1);
        let mut buf = Buffer::new(&mut fs, Metrics::new(size, size * 1.2));
        buf.set_wrap(Wrap::None);
        let attrs = Attrs::new()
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
        buf.set_text(text, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut fs, false);
        buf
    }
}
impl TextSystem for PortableFonts {
    fn measure(&self, text: &str, font: &Font) -> TextMetrics {
        let buf = self.buffer(text, font, 1.);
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
        let mut buf = self.buffer(text, font, scale);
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
