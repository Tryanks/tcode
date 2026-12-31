//! Tryanks.Fuju.Web RemoteProtocol v5. Integers and code units are little endian.
//! The frame has its own string table. Other messages carry inline UTF-16.
use crate::{Color, Font, Rect, Size};
use std::io;

pub(super) const WINDOW: i32 = 1;
pub(super) const VERSION: u16 = 5;

#[derive(Default)]
pub(super) struct Bytes(pub Vec<u8>);

impl Bytes {
    pub fn message(tag: u8, id: i32) -> Self {
        let mut m = Self(vec![tag]);
        m.int(id);
        m
    }
    pub fn byte(&mut self, b: u8) {
        self.0.push(b)
    }
    pub fn short(&mut self, n: u16) {
        self.0.extend_from_slice(&n.to_le_bytes())
    }
    pub fn int(&mut self, n: i32) {
        self.0.extend_from_slice(&n.to_le_bytes())
    }
    pub fn float(&mut self, n: f32) {
        self.0.extend_from_slice(&n.to_le_bytes())
    }
    pub fn floats<const N: usize>(&mut self, values: [f32; N]) {
        for x in values {
            self.float(x)
        }
    }
    pub fn rect(&mut self, r: Rect) {
        self.floats([r.x, r.y, r.width, r.height])
    }
    pub fn color(&mut self, c: Color) {
        self.0.extend_from_slice(&[c.r, c.g, c.b, c.a])
    }
    pub fn string(&mut self, s: &str) {
        let n = s.encode_utf16().take(u16::MAX.into()).count();
        self.short(n as u16);
        self.0
            .extend(s.encode_utf16().take(n).flat_map(u16::to_le_bytes));
    }
    pub fn text(&mut self, s: &str) {
        self.int(s.encode_utf16().count() as i32);
        self.0.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
    }
}

pub(super) fn family(font: &Font) -> std::borrow::Cow<'_, str> {
    if font.family.is_empty() && font.fallbacks.is_empty() {
        return "system-ui, sans-serif".into();
    }
    let quote = |name: &str| serde_json::to_string(name).expect("font family is a string");
    let mut css = match font.family.as_ref() {
        "" => "system-ui".to_owned(),
        "sans-serif" | "serif" | "monospace" | "system-ui" | "cursive" | "fantasy" => {
            font.family.to_string()
        }
        name => quote(name),
    };
    for fallback in font.fallbacks.iter() {
        css.push_str(", ");
        css.push_str(&quote(fallback));
    }
    css.into()
}

pub(super) fn features(font: &Font) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    for feature in font.features.iter() {
        if !feature
            .tag
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b' ')
        {
            continue;
        }
        if !s.is_empty() {
            s.push_str(", ");
        }
        let tag = std::str::from_utf8(&feature.tag).unwrap();
        let _ = write!(s, "\"{tag}\" {}", feature.value);
    }
    s
}

pub(super) fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid Fuju.Web message")
}

pub(super) struct Callback {
    pub slot: u8,
    pub args: Vec<f64>,
    pub strings: Vec<Vec<u16>>,
}

pub(super) enum Input {
    Hello(Size, f32, i32, String),
    Language(String),
    Callback(Callback),
    Sync(i32),
    Clipboard {
        id: i32,
        status: u8,
        last: bool,
        units: Vec<u16>,
    },
    Service(super::browser::Response),
    Features(u32),
    Application(Vec<u8>),
    Refused,
    Other,
}

