//! Atlas pages share one texture binding across glyphs or images in a batch.
use super::{Pipeline, data, text::Shaper};
use crate::{
    PortableFonts, Scene, Size,
    instances::{Instances, atlas},
};
use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindingResource, Device, Extent3d, FilterMode,
    Origin3d, Queue, Sampler, SamplerDescriptor, TexelCopyBufferLayout, Texture, TextureFormat,
};

pub(super) struct Page {
    texture: Texture,
    group: BindGroup,
    pub color: bool,
}

struct Pages<'a> {
    device: &'a Device,
    pipelines: &'a [Pipeline; 4],
    sampler: &'a Sampler,
}

impl atlas::Device for Pages<'_> {
    type Texture = Page;
    fn texture(&self, width: u32, height: u32, color: bool) -> Result<Page, String> {
        let format = if color {
            TextureFormat::Rgba8Unorm
        } else {
            TextureFormat::R8Unorm
        };
        let texture = data::texture(self.device, width, height, format);
        let view = texture.create_view(&Default::default());
        let entries = [
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(&view),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(self.sampler),
            },
        ];
        let pipe = &self.pipelines[if color { 3 } else { 1 }];
        let group = self.device.create_bind_group(&BindGroupDescriptor {
            label: Some("Fuju atlas page"),
            layout: &pipe.pipeline.get_bind_group_layout(1),
            entries: &entries[..if color { 2 } else { 1 }],
        });
        Ok(Page {
            texture,
            group,
            color,
        })
    }

    fn max_edge(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d.min(16384)
    }

    // A large photo or path may exceed a mobile device's texture limit.
    // Preserve its logical rectangle when filtering the oversized axes.
    fn fit(
        &self,
        width: u32,
        height: u32,
        color: bool,
        bytes: &[u8],
    ) -> Result<(u32, u32, Vec<u8>), String> {
        let w = width.min(self.max_edge());
        let h = height.min(self.max_edge());
        let filter = image::imageops::FilterType::Triangle;
        let scaled = if color {
            let rgba = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(width, height, bytes)
                .ok_or("Invalid sprite")?;
            image::imageops::resize(&rgba, w, h, filter).into_raw()
        } else {
            let mask = image::ImageBuffer::<image::Luma<u8>, _>::from_raw(width, height, bytes)
                .ok_or("Invalid coverage mask")?;
            image::imageops::resize(&mask, w, h, filter).into_raw()
        };
        Ok((w, h, scaled))
    }
}

pub(super) struct Textures {
    sampler: Sampler,
    shaper: Shaper,
    pub(super) atlas: atlas::Atlas<Page>,
}

impl Textures {
    pub(super) fn set_fonts(&mut self, fonts: PortableFonts) {
        self.atlas = atlas::Atlas::new();
        self.shaper = Shaper::new(fonts);
    }

    pub fn new(device: &Device, fonts: PortableFonts) -> Self {
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Fuju image filtering"),
            min_filter: FilterMode::Linear,
            mag_filter: FilterMode::Linear,
            ..Default::default()
        });
        Self {
            sampler,
            shaper: Shaper::new(fonts),
            atlas: atlas::Atlas::new(),
        }
    }

    pub fn group(&self, texture: u32) -> &BindGroup {
        &self.atlas.textures[texture as usize].group
    }

    pub fn prepare(
        &mut self,
        (device, queue): (&Device, &Queue),
        pipelines: &[Pipeline; 4],
        scene: &Scene,
        (size, scale): (Size, f32),
        instances: &mut Instances,
    ) -> Result<(), String> {
        let pages = Pages {
            device,
            pipelines,
            sampler: &self.sampler,
        };
        self.shaper.begin();
        self.atlas.encode(
            &pages,
            instances,
            scene,
            size,
            scale,
            |atlas, list, draw, clip| self.shaper.encode(&pages, atlas, list, draw, clip),
        )?;
        for upload in &self.atlas.uploads {
            let mut dst = self.atlas.textures[upload.texture as usize]
                .texture
                .as_image_copy();
            dst.origin = Origin3d {
                x: upload.x,
                y: upload.y,
                z: 0,
            };
            let n = (upload.row_pitch as usize) * (upload.height as usize);
            queue.write_texture(
                dst,
                &self.atlas.pixels[upload.offset..upload.offset + n],
                TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(upload.row_pitch),
                    rows_per_image: None,
                },
                Extent3d {
                    width: upload.width,
                    height: upload.height,
                    depth_or_array_layers: 1,
                },
            );
        }
        Ok(())
    }
}
