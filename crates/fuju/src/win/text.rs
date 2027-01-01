use crate::{
    Color, Draw, Font, Paint, Rect, TextMetrics, TextSystem,
    instances::{Instances, atlas::*},
};
use std::{collections::HashMap, ffi::c_void, mem::ManuallyDrop};
use unicode_segmentation::UnicodeSegmentation;
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, E_POINTER},
        Graphics::DirectWrite::*,
    },
    core::{BOOL, HSTRING, IUnknown, Interface, Ref, Result, implement, w},
};

/// DirectWrite layout and hit testing, in logical pixels.
#[derive(Clone)]
pub struct Fonts(IDWriteFactory2, Option<std::rc::Rc<FontFiles>>);

struct FontFiles {
    collection: IDWriteFontCollection,
    // Keep the registered loader until all copies of the collection go away.
    _registration: Registration,
}

struct Registration(IDWriteFactory5, IDWriteInMemoryFontFileLoader);

impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.UnregisterFontFileLoader(&self.1);
        }
    }
}

impl Default for Fonts {
    fn default() -> Self {
        Self::new().expect("DirectWrite unavailable")
    }
}

impl Fonts {
    fn new() -> Result<Self> {
        unsafe {
            DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).map(|factory| Self(factory, None))
        }
    }

    /// Combine in-memory application fonts and the system collection.
    pub fn with_faces(faces: &[crate::Typeface]) -> std::result::Result<Self, String> {
        Self::load(faces).map_err(|e| format!("DirectWrite could not load application fonts: {e}"))
    }

    fn load(faces: &[crate::Typeface]) -> Result<Self> {
        let mut fonts = Self::new()?;
        if !faces.is_empty() {
            let factory: IDWriteFactory5 = fonts.0.cast()?;
            unsafe {
                let loader = factory.CreateInMemoryFontFileLoader()?;
                factory.RegisterFontFileLoader(&loader)?;
                let registered = Registration(factory, loader);
                let builder = registered.0.CreateFontSetBuilder()?;
                for face in faces {
                    let bytes = face.bytes();
                    // No owner object requests DirectWrite's copy of the data.
                    let file = registered.1.CreateInMemoryFontFileReference(
                        &fonts.0,
                        bytes.as_ptr().cast(),
                        bytes.len() as u32,
                        None,
                    )?;
                    builder.AddFontFile(&file)?;
                }
                builder.AddFontSet(&registered.0.GetSystemFontSet()?)?;
                let set = builder.CreateFontSet()?;
                let collection = registered.0.CreateFontCollectionFromFontSet(&set)?.cast()?;
                fonts.1 = Some(std::rc::Rc::new(FontFiles {
                    collection,
                    _registration: registered,
                }));
            }
        }
        Ok(fonts)
    }

    fn layout(&self, text: &str, font: &Font) -> Result<(IDWriteTextLayout, DWRITE_LINE_METRICS)> {
        let family = if font.family.is_empty() {
            "Segoe UI"
        } else {
            font.family.as_ref()
        };
        let style = if font.italic {
            DWRITE_FONT_STYLE_ITALIC
        } else {
            DWRITE_FONT_STYLE_NORMAL
        };
        let utf16: Vec<_> = text.encode_utf16().collect();
        let mut line = [DWRITE_LINE_METRICS::default()];
        unsafe {
            let format = self.0.CreateTextFormat(
                &HSTRING::from(family),
                self.1.as_ref().map(|data| &data.collection),
                DWRITE_FONT_WEIGHT(font.weight as i32),
                style,
                DWRITE_FONT_STRETCH_NORMAL,
                if font.size.is_finite() && font.size > 0. {
                    font.size
                } else {
                    14.
                },
                w!(""),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let layout = self
                .0
                .CreateTextLayout(&utf16, &format, 16_777_216., 16_777_216.)?;
            if !font.features.is_empty() && !utf16.is_empty() {
                let typography = self.0.CreateTypography()?;
                for feature in font.features.iter() {
                    typography.AddFontFeature(DWRITE_FONT_FEATURE {
                        nameTag: DWRITE_FONT_FEATURE_TAG(u32::from_le_bytes(feature.tag)),
                        parameter: feature.value,
                    })?;
                }
                layout.SetTypography(
                    &typography,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: utf16.len() as u32,
                    },
                )?;
            }
            if !font.fallbacks.is_empty() {
                let names: Vec<_> = font
                    .fallbacks
                    .iter()
                    .filter(|s| !s.is_empty())
                    .map(|n| HSTRING::from(n.as_ref()))
                    .collect();
                let ptrs: Vec<_> = names.iter().map(|n| n.as_ptr()).collect();
                if !ptrs.is_empty() {
                    let builder = self.0.CreateFontFallbackBuilder()?;
                    builder.AddMapping(
                        &[DWRITE_UNICODE_RANGE {
                            first: 0,
                            last: 0x10ffff,
                        }],
                        &ptrs,
                        self.1.as_ref().map(|data| &data.collection),
                        None,
                        None,
                        1.,
                    )?;
                    builder.AddMappings(&self.0.GetSystemFontFallback()?)?;
                    layout
                        .cast::<IDWriteTextLayout2>()?
                        .SetFontFallback(&builder.CreateFontFallback()?)?;
                }
            }
            let mut count = 0;
            // Explicit Unicode separators can force multiple lines even
            // with wrapping disabled. Preserve the first line's baseline.
            if let Err(error) = layout.GetLineMetrics(Some(&mut line), &mut count) {
                if count < 2 {
                    return Err(error);
                }
                let mut all = vec![DWRITE_LINE_METRICS::default(); count as usize];
                layout.GetLineMetrics(Some(&mut all), &mut count)?;
                line[0] = all[0];
            }
            Ok((layout, line[0]))
        }
    }

    fn width(layout: &IDWriteTextLayout) -> Result<f32> {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut metrics)? }
        Ok(metrics.widthIncludingTrailingWhitespace)
    }

    fn metrics(&self, text: &str, font: &Font) -> Result<TextMetrics> {
        let (layout, line) = self.layout(text, font)?;
        let mut carets = Vec::new();
        let mut utf16 = 0;
        let mut hit = Default::default();
        let mut y = 0.;
        for (i, g) in text.grapheme_indices(true) {
            let mut x = 0.;
            unsafe { layout.HitTestTextPosition(utf16, false, &mut x, &mut y, &mut hit)? }
            carets.push((i, x));
            utf16 += g.encode_utf16().count() as u32;
        }
        let mut end = 0.;
        if utf16 != 0 {
            unsafe { layout.HitTestTextPosition(utf16 - 1, true, &mut end, &mut y, &mut hit)? }
        }
        carets.push((text.len(), end));
        Ok(TextMetrics {
            width: Self::width(&layout)?,
            ascent: line.baseline,
            descent: line.height - line.baseline,
            carets,
        })
    }
}

