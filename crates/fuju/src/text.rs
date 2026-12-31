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
#[derive(Clone)]
pub struct TextContext(std::rc::Rc<std::cell::RefCell<Box<dyn TextSystem>>>);

impl TextContext {
    pub(crate) fn new() -> Self {
        Self(std::rc::Rc::new(std::cell::RefCell::new(Box::new(
            TestFonts,
        ))))
    }
    pub(crate) fn install(&self, system: impl TextSystem + 'static) {
        self.0.replace(Box::new(system));
    }
}

impl TextSystem for TextContext {
    fn measure(&self, text: &str, font: &Font) -> TextMetrics {
        self.0.borrow().measure(text, font)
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
