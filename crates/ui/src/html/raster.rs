use std::{collections::VecDeque, rc::Rc, sync::Arc};

use fuju::Size;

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

use resvg::usvg::{self, fontdb};

pub(crate) fn rasterize(svg: &[u8], scale: f32) -> Result<(crate::scene::Frames, Size), String> {
    static OPTIONS: std::sync::LazyLock<usvg::Options<'static>> =
        std::sync::LazyLock::new(|| options(fonts()));
    let tree = usvg::Tree::from_data(svg, &OPTIONS).map_err(|error| error.to_string())?;
    let natural = tree.size();
    let factor = scale
        .min(8192. / natural.width())
        .min(8192. / natural.height())
        .min((MAX_PIXELS / (natural.width() * natural.height())).sqrt());
    let width = (natural.width() * factor).max(1.).round() as u32;
    let height = (natural.height() * factor).max(1.).round() as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height).ok_or("invalid SVG size")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(
            width as f32 / natural.width(),
            height as f32 / natural.height(),
        ),
        &mut pixmap.as_mut(),
    );
    let mut pixels = pixmap.take();
    for rgba in pixels.as_chunks_mut::<4>().0 {
        let a = u32::from(rgba[3]);
        if a > 0 && a < 255 {
            for channel in &mut rgba[..3] {
                *channel = ((u32::from(*channel) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    let image = fuju::Image::rgba(width, height, pixels)?;
    Ok((
        crate::scene::Frames::still(image),
        Size::new(width as f32 / scale, height as f32 / scale),
    ))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn fonts() -> fontdb::Database {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    load_ui_fonts(&mut db);
    db
}

#[cfg(not(target_os = "ios"))]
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

fn options(db: fontdb::Database) -> usvg::Options<'static> {
    let default_family = db
        .query(&fontdb::Query {
            families: &[fontdb::Family::SansSerif],
            ..Default::default()
        })
        .and_then(|id| db.face(id))
        .and_then(|face| face.families.first().map(|(name, _)| name.clone()))
        .unwrap_or_else(|| "sans-serif".to_owned());
    let default_font_selector = usvg::FontResolver::default_font_selector();
    let select_font = Box::new(move |font: &usvg::Font, db: &mut Arc<fontdb::Database>| {
        default_font_selector(font, db).or_else(|| {
            db.query(&fontdb::Query {
                families: &[fontdb::Family::SansSerif],
                ..Default::default()
            })
            .or_else(|| db.faces().next().map(|face| face.id))
        })
    });
    usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _| None),
            ..Default::default()
        },
        font_family: default_family,
        fontdb: Arc::new(db),
        font_resolver: usvg::FontResolver {
            select_font,
            select_fallback: usvg::FontResolver::default_fallback_selector(),
        },
        ..Default::default()
    }
}

#[cfg(target_os = "android")]
fn fonts() -> fontdb::Database {
    let mut db = fontdb::Database::new();
    for dir in ["/system/fonts", "/product/fonts", "/system_ext/fonts"] {
        db.load_fonts_dir(dir);
    }
    load_ui_fonts(&mut db);
    set_generic_families(&mut db);
    db
}

#[cfg(target_os = "ios")]
fn fonts() -> fontdb::Database {
    let mut db = fontdb::Database::new();
    // upstream: #1242
    db.load_font_data(crate::assets::NOTO_SANS_SC.to_vec());
    db.load_system_fonts();
    db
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
    let tree = usvg::Tree::from_str(&svg, &options(db)).unwrap();
    let [usvg::Node::Text(text)] = tree.root().children() else {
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
