use super::{Metrics, Owned, Slice, fj_apple_svg_face, fj_apple_svg_outline};
use kurbo::BezPath;
use resvg::usvg::{self, fontdb, roxmltree};
use std::{
    collections::BTreeSet,
    ffi::c_void,
    sync::{Arc, LazyLock},
};
use unicode_script::{Script, UnicodeScript};
use write_fonts::{
    FontBuilder,
    tables::{
        cmap::Cmap,
        glyf::{GlyfLocaBuilder, Glyph, SimpleGlyph},
        head::Head,
        hhea::Hhea,
        hmtx::{Hmtx, LongMetric},
        maxp::Maxp,
    },
    types::GlyphId,
};

const EM: u16 = 2048;

pub(crate) fn fallback<'a>(doc: &'a roxmltree::Document<'_>) -> usvg::FallbackSelectionFn<'a> {
    let chars = LazyLock::new(move || {
        doc.descendants()
            .filter(|node| {
                node.is_text()
                    && node.parent_element().is_some_and(|element| {
                        matches!(
                            element.tag_name().name(),
                            "text" | "tspan" | "textPath" | "a"
                        )
                    })
            })
            .filter_map(|node| node.text())
            .flat_map(str::chars)
            .filter(|c| !c.is_ascii())
            .collect::<BTreeSet<_>>()
    });
    let select = usvg::FontResolver::default_fallback_selector();
    Box::new(move |c, used, db| {
        let file = |db: &mut Arc<fontdb::Database>| {
            let id = select(c, used, db)?;
            (db.face(id)?.post_script_name != "LastResort").then_some(id)
        };
        let system = |db: &mut Arc<fontdb::Database>| {
            if c.is_ascii() || !chars.contains(&c) {
                return None;
            }
            resolve(c, &chars, used, db)
        };
        match c.script() {
            Script::Han
            | Script::Hiragana
            | Script::Katakana
            | Script::Bopomofo
            | Script::Hangul => system(db).or_else(|| file(db)),
            _ => file(db).or_else(|| system(db)),
        }
    })
}

fn resolve(
    c: char,
    chars: &BTreeSet<char>,
    used: &[fontdb::ID],
    db: &mut Arc<fontdb::Database>,
) -> Option<fontdb::ID> {
    let base = db.face(*used.first()?)?;
    let mut metrics = Metrics::default();
    let mut name = [0; 256];
    // SAFETY: Core Text borrows the sample and writes to caller-owned buffers
    // synchronously. A non-null return transfers one retain to Owned.
    let raw = unsafe {
        fj_apple_svg_face(
            Slice::new(c.encode_utf8(&mut [0; 4]).as_bytes()),
            base.weight.0,
            base.style != fontdb::Style::Normal,
            EM.into(),
            &mut metrics,
            name.as_mut_ptr(),
            name.len(),
        )
    };
    if raw.is_null() {
        return None;
    }
    let face = Owned(raw);
    let name = std::ffi::CStr::from_bytes_until_nul(&name)
        .ok()?
        .to_str()
        .ok()?;
    if name == "LastResort" {
        return None;
    }
    if let Some(existing) = db
        .faces()
        .find(|f| matches!(f.source, fontdb::Source::Binary(_)) && f.post_script_name == name)
    {
        return (!used.contains(&existing.id)).then_some(existing.id);
    }
    let bytes = outlines(&face, metrics, chars, c)?;
    let info = fontdb::FaceInfo {
        id: fontdb::ID::dummy(),
        source: fontdb::Source::Binary(Arc::new(bytes)),
        index: 0,
        families: vec![(name.into(), fontdb::Language::English_UnitedStates)],
        post_script_name: name.into(),
        style: base.style,
        weight: base.weight,
        stretch: base.stretch,
        monospaced: false,
    };
    Some(Arc::make_mut(db).push_face_info(info))
}

fn outlines(
    face: &Owned,
    metrics: Metrics,
    chars: &BTreeSet<char>,
    needed: char,
) -> Option<Vec<u8>> {
    let mut paths = GlyfLocaBuilder::new();
    paths.add_glyph(&Glyph::Empty).ok()?;
    let mut widths = vec![LongMetric::new(0, 0)];
    let mut mappings = Vec::new();
    for &c in chars {
        let mut path = BezPath::new();
        // SAFETY: The retained face and UTF-16 scalar stay live until all callbacks
        // have returned. The callback has exclusive use of this path for that call.
        let advance = unsafe {
            fj_apple_svg_outline(
                face.0,
                Slice::new(c.encode_utf16(&mut [0; 2])),
                (&raw mut path).cast(),
                append,
            )
        };
        if advance <= 0. {
            continue;
        }
        let Ok(glyph) = SimpleGlyph::from_bezpath(&path) else {
            continue;
        };
        paths.add_glyph(&glyph).ok()?;
        mappings.push((c, GlyphId::new(widths.len() as u32)));
        widths.push(LongMetric::new(advance.round() as u16, glyph.bbox.x_min));
    }
    if !mappings.iter().any(|&(c, _)| c == needed) {
        return None;
    }
    let count = u16::try_from(widths.len()).ok()?;
    let (glyf, loca, format) = paths.build();
    let head = Head {
        units_per_em: EM,
        index_to_loc_format: format as i16,
        ..Default::default()
    };
    let hhea = Hhea {
        ascender: (metrics.ascent.round() as i16).into(),
        descender: ((-metrics.descent).round() as i16).into(),
        number_of_h_metrics: count,
        ..Default::default()
    };
    let mut font = FontBuilder::new();
    font.add_table(&head).ok()?;
    font.add_table(&hhea).ok()?;
    font.add_table(&Maxp::new(count)).ok()?;
    font.add_table(&Cmap::from_mappings(mappings).ok()?).ok()?;
    font.add_table(&Hmtx::new(widths, Vec::new())).ok()?;
    font.add_table(&glyf).ok()?;
    font.add_table(&loca).ok()?;
    Some(font.build())
}

unsafe extern "C" fn append(context: *mut c_void, kind: u32, points: *const [f64; 2]) {
    // SAFETY: CGPathApplyWithBlock supplies the point count for each element kind
    // (0, 1, 2 or 3). CGPoint is two doubles on the supported Apple targets.
    unsafe {
        let path = &mut *context.cast::<BezPath>();
        let point = |i| {
            let [x, y] = *points.add(i);
            kurbo::Point::new(x, y)
        };
        match kind {
            0 => path.move_to(point(0)),
            1 => path.line_to(point(0)),
            2 => path.quad_to(point(0), point(1)),
            3 => {
                if let Some(start) = path.elements().last().and_then(|el| el.end_point()) {
                    let curve = kurbo::CubicBez::new(start, point(0), point(1), point(2));
                    for (_, _, quad) in curve.to_quads(0.5) {
                        path.quad_to(quad.p1, quad.p2);
                    }
                }
            }
            4 => path.close_path(),
            _ => {}
        }
    }
}
