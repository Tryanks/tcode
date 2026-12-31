//! Scene arrays are shared by both shader variants. ES 3.0 can lack storage
//! reads in a vertex shader. There the same bytes are addressed as 16-byte
//! texels, with the row pitch fixed by texels.wgsl.
use wgpu::{
    BindingResource, Buffer, BufferDescriptor, BufferUsages, Device, Extent3d, Origin3d, Queue,
    TexelCopyBufferLayout, Texture, TextureDescriptor, TextureDimension, TextureFormat,
    TextureUsages, TextureView,
};

const PITCH: u32 = 2048;

pub(super) enum Data {
    Storage(Buffer),
    Texels(Texture, TextureView),
}

impl Data {
    pub fn new(device: &Device, storage: bool, bytes: usize) -> Result<Self, String> {
        if storage {
            let limits = device.limits();
            let max = limits
                .max_storage_buffer_binding_size
                .min(limits.max_buffer_size);
            if bytes as u64 > max {
                return Err("Scene array exceeds GPU storage limits".into());
            }
            Ok(Self::Storage(device.create_buffer(&BufferDescriptor {
                label: Some("Fuju instances"),
                size: (bytes as u64).next_power_of_two().min(max),
                usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })))
        } else {
            let rows = bytes.div_ceil(PITCH as usize * 16);
            let max = device.limits().max_texture_dimension_2d;
            if rows > max as usize {
                return Err("Scene array exceeds GPU texture limits".into());
            }
            let texture = texture(
                device,
                PITCH,
                rows.next_power_of_two().min(max as usize) as u32,
                TextureFormat::Rgba32Uint,
            );
            let view = texture.create_view(&Default::default());
            Ok(Self::Texels(texture, view))
        }
    }

    pub fn resource(&self) -> BindingResource<'_> {
        match self {
            Self::Storage(buffer) => buffer.as_entire_binding(),
            Self::Texels(_, view) => BindingResource::TextureView(view),
        }
    }

    /// Returns whether bind groups using this array need to be renewed.
    pub fn write(&mut self, device: &Device, queue: &Queue, bytes: &[u8]) -> Result<bool, String> {
        if bytes.is_empty() {
            return Ok(false);
        }
        let capacity = match self {
            Self::Storage(buffer) => buffer.size() as usize,
            Self::Texels(tex, _) => tex.height() as usize * PITCH as usize * 16,
        };
        let grow = capacity < bytes.len();
        if grow {
            *self = Self::new(device, matches!(self, Self::Storage(_)), bytes.len())?
        }
        match self {
            Self::Storage(b) => queue.write_buffer(b, 0, bytes),
            Self::Texels(t, _) => {
                let row_bytes = PITCH as usize * 16;
                let rows = bytes.len() / row_bytes;
                let (full, tail) = bytes.split_at(row_bytes * rows);
                if !full.is_empty() {
                    upload(queue, t, 0, PITCH, rows as u32, 16, full);
                }
                if !tail.is_empty() {
                    upload(queue, t, rows as u32, (tail.len() / 16) as u32, 1, 16, tail);
                }
            }
        }
        Ok(grow)
    }
}

pub(super) fn texture(device: &Device, width: u32, height: u32, format: TextureFormat) -> Texture {
    device.create_texture(&TextureDescriptor {
        label: Some("Fuju texture"),
        size: Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

pub(super) fn upload(
    queue: &Queue,
    t: &Texture,
    y: u32,
    width: u32,
    height: u32,
    stride: u32,
    pixels: &[u8],
) {
    let mut dst = t.as_image_copy();
    dst.origin = Origin3d { x: 0, y, z: 0 };
    queue.write_texture(
        dst,
        pixels,
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * stride),
            rows_per_image: None,
        },
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}
