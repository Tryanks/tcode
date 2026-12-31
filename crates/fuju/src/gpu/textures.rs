//! Cache exactly the resources referenced by the current frame. A shared image
//! is uploaded once even when many rows draw it. Text and path rasters can move
//! without re-rasterizing and are invalidated when the scale changes.
use super::{Pipeline, data};
use crate::{Color, Draw, Image, NodeId, Paint, PortableFonts, Rect, instances::Instances};
use std::{collections::HashMap, sync::Arc};
use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindingResource, Device, FilterMode, Queue,
    Sampler, SamplerDescriptor, TextureFormat,
};

#[derive(PartialEq, Eq, Hash)]
enum Key {
    Image(usize, u32, u32),
    Run {
        text: Arc<str>,
        family: Arc<str>,
        weight: u16,
        size: u32,
        italic: bool,
        color: Color,
        scale: u32,
    },
    Path(NodeId, u32),
}

struct Item {
    binding: BindGroup,
    // Holding the image keeps the address in the image key unique. Retain
    // path geometry to compare against the next use of the same node slot.
    source: Option<Paint>,
    scale: f32,
    rect: Rect,
    texels: Rect,
    index: Option<u32>,
}

pub(super) struct Textures {
    sampler: Sampler,
    fonts: PortableFonts,
    items: HashMap<Key, Item>,
    paths: HashMap<NodeId, u32>,
    pub groups: Vec<BindGroup>,
}

