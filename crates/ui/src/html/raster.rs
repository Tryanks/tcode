use std::{collections::VecDeque, rc::Rc, sync::Arc};

use fuju::{Size, svg};
#[cfg(not(any(feature = "browser", target_os = "android", target_os = "linux")))]
use svg::system_fonts as fonts;
#[cfg(any(
    feature = "browser",
    target_os = "android",
    target_os = "linux",
    all(test, feature = "native", target_vendor = "apple")
))]
use svg::usvg::fontdb;

pub(crate) const MAX_PIXELS: f32 = 16_000_000.;

pub(crate) fn scale(natural: Size, shown: f32) -> f32 {
    if natural.width <= 0. || natural.height <= 0. {
        return SVG_SCALE;
    }
    let mut scale = SVG_SCALE * shown;
    let pixels = natural.width * natural.height * scale * scale;
    if pixels > MAX_PIXELS {
        scale *= (MAX_PIXELS / pixels).sqrt();
    }
    scale
}

pub(crate) const SVG_SCALE: f32 = 2.;

pub(crate) fn rasterize(svg: &[u8], scale: f32) -> Result<(crate::scene::Frames, Size), String> {
    let tree = svg::parse(svg, fonts)?;
    let natural = tree.size();
    let factor = scale
        .min(8192. / natural.width())
        .min(8192. / natural.height())
        .min((MAX_PIXELS / (natural.width() * natural.height())).sqrt());
    let width = (natural.width() * factor).max(1.).round() as u32;
    let height = (natural.height() * factor).max(1.).round() as u32;
    let image = svg::render(&tree, width, height)?;
    Ok((
        crate::scene::Frames::still(image),
        Size::new(width as f32 / scale, height as f32 / scale),
    ))
}

#[cfg(any(feature = "browser", target_os = "android", target_os = "linux"))]
fn fonts() -> Arc<fontdb::Database> {
    static FONTS: std::sync::LazyLock<Arc<fontdb::Database>> = std::sync::LazyLock::new(|| {
        let mut db = svg::system_fonts();
        let fonts = Arc::make_mut(&mut db);
        load_ui_fonts(fonts);
        #[cfg(target_os = "android")]
        set_generic_families(fonts);
        db
    });
    FONTS.clone()
}

#[cfg(any(feature = "browser", target_os = "android", target_os = "linux"))]
fn load_ui_fonts(db: &mut fontdb::Database) {
    let mut add = |bytes: &'static [u8]| {
        db.load_font_source(fontdb::Source::Binary(Arc::new(bytes)));
    };
    add(crate::assets::DM_SANS);
    add(crate::assets::LILEX_REGULAR);
    #[cfg(feature = "browser")]
    {
        use crate::assets::noto;
        add(noto::SANS);
        add(noto::SANS_SC);
        add(noto::SANS_JP);
    }
}

#[cfg(target_os = "android")]
fn set_generic_families(db: &mut fontdb::Database) {
    let first = |db: &fontdb::Database, names: &[&str]| {
        names.iter().find_map(|name| {
            db.query(&fontdb::Query {
                families: &[fontdb::Family::Name(name)],
                ..Default::default()
            })
            .map(|_| (*name).to_owned())
        })
    };
    let Some(sans) = first(db, &["Roboto", "Noto Sans", "Noto Sans CJK SC", "DM Sans"]) else {
        return;
    };
    let serif = first(db, &["Noto Serif", "Droid Serif"]).unwrap_or_else(|| sans.clone());
    let mono = first(
        db,
        &["Droid Sans Mono", "Roboto Mono", "Cutive Mono", "Lilex"],
    )
    .unwrap_or_else(|| sans.clone());
    db.set_serif_family(serif);
    db.set_monospace_family(mono);
    db.set_cursive_family(sans.clone());
    db.set_fantasy_family(sans.clone());
    db.set_sans_serif_family(sans);
}

#[derive(Clone)]
pub(crate) struct Picture(Rc<PictureData>);

struct PictureData {
    image: Arc<crate::scene::Frames>,
    size: Size,
}