impl TextSystem for Fonts {
    fn advance(&self, text: &str, font: &Font) -> f32 {
        self.layout(text, font)
            .and_then(|(layout, _)| Self::width(&layout))
            .expect("DirectWrite layout failed")
    }

    fn measure(&self, text: &str, font: &Font) -> TextMetrics {
        self.metrics(text, font).expect("DirectWrite layout failed")
    }
}

struct Glyph {
    face: IDWriteFontFace,
    id: u16,
    size: f32,
    x: f32,
    y: f32,
    color: Option<Color>,
}

#[implement(IDWriteTextRenderer)]
struct Collector(IDWriteFactory2);

#[allow(non_snake_case)]
impl IDWritePixelSnapping_Impl for Collector_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const c_void) -> Result<BOOL> {
        Ok(true.into())
    }
    fn GetCurrentTransform(&self, _: *const c_void, m: *mut DWRITE_MATRIX) -> Result<()> {
        if m.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe {
            *m = DWRITE_MATRIX {
                m11: 1.,
                m22: 1.,
                ..Default::default()
            }
        };
        Ok(())
    }
    fn GetPixelsPerDip(&self, _: *const c_void) -> Result<f32> {
        Ok(1.)
    }
}

// The callback is synchronous. Copy offsets and retain faces, since all
// pointers in the run cease to be valid as soon as DrawGlyphRun returns.
fn collect(
    output: &mut Vec<Glyph>,
    run: &DWRITE_GLYPH_RUN,
    mut x: f32,
    y: f32,
    color: Option<Color>,
) -> Result<()> {
    let face = run.fontFace.as_ref().ok_or(E_POINTER)?;
    if run.glyphIndices.is_null() {
        return Err(E_POINTER.into());
    }
    // A color layer may omit advances when they equal the font's design
    // widths. In that case the em scale belongs to the layer's fallback face.
    let mut metrics = DWRITE_FONT_METRICS::default();
    if run.glyphAdvances.is_null() {
        unsafe { face.GetMetrics(&mut metrics) };
    }
    let rtl = run.bidiLevel & 1 != 0;
    for i in 0..run.glyphCount as usize {
        let (id, advance, delta) = unsafe {
            (
                *run.glyphIndices.add(i),
                if run.glyphAdvances.is_null() {
                    let mut design = DWRITE_GLYPH_METRICS::default();
                    face.GetDesignGlyphMetrics(run.glyphIndices.add(i), 1, &mut design, false)?;
                    design.advanceWidth as f32 * run.fontEmSize
                        / f32::from(metrics.designUnitsPerEm.max(1))
                } else {
                    *run.glyphAdvances.add(i)
                },
                if run.glyphOffsets.is_null() {
                    DWRITE_GLYPH_OFFSET::default()
                } else {
                    *run.glyphOffsets.add(i)
                },
            )
        };
        if rtl {
            x -= advance
        }
        output.push(Glyph {
            face: face.clone(),
            id,
            size: run.fontEmSize,
            x: x + if rtl {
                -delta.advanceOffset
            } else {
                delta.advanceOffset
            },
            y: y - delta.ascenderOffset,
            color,
        });
        if !rtl {
            x += advance
        }
    }
    Ok(())
}

