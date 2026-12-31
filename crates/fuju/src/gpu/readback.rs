use super::*;
use std::time::Duration;

pub(super) struct Readback {
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
    pub bgra: bool,
}

impl Painter {
    pub(super) fn pixels(
        &mut self,
        scene: &Scene,
        size: Size,
        scale: f32,
        format: TextureFormat,
    ) -> Result<crate::Image, String> {
        let image = self.readback(scene, size, scale, format)?;
        crate::instances::straight(image.width, image.height, image.bytes, image.bgra)
    }

    pub(super) fn readback(
        &mut self,
        scene: &Scene,
        size: Size,
        scale: f32,
        format: TextureFormat,
    ) -> Result<Readback, String> {
        let (width, height) = crate::instances::dimensions(size, scale, true)?;
        let limits = self.device.limits();
        let bgra = match format {
            TextureFormat::Rgba8Unorm => false,
            TextureFormat::Bgra8Unorm => true,
            _ => return Err(format!("Unsupported readback format {format:?}")),
        };
        let stride = (width * 4).next_multiple_of(COPY_BYTES_PER_ROW_ALIGNMENT);
        let length = u64::from(stride) * u64::from(height);
        if width.max(height) > limits.max_texture_dimension_2d || length > limits.max_buffer_size {
            return Err("Image exceeds the device's texture or transfer limit".into());
        }
        let extent = Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let target = self.device.create_texture(&TextureDescriptor {
            label: Some("Fuju offscreen"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        self.paint(
            scene,
            size,
            scale,
            &target.create_view(&TextureViewDescriptor::default()),
        )?;
        let staging = self.device.create_buffer(&BufferDescriptor {
            label: Some("Fuju readback"),
            size: length,
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut commands = self.device.create_command_encoder(&Default::default());
        commands.copy_texture_to_buffer(
            target.as_image_copy(),
            TexelCopyBufferInfo {
                buffer: &staging,
                layout: TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
            },
            extent,
        );
        let submission = self.queue.submit([commands.finish()]);
        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        self.device
            .poll(PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(Duration::from_secs(30)),
            })
            .map_err(|e| e.to_string())?;
        rx.try_recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let mut bytes = Vec::with_capacity((width * height * 4) as usize);
        for row in slice
            .get_mapped_range()
            .map_err(|e| e.to_string())?
            .chunks_exact(stride as usize)
        {
            bytes.extend_from_slice(&row[..width as usize * 4]);
        }
        staging.unmap();
        Ok(Readback {
            width,
            height,
            bytes,
            bgra,
        })
    }
}
