use crate::Font;
use std::{io, sync::Arc};
use ttf_parser::{Face, Tag, name_id};

/// One application-supplied OpenType or TrueType face. Clones share the
/// encoded font. Supply trusted font data and only distribute licensed faces.
#[derive(Clone)]
pub struct Typeface {
    data: Arc<[u8]>,
    family: Arc<str>,
    weight: u16,
    italic: bool,
    weights: Option<(f32, f32)>,
}

impl Typeface {
    /// Parse family and style metadata without installing the font. Give
    /// each face separately. Font collections and webfont containers need
    /// conversion to individual OpenType files before use.
    pub fn parse(bytes: impl Into<Arc<[u8]>>) -> io::Result<Self> {
        let data = bytes.into();
        let invalid = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "expected a named TTF or OTF face",
            )
        };
        if data.len() > u32::MAX as usize || data.starts_with(b"ttcf") {
            return Err(invalid());
        }
        let face = Face::parse(&data, 0).map_err(|_| invalid())?;
        let name = [name_id::TYPOGRAPHIC_FAMILY, name_id::FAMILY]
            .into_iter()
            .find_map(|id| {
                face.names()
                    .into_iter()
                    .filter(|name| name.name_id == id)
                    .filter_map(|name| Some((name.language_id, name.to_string()?)))
                    .filter(|(_, name)| !name.is_empty() && !name.chars().any(char::is_control))
                    .min_by_key(|(lang, _)| u8::from(*lang != 0x409))
                    .map(|(_, name)| name)
            })
            .ok_or_else(invalid)?;
        let weights = face
            .variation_axes()
            .into_iter()
            .find(|a| a.tag == Tag::from_bytes(b"wght") && a.max_value > a.min_value)
            .map(|a| (a.min_value, a.max_value));
        Ok(Self {
            family: name.into(),
            weight: face.weight().to_number(),
            italic: face.is_italic() || face.is_oblique(),
            weights,
            data,
        })
    }

    pub fn family(&self) -> &str {
        &self.family
    }
    pub fn weight(&self) -> u16 {
        self.weight
    }
    pub fn italic(&self) -> bool {
        self.italic
    }
    pub fn variable_weights(&self) -> Option<(f32, f32)> {
        self.weights
    }
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }

    /// A font request using the face's embedded family and default style.
    pub fn at(&self, size: f32) -> Font {
        Font {
            family: self.family.clone(),
            size,
            weight: self.weight,
            italic: self.italic,
            ..Default::default()
        }
    }

    #[cfg(any(feature = "remote-web", target_os = "linux", target_os = "android"))]
    pub(super) fn source(&self) -> cosmic_text::fontdb::Source {
        cosmic_text::fontdb::Source::Binary(Arc::new(self.data.clone()))
    }
}