#[allow(non_snake_case)]
impl IDWriteTextRenderer_Impl for Collector_Impl {
    fn DrawGlyphRun(
        &self,
        ctx: *const c_void,
        x: f32,
        y: f32,
        mode: DWRITE_MEASURING_MODE,
        raw: *const DWRITE_GLYPH_RUN,
        desc: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        // Only Shaper::shape constructs this private renderer and passes a
        // mutable vector as its drawing context. No pointer escapes the call.
        let output = unsafe { (ctx as *mut Vec<Glyph>).as_mut() }.ok_or(E_POINTER)?;
        let run = unsafe { raw.as_ref() }.ok_or(E_POINTER)?;
        if let Ok(layers) = unsafe {
            self.0
                .TranslateColorGlyphRun(x, y, run, Some(desc), mode, None, 0)
        } {
            while unsafe { layers.MoveNext()? }.as_bool() {
                let layer = unsafe { &*layers.GetCurrentRun()? };
                let c = layer.runColor;
                let byte = |v: f32| (v * 255.).round() as u8;
                let ink = (layer.paletteIndex != u16::MAX)
                    .then(|| Color::rgba(byte(c.r), byte(c.g), byte(c.b), byte(c.a)));
                collect(
                    output,
                    &layer.glyphRun,
                    layer.baselineOriginX,
                    layer.baselineOriginY,
                    ink,
                )?;
            }
            Ok(())
        } else {
            collect(output, run, x, y, None)
        }
    }