impl Picture {
    pub(crate) fn new(image: Arc<crate::scene::Frames>, size: Size) -> Self {
        Self(Rc::new(PictureData { image, size }))
    }

    pub(crate) fn size(&self) -> Size {
        self.0.size
    }

    pub(crate) fn source(&self) -> crate::scene::PictureSource {
        self.0.image.clone().into()
    }

    pub(crate) fn image(&self) -> Arc<crate::scene::Frames> {
        self.0.image.clone()
    }

    pub(crate) fn bytes(&self) -> usize {
        self.0.image.bytes()
    }
}

const RECENT_CAPACITY: usize = 32;
const RECENT_BYTES: usize = 64 * 1024 * 1024;

pub(crate) struct Recent<K, V> {
    entries: VecDeque<(K, V)>,
    bytes: usize,
    weigh: fn(&V) -> usize,
}

impl<K: PartialEq, V: Clone> Recent<K, V> {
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

#[cfg(all(feature = "browser", not(target_os = "ios")))]
#[test]
fn browser_diagrams_show_chinese_and_japanese_on_hosts_without_fonts() {
    let mut db = fontdb::Database::new();
    load_ui_fonts(&mut db);
    let label = "这个图表のデータ";
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="36"><text y="24" font-family="sans-serif">{label}</text></svg>"#
    );
    let tree = svg::parse(svg.as_bytes(), || Arc::new(db)).unwrap();
    let [svg::usvg::Node::Text(text)] = tree.root().children() else {
        panic!("missing diagram label");
    };
    let glyphs = text
        .layouted()
        .iter()
        .flat_map(|span| &span.positioned_glyphs);
    assert_eq!(glyphs.clone().count(), label.chars().count());
    for glyph in glyphs {
        assert_ne!(glyph.id.0, 0, "missing {}", glyph.text);
    }
}

#[cfg(all(feature = "native", target_vendor = "apple"))]
#[test]
fn svg_uses_system_outlines_when_the_file_fonts_lack_chinese() {
    use base64::Engine as _;

    let mut db = fontdb::Database::new();
    db.load_font_data(crate::assets::LILEX_REGULAR.to_vec());
    let db = Arc::new(db);
    let xml = r#"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="48">
        <text x="24 72 120 168 216" y="36" font-family="Lilex" font-size="32" text-anchor="middle">A这<tspan fill="red">图龘&#x20bb7;</tspan></text>
    </svg>"#;
    let tree = svg::parse(xml.as_bytes(), || db.clone()).unwrap();
    let [svg::usvg::Node::Text(text)] = tree.root().children() else {
        panic!("missing diagram label");
    };
    let glyphs = text.layouted().iter().flat_map(|s| &s.positioned_glyphs);
    assert_eq!(glyphs.clone().count(), 5);
    for glyph in glyphs {
        assert_ne!(glyph.id.0, 0, "missing {}", glyph.text);
    }

    let image = svg::render(&tree, 240, 48).unwrap();
    let rows = image.pixels.as_chunks::<4>().0.as_chunks::<240>().0;
    let mut masks = std::collections::HashSet::new();
    for (slot, c) in "A这图龘𠮷".chars().enumerate() {
        let pixels = rows.iter().flat_map(|row| &row[slot * 48..(slot + 1) * 48]);
        assert_eq!(pixels.clone().any(|p| p[0] != 0), slot >= 2, "fill of {c}");
        let mask: Vec<_> = pixels.map(|p| p[3]).collect();
        assert!(mask.iter().any(|&alpha| alpha != 0), "blank glyph {c}");
        assert!(masks.insert(mask), "repeated glyph {c}");
    }

    let data = base64::engine::general_purpose::STANDARD.encode(xml);
    let outer = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="240" height="48">
            <image width="240" height="48" href="data:image/svg+xml;base64,{data}"/>
        </svg>"#
    );
    let nested = svg::parse(outer.as_bytes(), || db).unwrap();
    let embedded = svg::render(&nested, 240, 48).unwrap();
    assert!(embedded.pixels == image.pixels, "embedded labels changed");
}
