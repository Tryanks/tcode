use super::bridge::*;
use crate::{Font, TextMetrics, TextSystem};
use std::{collections::HashMap, ffi::c_void, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

struct Owned(*const c_void);

impl Drop for Owned {
    fn drop(&mut self) {
        // Each instance owns exactly one CTLineCreate or CFRetain reference.
        unsafe { CFRelease(self.0) }
    }
}

fn line(text: &str, font: &Font) -> (Owned, Metrics) {
    let mut m = Metrics::default();
    let size = if font.size.is_finite() && font.size > 0. {
        font.size
    } else {
        14.
    };
    let raw = unsafe {
        fj_apple_line(
            Slice::new(text.as_bytes()),
            Slice::new(font.family.as_bytes()),
            size,
            font.weight,
            font.italic,
            &mut m,
        )
    };
    assert!(!raw.is_null(), "Core Text could not shape a line");
    (Owned(raw), m)
}

/// Native single-line shaping and caret geometry. Core Text resolves fallback
/// fonts and returns the primary caret at a bidirectional boundary.
#[derive(Default)]
pub struct Fonts;

impl TextSystem for Fonts {
    fn measure(&self, text: &str, font: &Font) -> TextMetrics {
        let (line, m) = line(text, font);
        let mut indices = vec![Caret::default()];
        let mut carets = vec![(0, 0.)];
        let mut utf16 = 0;
        // Index only legal caret stops. A UTF-8 byte offset and a UTF-16
        // code-unit index are identical only before the first non-ASCII scalar.
        for (i, grapheme) in text.grapheme_indices(true) {
            utf16 += grapheme.encode_utf16().count() as i64;
            indices.push(Caret { utf16, x: 0. });
            carets.push((i + grapheme.len(), 0.));
        }
        unsafe { fj_apple_carets(line.0, indices.as_mut_ptr(), indices.len()) };
        for (offset, index) in carets.iter_mut().zip(indices) {
            offset.1 = index.x;
        }
        TextMetrics {
            width: m.width,
            ascent: m.ascent,
            descent: m.descent,
            carets,
        }
    }
}

#[derive(Hash, PartialEq, Eq)]
struct Key {
    text: Arc<str>,
    family: Arc<str>,
    size: u32,
    weight: u16,
    italic: bool,
}

pub(super) struct Placed {
    pub x: f32,
    pub y: f32,
    pub glyph: u16,
    pub face: usize,
}
pub(super) struct Face {
    font: Owned,
    pub flags: u8,
}
impl Face {
    pub fn raw(&self) -> *const c_void {
        self.font.0
    }
}

#[derive(Default)]
pub(super) struct Shaper {
    lines: HashMap<Key, Vec<Placed>>,
    faces: Vec<Face>,
    glyphs: usize,
}

impl Shaper {
    pub fn full(&self) -> bool {
        self.lines.len() > 4096 || self.glyphs > 128 * 1024 || self.faces.len() > 512
    }

    pub fn shape(&mut self, text: &Arc<str>, font: &Font) -> (&[Placed], &[Face]) {
        let key = Key {
            text: text.clone(),
            family: font.family.clone(),
            size: font.size.to_bits(),
            weight: font.weight,
            italic: font.italic,
        };
        let shaped = self.lines.entry(key).or_insert_with(|| {
            let (line, m) = line(text, font);
            let mut raw = vec![Glyph::default(); m.glyphs];
            // The count and run pointers are from the same immutable CTLine.
            unsafe { fj_apple_glyphs(line.0, raw.as_mut_ptr()) };
            self.glyphs += m.glyphs;
            let mut last = std::ptr::null();
            let mut face = 0;
            raw.into_iter()
                .map(|g| {
                    if g.font != last {
                        assert!(!g.font.is_null(), "Core Text run missing font");
                        last = g.font;
                        face = self
                            .faces
                            .iter()
                            .position(|f| f.raw() == last || unsafe { CFEqual(f.raw(), last) != 0 })
                            .unwrap_or_else(|| {
                                // CTRun's font is borrowed from the line. Retain it
                                // before the line is released, including fallbacks.
                                let font = Owned(unsafe { CFRetain(last) });
                                let flags = unsafe { fj_apple_font_flags(last) };
                                self.faces.push(Face { font, flags });
                                self.faces.len() - 1
                            });
                    }
                    Placed {
                        x: g.x,
                        y: g.y,
                        glyph: g.glyph,
                        face,
                    }
                })
                .collect()
        });
        (shaped, &self.faces)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caret_indices_survive_surrogates_and_combining_marks() {
        let text = "🧑‍💻e\u{301}汉x";
        let m = Fonts.measure(text, &Font::default());
        assert_eq!(
            m.carets.iter().map(|p| p.0).collect::<Vec<_>>(),
            [0, 11, 14, 17, 18]
        );
        assert!(m.carets.windows(2).all(|p| p[0].1 < p[1].1));
        assert!((m.carets.last().unwrap().1 - m.width).abs() < 0.001);
    }
}