    // Only plain text is passed to this collector. Decorations and inline
    // objects, when present, are separate primitives in the scene.
    fn DrawUnderline(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_UNDERLINE,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
    fn DrawStrikethrough(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_STRIKETHROUGH,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
    fn DrawInlineObject(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: Ref<IDWriteInlineObject>,
        _: BOOL,
        _: BOOL,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }
}

use crate::text::RunKey;

pub(super) struct Shaper {
    fonts: Fonts,
    collector: IDWriteTextRenderer,
    cache: crate::instances::runs::Runs<Glyph>,
    // The atlas uses the COM address as a key. Keep a reference even when
    // the last shaped line using that face has been evicted.
    atlas_faces: HashMap<usize, IDWriteFontFace>,
}

impl Shaper {
    pub fn new() -> Result<Self> {
        Ok(Self::with_fonts(Fonts::new()?))
    }

    pub fn with_fonts(fonts: Fonts) -> Self {
        let collector = Collector(fonts.0.clone()).into();
        Self {
            fonts,
            collector,
            cache: Default::default(),
            atlas_faces: HashMap::new(),
        }
    }

    pub fn reset_if_full(&mut self) -> bool {
        if self.atlas_faces.len() > 512 {
            self.atlas_faces.clear();
            return true;
        }
        false
    }

    pub fn encode<D: Device>(
        &mut self,
        device: &D,
        atlas: &mut Atlas<D::Texture>,
        list: &mut Instances,
        draw: &Draw,
        clip: u32,
    ) -> std::result::Result<(), String> {
        let Paint::Text {
            origin,
            text,
            font,
            color,
            ..
        } = &draw.paint
        else {
            unreachable!()
        };
        let key = RunKey::new(text, font);
        let glyphs = self.cache.try_shape(key, || {
            let (layout, line) = self.fonts.layout(text, font).map_err(|e| e.to_string())?;
            let mut glyphs = Vec::<Glyph>::new();
            unsafe {
                layout.Draw(
                    Some((&raw mut glyphs).cast()),
                    &self.collector,
                    0.,
                    -line.baseline,
                )
            }
            .map_err(|e| e.to_string())?;
            Ok::<_, String>(glyphs)
        })?;
        let (clip, scale, offset) = glyph_space(list, clip);
        let visible = pen_range(draw, origin.x, font.size);
        for g in glyphs {
            if !visible.contains(&g.x) {
                continue;
            }
            let (x, sx) = quarter((origin.x + g.x) * scale + offset.x);
            let (y, sy) = quarter((origin.y + g.y) * scale + offset.y);
            let size = g.size * scale;
            let face = g.face.as_raw() as usize;
            let key = GlyphKey {
                face,
                glyph: g.id,
                scale: size.to_bits(),
                x: sx,
                y: sy,
                ink: 0,
            };
            let tile = atlas.glyph(key, |a| {
                self.atlas_faces
                    .entry(face)
                    .or_insert_with(|| g.face.clone());
                let (bounds, coverage) =
                    raster(&self.fonts.0, g, size, sx, sy).map_err(|e| e.to_string())?;
                if coverage.is_empty() {
                    return Ok(None);
                }
                a.upload(
                    device,
                    bounds.width as u32,
                    bounds.height as u32,
                    false,
                    &coverage,
                    bounds.origin(),
                )
                .map(Some)
            })?;
            let Some(tile) = tile else { continue };
            let rect = Rect::new(
                x + tile.offset.x,
                y + tile.offset.y,
                tile.rect.width,
                tile.rect.height,
            );
            let (ink, opacity) = match g.color {
                Some(c) => (c, draw.opacity * f32::from(color.a) / 255.),
                None => (*color, draw.opacity),
            };
            list.mask(clip, rect, tile.texture, tile.rect, ink, opacity);
        }
        Ok(())
    }

    pub fn correction(&self) -> (f32, [f32; 4]) {
        let Ok(params) = (unsafe { self.fonts.0.CreateRenderingParams() })
            .and_then(|p| p.cast::<IDWriteRenderingParams1>())
        else {
            return (0., [0.; 4]);
        };
        let (contrast, gamma) =
            unsafe { (params.GetGrayscaleEnhancedContrast(), params.GetGamma()) };
        // Fuju GlyphCorrection / DWrite_GetGammaRatios, gamma 1.0 to 2.2.
        let table = [
            [0.0000, 0.0000, 0.0000, 0.0000],
            [0.0166, -0.0807, 0.2227, -0.0751],
            [0.0350, -0.1760, 0.4325, -0.1370],
            [0.0543, -0.2821, 0.6302, -0.1876],
            [0.0739, -0.3963, 0.8167, -0.2287],
            [0.0933, -0.5161, 0.9926, -0.2616],
            [0.1121, -0.6395, 1.1588, -0.2877],
            [0.1300, -0.7649, 1.3159, -0.3080],
            [0.1469, -0.8911, 1.4644, -0.3234],
            [0.1627, -1.0170, 1.6051, -0.3347],
            [0.1773, -1.1420, 1.7385, -0.3426],
            [0.1908, -1.2652, 1.8650, -0.3476],
            [0.2031, -1.3864, 1.9851, -0.3501],
        ];
        let mut g = table[((gamma * 10.).round() as usize).clamp(10, 22) - 10];
        for (i, v) in g.iter_mut().enumerate() {
            *v *= if i % 2 == 0 {
                65536. / (255. * 255.)
            } else {
                256. / 255.
            }
        }
        (contrast.max(0.), g)
    }
}

fn raster(
    factory: &IDWriteFactory2,
    g: &Glyph,
    size: f32,
    sx: u8,
    sy: u8,
) -> Result<(Rect, Vec<u8>)> {
    let zero = 0.;
    let mut run = DWRITE_GLYPH_RUN {
        fontFace: ManuallyDrop::new(Some(g.face.clone())),
        fontEmSize: size,
        glyphCount: 1,
        glyphIndices: &g.id,
        glyphAdvances: &zero,
        ..Default::default()
    };
    // DirectWrite owns the analysis. The one COM reference added to the input
    // ABI struct must be released on both the failure and success paths.
    let analysis = unsafe {
        factory.CreateGlyphRunAnalysis(
            &run,
            None,
            DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
            DWRITE_MEASURING_MODE_NATURAL,
            DWRITE_GRID_FIT_MODE_DISABLED,
            DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
            f32::from(sx) * 0.25,
            f32::from(sy) * 0.25,
        )
    };
    unsafe { ManuallyDrop::drop(&mut run.fontFace) };
    let analysis = analysis?;
    let texture = DWRITE_TEXTURE_ALIASED_1x1;
    let mut r = unsafe { analysis.GetAlphaTextureBounds(texture)? };
    if r.right <= r.left || r.bottom <= r.top {
        return Ok((Rect::default(), vec![]));
    }
    if r.right.abs_diff(r.left) > 8192 || r.bottom.abs_diff(r.top) > 8192 {
        return Err(E_INVALIDARG.into());
    }
    // Transparent gutter for samples under rotated or scaled transforms.
    r.left -= 1;
    r.top -= 1;
    r.right += 1;
    r.bottom += 1;
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let mut data = vec![0; (w * h) as usize];
    unsafe { analysis.CreateAlphaTexture(texture, &r, &mut data)? };
    Ok((
        Rect::new(r.left as f32, r.top as f32, w as f32, h as f32),
        data,
    ))
}

#[test]
fn the_layout_keeps_its_application_collection_and_opentype_settings() {
    let path = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap())
        .join("Fonts")
        .join("arial.ttf");
    let face = crate::Typeface::parse(std::fs::read(path).unwrap()).unwrap();
    let request = face
        .at(15.)
        .with_fallbacks(["Segoe UI Symbol"])
        .with_features([crate::FontFeature::TABULAR_NUMBERS]);
    let fonts = Fonts::with_faces(&[face]).unwrap();
    let shaper = Shaper::with_fonts(fonts.clone());
    drop(fonts);
    let (layout, _) = shaper.fonts.layout("1234", &request).unwrap();
    let mut used = None;
    let mut typography = None;
    unsafe {
        layout.GetFontCollection(0, &mut used, None).unwrap();
        layout.GetTypography(0, &mut typography, None).unwrap();
        let entry = typography.unwrap().GetFontFeature(0).unwrap();
        assert_eq!(entry.nameTag.0.to_le_bytes(), *b"tnum");
        assert_eq!(entry.parameter, 1);
    }
    assert_eq!(
        used.as_ref(),
        Some(&shaper.fonts.1.as_ref().unwrap().collection)
    );
}