struct Reader<'a>(&'a [u8]);
impl Reader<'_> {
    fn bytes<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk().ok_or_else(invalid)?;
        self.0 = rest;
        Ok(*head)
    }
    fn byte(&mut self) -> io::Result<u8> {
        Ok(self.bytes::<1>()?[0])
    }
    fn int(&mut self) -> io::Result<i32> {
        Ok(i32::from_le_bytes(self.bytes()?))
    }
    fn number(&mut self) -> io::Result<f64> {
        let n = f64::from_le_bytes(self.bytes()?);
        if n.is_finite() && n.abs() <= (1_u64 << 53) as f64 {
            Ok(n)
        } else {
            Err(invalid())
        }
    }
    // The client writes an unprefixed UTF-16 list: locale, hour cycle,
    // then the preferred browser languages in preference order.
    fn language(&self) -> io::Result<String> {
        if self.0.len() > 16_384 || !self.0.len().is_multiple_of(2) {
            return Err(invalid());
        }
        let units = self
            .0
            .as_chunks::<2>()
            .0
            .iter()
            .take_while(|p| u16::from_le_bytes(**p) != 44)
            .map(|p| u16::from_le_bytes(*p))
            .collect::<Vec<_>>();
        String::from_utf16(&units).map_err(|_| invalid())
    }
    fn string(&mut self) -> io::Result<Vec<u16>> {
        let len = self.int()?;
        if !(0..=16384).contains(&len) {
            return Err(invalid());
        }
        let (head, rest) = self
            .0
            .split_at_checked(len as usize * 2)
            .ok_or_else(invalid)?;
        self.0 = rest;
        let units = head
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| u16::from_le_bytes([p[0], p[1]]));
        Ok(units.collect())
    }
}

pub(super) fn viewport(w: f64, h: f64, dpr: f64) -> io::Result<(Size, f32)> {
    if !(0.0..=100000.).contains(&w)
        || !(0.0..=100000.).contains(&h)
        || !(0.01..=64.).contains(&dpr)
    {
        return Err(invalid());
    }
    Ok((Size::new(w as f32, h as f32), dpr as f32))
}

impl Input {
    pub fn parse(buf: &[u8]) -> io::Result<Self> {
        let mut r = Reader(buf);
        Ok(match r.byte()? {
            1 => {
                if u16::from_le_bytes(r.bytes()?) != VERSION {
                    return Err(invalid());
                }
                let features = r.int()?;
                let (w, h) = (r.number()?, r.number()?);
                r.number()?;
                r.number()?; // physical width and height
                let (size, scale) = viewport(w, h, r.number()?)?;
                // Optional locale follows.
                return Ok(Self::Hello(size, scale, features, r.language()?));
            }
            2 => {
                let slot = r.byte()?;
                let count = r.byte()?;
                if count > 10 {
                    return Err(invalid());
                }
                let args = (0..count)
                    .map(|_| r.number())
                    .collect::<io::Result<Vec<_>>>()?;
                let count = r.byte()?;
                if count > 2 {
                    return Err(invalid());
                }
                let strings = (0..count)
                    .map(|_| r.string())
                    .collect::<io::Result<Vec<_>>>()?;
                if !r.0.is_empty() {
                    return Err(invalid());
                }
                Self::Callback(Callback {
                    slot,
                    args,
                    strings,
                })
            }
            3 if r.int()? == WINDOW => Self::Refused,
            4 => Self::Language(r.language()?),
            20 => Self::Sync(r.int()?),
            40 if buf.len() >= 8 && buf.len().is_multiple_of(2) => {
                let status = r.byte()?;
                let last = r.byte()? != 0;
                r.byte()?;
                let id = r.int()?;
                let units = if status == 1 {
                    r.0.as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .map(u16::from_le_bytes)
                        .collect()
                } else {
                    vec![]
                };
                Self::Clipboard {
                    id,
                    status,
                    last,
                    units,
                }
            }
            41..=43 => return super::browser::Response::parse(buf).map(Self::Service),
            44 if buf.len() == 8 => {
                Self::Features(u32::from_le_bytes(buf[4..].try_into().unwrap()))
            }
            128 => Self::Application(r.0.to_owned()),
            _ => Self::Other,
        })
    }
}

pub(super) use crate::utf16_to_byte as byte_offset;
