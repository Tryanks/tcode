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
