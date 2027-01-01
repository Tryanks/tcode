//! Shape at the same logical scale as layout. Upload only glyphs near
//! the current clip, even if a single line spans many screens.
use super::textures::Page;
use crate::{
    Color, Draw, Paint, Point, PortableFonts, Rect,
    instances::{
        Instances,
        atlas::{Atlas, Device, glyph_space, pen_range},
        premultiply,
    },
    text::RunKey,
};
use cosmic_text::{CacheKey, CacheKeyFlags, LayoutGlyph, SwashCache, SwashContent};
use std::collections::HashMap;
use swash::scale::Source;

pub(super) struct Shaper {
    fonts: PortableFonts,
    swash: SwashCache,
    runs: HashMap<RunKey, Vec<LayoutGlyph>>,
    count: usize,
}

impl Shaper {
    pub fn new(fonts: PortableFonts) -> Self {
        Self {
            fonts,
            swash: SwashCache::new(),
            runs: HashMap::new(),
            count: 0,
        }
    }

    pub fn begin(&mut self) {
        if self.runs.len() > 4096 || self.count > 128 * 1024 {
            self.runs.clear();
            self.count = 0;
        }
    }

    pub fn encode(
        &mut self,
        pages: &impl Device<Texture = Page>,
        atlas: &mut Atlas<Page>,
        list: &mut Instances,
        draw: &Draw,
        clip: u32,
    ) -> Result<(), String> {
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
        let glyphs = self.runs.entry(RunKey::new(text, font)).or_insert_with(|| {
            let run = self
                .fonts
                .buffer(text, font, 1.)
                .and_then(|buf| buf.layout_runs().next().map(|run| run.glyphs.to_vec()))
                .unwrap_or_default();
            self.count += run.len();
            run
        });
        let visible = pen_range(draw, origin.x, font.size);
        let (clip, scale, offset) = glyph_space(list, clip);
        for g in glyphs {
            if !visible.contains(&g.x) {
                continue;
            }
            // The outline's Y axis points up. Negate before binning so
            // a downward fractional movement shifts coverage down too.
            let px = (origin.x + g.x + g.font_size * g.x_offset) * scale + offset.x;
            let py = (origin.y + g.y - g.font_size * g.y_offset) * scale + offset.y;
            let (key, x, y) = CacheKey::new(
                g.font_id,
                g.glyph_id,
                g.font_size * scale,
                (px, -py),
                g.font_weight,
                g.cache_key_flags | CacheKeyFlags::DISABLE_HINTING,
            );
            let tile = atlas.glyph(key, |a| {
                let Some(mut image) = self
                    .swash
                    .get_image_uncached(&mut self.fonts.system.borrow_mut(), key)
                else {
                    return Ok(None);
                };
                let p = image.placement;
                if p.width == 0 || p.height == 0 {
                    return Ok(None);
                }
                let colored = match image.content {
                    SwashContent::Mask => false,
                    SwashContent::Color => {
                        // Layered outlines have already been composited.
                        if matches!(image.source, Source::ColorBitmap(_)) {
                            premultiply(&mut image.data);
                        }
                        true
                    }
                    SwashContent::SubpixelMask => return Err("Unexpected LCD glyph mask".into()),
                };
                a.upload(
                    pages,
                    p.width,
                    p.height,
                    colored,
                    &image.data,
                    Point::new(p.left as f32, -(p.top as f32)),
                )
                .map(Some)
            })?;
            let Some(tile) = tile else { continue };
            let rect = Rect::new(
                x as f32 + tile.offset.x,
                -(y as f32) + tile.offset.y,
                tile.rect.width,
                tile.rect.height,
            );
            if atlas.textures[tile.texture as usize].color {
                list.sprite(
                    clip,
                    rect,
                    tile.texture,
                    tile.rect,
                    0.,
                    Color::WHITE,
                    draw.opacity * f32::from(color.a) / 255.,
                    true,
                );
            } else {
                list.mask(clip, rect, tile.texture, tile.rect, *color, draw.opacity);
            }
        }
        Ok(())
    }
}
