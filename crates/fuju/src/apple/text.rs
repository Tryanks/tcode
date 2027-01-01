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

fn line(fonts: &Fonts, text: &str, font: &Font) -> (Owned, Metrics) {
    let mut m = Metrics::default();
    let size = if font.size.is_finite() && font.size > 0. {
        font.size
    } else {
        14.
    };
    let primary = fonts.request(&font.family, font);
    let fallback: Vec<_> = font
        .fallbacks
        .iter()
        .filter(|s| !s.is_empty())
        .map(|family| fonts.request(family, font))
        .collect();
    // The slices and borrowed descriptors all live through the call. Core
    // Text returns a retained line with its own references to the run fonts.
    let raw = unsafe {
        fj_apple_line(
            Slice::new(text.as_bytes()),
            primary,
            Slice::new(&fallback),
            Slice::new(&font.features),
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
#[derive(Default, Clone)]
pub struct Fonts(std::rc::Rc<[(crate::Typeface, Owned)]>);

impl Fonts {
    /// Resolve the supplied faces in this inventory. System fallback
    /// remains available and other windows keep their own inventories.
    pub fn with_faces(faces: &[crate::Typeface]) -> Result<Self, String> {
        let mut descriptors = Vec::with_capacity(faces.len());
        for face in faces {
            let descriptor = unsafe { fj_apple_descriptor(Slice::new(face.bytes())) };
            if descriptor.is_null() {
                return Err(format!("Core Text could not load {}", face.family()));
            }
            descriptors.push((face.clone(), Owned(descriptor)));
        }
        Ok(Self(descriptors.into()))
    }

    fn request(&self, family: &str, font: &Font) -> FaceRequest {
        let candidate = self
            .0
            .iter()
            .filter(|(face, _)| face.family().eq_ignore_ascii_case(family))
            .min_by_key(|(face, _)| {
                let distance = if face
                    .variable_weights()
                    .is_some_and(|(lo, hi)| (lo..=hi).contains(&(font.weight as f32)))
                {
                    0
                } else {
                    font.weight.abs_diff(face.weight())
                };
                (face.italic() != font.italic, distance)
            });
        FaceRequest {
            family: Slice::new(family.as_bytes()),
            descriptor: candidate.map_or(std::ptr::null(), |(_, descriptor)| descriptor.0),
            axis_weight: candidate
                .and_then(|(face, _)| face.variable_weights())
                .map_or(0., |(lo, hi)| (font.weight as f32).clamp(lo, hi)),
        }
    }
}

impl TextSystem for Fonts {
    fn measure(&self, text: &str, font: &Font) -> TextMetrics {
        let (line, m) = line(self, text, font);
        let mut indices = vec![Caret::default()];
        let mut carets = vec![(0, 0.)];
        let mut utf16 = 0;
        // Index only legal caret stops. A UTF-8 byte offset and a UTF-16
        // code-unit index are identical only before the first non-ASCII scalar.
        for (i, grapheme) in text.grapheme_indices(true) {
            utf16 += grapheme.encode_utf16().count() as i64;
            indices.push(Caret {
                utf16,
                ..Caret::default()
            });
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

use crate::text::RunKey;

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
    pub fonts: Fonts,
    lines: HashMap<RunKey, Vec<Placed>>,
    faces: Vec<Face>,
    glyphs: usize,
}

impl Shaper {
    pub fn reset(&mut self, fonts: Fonts) {
        *self = Self {
            fonts,
            ..Self::default()
        };
    }
    pub fn full(&self) -> bool {
        self.lines.len() > 4096 || self.glyphs > 128 * 1024 || self.faces.len() > 512
    }

    pub fn shape(&mut self, text: &Arc<str>, font: &Font) -> (&[Placed], &[Face]) {
        let key = RunKey::new(text, font);
        let shaped = self.lines.entry(key).or_insert_with(|| {
            let (line, m) = line(&self.fonts, text, font);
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
        let m = Fonts::default().measure(text, &Font::default());
        assert_eq!(
            m.carets.iter().map(|p| p.0).collect::<Vec<_>>(),
            [0, 11, 14, 17, 18]
        );
        assert!(m.carets.windows(2).all(|p| p[0].1 < p[1].1));
        assert!((m.carets.last().unwrap().1 - m.width).abs() < 0.001);

        // Bulk lookup must preserve the primary edge even at reordering
        // controls, tabs, ligatures and font fallback boundaries.
        let text = "שלום WAVE 한별〰♦️\u{202e}\t\u{2069}한🧑‍💻e\u{301}汉x";
        let fonts = Fonts::default();
        let font = Font::default();
        let m = fonts.measure(text, &font);
        let (line, _) = line(&fonts, text, &font);
        assert!(m.carets.len() > 16);
        for (i, x) in m.carets {
            let mut single = Caret {
                utf16: text[..i].encode_utf16().count() as i64,
                ..Caret::default()
            };
            unsafe { fj_apple_carets(line.0, &mut single, 1) }
            assert_eq!(x, single.x, "at byte {i}");
        }
    }
}
