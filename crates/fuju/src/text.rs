use crate::Font;

use unicode_segmentation::UnicodeSegmentation;

/// Single-line font geometry in logical pixels, with UTF-8 byte offsets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextMetrics {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    pub carets: Vec<(usize, f32)>,
}
pub trait TextSystem {
    fn measure(&self, text: &str, font: &Font) -> TextMetrics;
    /// Same width as `measure`, including trailing spaces. A platform can
    /// skip computing caret positions for text drawn directly on a canvas.
    fn advance(&self, text: &str, font: &Font) -> f32 {
        self.measure(text, font).width
    }
}
/// Deterministic geometry for headless tests. Native and remote hosts install their own.
#[derive(Default)]
pub struct TestFonts;
impl TextSystem for TestFonts {
    fn measure(&self, text: &str, font: &Font) -> TextMetrics {
        let mut x = 0.;
        let mut carets = vec![(0, 0.)];
        for (i, c) in text.grapheme_indices(true) {
            x += font.size * if c.is_ascii() { 0.6 } else { 1. };
            carets.push((i + c.len(), x));
        }
        TextMetrics {
            width: x,
            ascent: font.size * 0.8,
            descent: font.size * 0.2,
            carets,
        }
    }
}

#[cfg(any(feature = "native", feature = "remote-web"))]
mod typeface;
#[cfg(any(feature = "native", feature = "remote-web"))]
pub use typeface::Typeface;

/// Layout and every renderer must reshape the same run when any shaping input changes.
#[derive(PartialEq, Eq, Hash)]
pub(crate) struct RunKey {
    text: std::sync::Arc<str>,
    family: std::sync::Arc<str>,
    size: u32,
    weight: u16,
    italic: bool,
    fallbacks: std::sync::Arc<[std::sync::Arc<str>]>,
    features: std::sync::Arc<[crate::FontFeature]>,
}

impl RunKey {
    pub fn new(text: &std::sync::Arc<str>, font: &crate::Font) -> Self {
        Self {
            text: text.clone(),
            family: font.family.clone(),
            size: font.size.to_bits(),
            weight: font.weight,
            italic: font.italic,
            fallbacks: font.fallbacks.clone(),
            features: font.features.clone(),
        }
    }
}

/// Canvas draws often vary only in position and color. Keep two bounded
/// generations of short runs in the window that owns the text system.
#[derive(Default)]
pub(crate) struct CanvasWidths {
    current: std::collections::HashMap<RunKey, f32>,
    previous: std::collections::HashMap<RunKey, f32>,
}

impl CanvasWidths {
    pub(crate) fn get(
        &mut self,
        fonts: &dyn TextSystem,
        text: &std::sync::Arc<str>,
        font: &Font,
    ) -> f32 {
        if text.len() > 1024 {
            return fonts.advance(text, font);
        }
        let key = RunKey::new(text, font);
        if let Some(&width) = self.current.get(&key) {
            return width;
        }
        let width = self
            .previous
            .remove(&key)
            .unwrap_or_else(|| fonts.advance(text, font));
        if self.current.len() == 4096 {
            self.previous.clear();
            std::mem::swap(&mut self.current, &mut self.previous);
        }
        self.current.insert(key, width);
        width
    }
}

mod paragraph;
pub use paragraph::*;
#[cfg(any(
    feature = "remote-web",
    all(feature = "native", any(target_os = "linux", target_os = "android"))
))]
mod portable;
#[cfg(any(
    feature = "remote-web",
    all(feature = "native", any(target_os = "linux", target_os = "android"))
))]
pub use portable::PortableFonts;