impl Textures {
    pub fn new(device: &Device, fonts: PortableFonts) -> Self {
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Fuju image filtering"),
            min_filter: FilterMode::Linear,
            mag_filter: FilterMode::Linear,
            ..Default::default()
        });
        Self {
            sampler,
            fonts,
            items: HashMap::new(),
            paths: HashMap::new(),
            groups: vec![],
        }
    }

    pub fn prepare(
        &mut self,
        (device, queue): (&Device, &Queue),
        pipelines: &[Pipeline; 4],
        scene: &crate::Scene,
        instances: &mut Instances,
    ) -> Result<(), String> {
        self.paths.clear();
        self.groups.clear();
        for draw in &scene.items {
            if draw.opacity <= 0. || draw.clip.is_empty() {
                continue;
            }
            let clip = instances.clip(draw);
            let transform = instances.clips[clip as usize];
            if transform.bounds[2] <= 0. || instances.shape(clip, draw) {
                continue;
            }
            let [a, b, c, d] = transform.transform;
            let scale = a.hypot(b).max(c.hypot(d)).clamp(0.001, 64.);
            let key = match &draw.paint {
                Paint::Image { image, rect, .. } | Paint::ImageRegion { image, rect, .. }
                    if !rect.is_empty() && image.is_valid() =>
                {
                    Key::Image(image.pixels.as_ptr() as usize, image.width, image.height)
                }
                Paint::Text {
                    text, font, color, ..
                } => Key::Run {
                    text: text.clone(),
                    family: font.family.clone(),
                    weight: font.weight,
                    size: font.size.to_bits(),
                    italic: font.italic,
                    color: *color,
                    scale: scale.to_bits(),
                },
                Paint::Path { .. } | Paint::Vector(_) => {
                    let occurrence = self.paths.entry(draw.node).or_default();
                    *occurrence += 1;
                    Key::Path(draw.node, *occurrence)
                }
                _ => continue,
            };
            let item = if let Some(item) = self.items.get_mut(&key)
                && (!matches!(key, Key::Path(..))
                    || item.scale == scale && item.source.as_ref() == Some(&draw.paint))
            {
                item
            } else {
                let Some(item) = self.upload(device, queue, pipelines, draw, scale)? else {
                    continue;
                };
                self.items.entry(key).insert_entry(item).into_mut()
            };
            let texture = *item.index.get_or_insert_with(|| {
                self.groups.push(item.binding.clone());
                (self.groups.len() - 1) as u32
            });
            match &draw.paint {
                Paint::ImageRegion { .. } => {
                    instances.image_region(draw, clip, texture, item.texels)
                }
                Paint::Image { rect, radius, .. } => instances.sprite(
                    clip,
                    *rect,
                    texture,
                    item.texels,
                    *radius,
                    Color::WHITE,
                    draw.opacity,
                    true,
                ),
                Paint::Text { origin, .. } => instances.sprite(
                    clip,
                    item.rect.offset(*origin),
                    texture,
                    item.texels,
                    0.,
                    Color::WHITE,
                    draw.opacity,
                    true,
                ),
                Paint::Vector(_) => instances.sprite(
                    clip,
                    item.rect,
                    texture,
                    item.texels,
                    0.,
                    Color::WHITE,
                    draw.opacity,
                    true,
                ),
                Paint::Path { color, .. } => {
                    instances.mask(clip, item.rect, texture, item.texels, *color, draw.opacity)
                }
                _ => unreachable!(),
            }
        }
        self.items.retain(|_, v| v.index.take().is_some());
        Ok(())
    }

    fn upload(
        &self,
        device: &Device,
        queue: &Queue,
        pipelines: &[Pipeline; 4],
        draw: &Draw,
        scale: f32,
    ) -> Result<Option<Item>, String> {
        let (result, mask, retain) = match &draw.paint {
            Paint::Text {
                font, text, color, ..
            } => (self.fonts.raster(text, font, scale, *color), false, false),
            Paint::Image { image, .. } | Paint::ImageRegion { image, .. } => {
                (Some((Rect::default(), image.clone())), false, true)
            }
            Paint::Vector(v) => {
                let Some((rect, pix)) = v.pixmap(scale) else {
                    return Ok(None);
                };
                let image = Image::rgba(pix.width(), pix.height(), pix.take())?;
                (Some((rect, image)), false, true)
            }
            Paint::Path { path, stroke, .. } => {
                (crate::rasterize_path(path, *stroke, scale), true, true)
            }
            _ => unreachable!(),
        };
        let Some((rect, mut image)) = result else {
            return Ok(None);
        };
        // Oversized images are filtered by fit_texture, so premultiply
        // before that resize as well as before GPU sampling.
        if !mask && !matches!(draw.paint, Paint::Vector(_)) {
            crate::instances::premultiply(Arc::make_mut(&mut image.pixels));
        }
        let max = device.limits().max_texture_dimension_2d;
        let image = fit_texture(image, max)?;
        let width = image.width;
        let height = image.height;
        let format = if mask {
            TextureFormat::R8Unorm
        } else {
            TextureFormat::Rgba8Unorm
        };
        let texture = data::texture(device, width, height, format);
        if mask {
            let bytes: Vec<_> = image
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .map(|rgba| rgba[3])
                .collect();
            data::upload(queue, &texture, 0, width, height, 1, &bytes);
        } else {
            data::upload(queue, &texture, 0, width, height, 4, &image.pixels);
        }
        let view = texture.create_view(&Default::default());
        let entries = [
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(&view),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(&self.sampler),
            },
        ];
        let pipe = &pipelines[if mask { 1 } else { 3 }];
        let binding = device.create_bind_group(&BindGroupDescriptor {
            label: Some("Fuju sampled texture"),
            layout: &pipe.pipeline.get_bind_group_layout(1),
            entries: &entries[..if mask { 1 } else { 2 }],
        });
        Ok(Some(Item {
            binding,
            scale,
            rect,
            source: retain.then(|| draw.paint.clone()),
            index: None,
            texels: Rect::new(0., 0., width as f32, height as f32),
        }))
    }
}

// A very long line or high-resolution image may exceed a mobile texture limit.
// Reduce only axes that exceed the limit. Its logical rectangle stays unchanged.
fn fit_texture(image: Image, max: u32) -> Result<Image, String> {
    let width = image.width.min(max);
    let height = image.height.min(max);
    if (width, height) == (image.width, image.height) {
        return Ok(image);
    }
    let original = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
        image.width,
        image.height,
        &image.pixels[..],
    )
    .ok_or("Invalid sprite")?;
    let resized = image::imageops::resize(
        &original,
        width,
        height,
        image::imageops::FilterType::Triangle,
    );
    Image::rgba(width, height, resized.into_raw())
}
