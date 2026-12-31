use super::text::Shaper;
#[cfg(feature = "composition")]
pub(crate) mod composition;
use crate::{
    Color, Scene, Size,
    instances::{
        Instances, Kind,
        atlas::{Atlas, Device},
        rgba,
    },
};
use bytemuck::{Pod, Zeroable};
use raw_window_handle::RawWindowHandle;
use std::{ffi::CString, marker::PhantomData, rc::Rc};
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, E_POINTER, HMODULE, HWND},
        Graphics::{
            Direct3D::{Fxc::D3DCompile, *},
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::{Interface, PCSTR, Result, s},
};

const SAMPLE: DXGI_SAMPLE_DESC = DXGI_SAMPLE_DESC {
    Count: 1,
    Quality: 0,
};
const FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;

fn required<T>(item: Option<T>) -> Result<T> {
    item.ok_or_else(|| E_POINTER.into())
}

pub(crate) struct Texture {
    pixels: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
}

impl Device for ID3D11Device {
    type Texture = Texture;
    fn texture(&self, w: u32, h: u32, color: bool) -> std::result::Result<Texture, String> {
        let create = || -> Result<Texture> {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: if color {
                    DXGI_FORMAT_R8G8B8A8_UNORM
                } else {
                    DXGI_FORMAT_R8_UNORM
                },
                SampleDesc: SAMPLE,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                ..Default::default()
            };
            let (mut raw, mut view) = (None, None);
            unsafe { self.CreateTexture2D(&desc, None, Some(&mut raw))? }
            let pixels = required(raw)?;
            unsafe { self.CreateShaderResourceView(&pixels, None, Some(&mut view))? }
            Ok(Texture {
                pixels,
                view: required(view)?,
            })
        };
        create().map_err(|e| format!("Direct3D texture allocation failed: {e}"))
    }
}

fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    // D3DCompile's blob owns its byte array for the lifetime of the interface.
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}

fn compile(name: &str, target: PCSTR) -> Result<ID3DBlob> {
    let source = include_bytes!("scene.hlsl");
    let entry = CString::new(name).map_err(|_| E_INVALIDARG)?;
    let (mut code, mut details) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("scene.hlsl"),
            None,
            None,
            PCSTR(entry.as_ptr().cast()),
            target,
            0,
            0,
            &mut code,
            Some(&mut details),
        )
    };
    if let Err(e) = result {
        if let Some(details) = details {
            return Err(windows::core::Error::new(
                e.code(),
                String::from_utf8_lossy(blob_bytes(&details)).trim_end_matches('\0'),
            ));
        }
        return Err(e);
    }
    required(code)
}

struct Program {
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
}

impl Program {
    fn create(
        device: &ID3D11Device,
        name: &str,
        input: &mut Option<ID3D11InputLayout>,
    ) -> Result<Self> {
        let vs = compile(&format!("{name}_vertex"), s!("vs_5_0"))?;
        let ps = compile(&format!("{name}_fragment"), s!("ps_5_0"))?;
        let (mut vertex, mut pixel) = (None, None);
        unsafe {
            device.CreateVertexShader(blob_bytes(&vs), None, Some(&mut vertex))?;
            device.CreatePixelShader(blob_bytes(&ps), None, Some(&mut pixel))?;
            if input.is_none() {
                let element = D3D11_INPUT_ELEMENT_DESC {
                    SemanticName: s!("INSTANCE"),
                    Format: DXGI_FORMAT_R32_UINT,
                    InputSlotClass: D3D11_INPUT_PER_INSTANCE_DATA,
                    InstanceDataStepRate: 1,
                    ..Default::default()
                };
                device.CreateInputLayout(&[element], blob_bytes(&vs), Some(input))?;
            }
        }
        Ok(Self {
            vertex: required(vertex)?,
            pixel: required(pixel)?,
        })
    }
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct Uniforms {
    viewport: [f32; 2],
    clips: u32,
    contrast: f32,
    origin_and_padding: [f32; 4],
    gamma: [f32; 4],
}

#[derive(Default)]
struct Storage {
    buffer: Option<ID3D11Buffer>,
    view: Option<ID3D11ShaderResourceView>,
    capacity: u32,
    previous: Vec<u8>,
}

// Direct3D's DEFAULT buffers are not CPU-readable. Keep a shadow of each
// structured buffer and upload at most one range, aligned to whole records.
fn changed(previous: &[u8], next: &[u8], stride: usize) -> std::ops::Range<usize> {
    let shared = previous.len().min(next.len());
    let mut start = 0;
    while start < shared && previous[start..start + stride] == next[start..start + stride] {
        start += stride;
    }
    let mut end = next.len();
    if end <= previous.len() {
        while end > start && previous[end - stride..end] == next[end - stride..end] {
            end -= stride;
        }
    }
    start..end
}

impl Storage {
    // Reuse the structured buffer. An explicit byte range prevents a short
    // source slice from being read up to the buffer's previous high-water mark.
    fn update<T: Pod>(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        values: &[T],
    ) -> Result<Option<ID3D11ShaderResourceView>> {
        if values.is_empty() {
            return Ok(None);
        }
        let len = u32::try_from(values.len()).map_err(|_| E_INVALIDARG)?;
        let stride = size_of::<T>() as u32;
        if self.capacity < len {
            let capacity = len.checked_next_power_of_two().ok_or(E_INVALIDARG)?.max(64);
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: capacity.checked_mul(stride).ok_or(E_INVALIDARG)?,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
                StructureByteStride: stride,
                ..Default::default()
            };
            let mut raw = None;
            unsafe { device.CreateBuffer(&desc, None, Some(&mut raw))? };
            let buffer = required(raw)?;
            let spec = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_UNKNOWN,
                ViewDimension: D3D_SRV_DIMENSION_BUFFER,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Buffer: D3D11_BUFFER_SRV {
                        Anonymous1: D3D11_BUFFER_SRV_0 { FirstElement: 0 },
                        Anonymous2: D3D11_BUFFER_SRV_1 {
                            NumElements: capacity,
                        },
                    },
                },
            };
            let mut view = None;
            unsafe { device.CreateShaderResourceView(&buffer, Some(&spec), Some(&mut view))? };
            *self = Self {
                buffer: Some(buffer),
                view: Some(required(view)?),
                capacity,
                previous: Vec::new(),
            };
        }
        let bytes = bytemuck::cast_slice(values);
        let range = changed(&self.previous, bytes, stride as usize);
        self.previous.truncate(bytes.len());
        if range.is_empty() {
            return Ok(self.view.clone());
        }
        self.previous.resize(bytes.len(), 0);
        self.previous[range.clone()].copy_from_slice(&bytes[range.clone()]);
        let span = D3D11_BOX {
            left: range.start as u32,
            right: range.end as u32,
            bottom: 1,
            back: 1,
            ..Default::default()
        };
        unsafe {
            ctx.UpdateSubresource(
                self.buffer.as_ref().unwrap(),
                0,
                Some(&span),
                bytes[range].as_ptr().cast(),
                0,
                0,
            )
        };
        Ok(self.view.clone())
    }
}

struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    programs: [Program; 4],
    storage: [Storage; 5],
    uniforms: ID3D11Buffer,
    indices: usize,
}

impl Gpu {
    fn create(driver: D3D_DRIVER_TYPE) -> Result<Self> {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?
        };
        let (device, context) = (required(device)?, required(context)?);
        let mut input = None;
        let programs = [
            Program::create(&device, "quad", &mut input)?,
            Program::create(&device, "mono_sprite", &mut input)?,
            Program::create(&device, "shadow", &mut input)?,
            Program::create(&device, "poly_sprite", &mut input)?,
        ];
        let mut blend = D3D11_BLEND_DESC::default();
        blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let raster = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: true.into(),
            ..Default::default()
        };
        let sampler = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MaxAnisotropy: 1,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let constants = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<Uniforms>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let (mut b, mut r, mut s, mut u) = (None, None, None, None);
        // This immediate context belongs exclusively to the renderer, so bind
        // immutable pipeline state once. The context retains bound objects.
        unsafe {
            device.CreateBlendState(&blend, Some(&mut b))?;
            device.CreateRasterizerState(&raster, Some(&mut r))?;
            device.CreateSamplerState(&sampler, Some(&mut s))?;
            device.CreateBuffer(&constants, None, Some(&mut u))?;
            context.OMSetBlendState(&required(b)?, None, u32::MAX);
            context.RSSetState(&required(r)?);
            context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.IASetInputLayout(&required(input)?);
            context.PSSetSamplers(0, Some(&[s]));
            context.VSSetConstantBuffers(0, Some(std::slice::from_ref(&u)));
            context.PSSetConstantBuffers(0, Some(std::slice::from_ref(&u)));
        }
        Ok(Self {
            device,
            context,
            programs,
            storage: Default::default(),
            uniforms: required(u)?,
            indices: 0,
        })
    }

    fn ensure_indices(&mut self, count: usize) -> Result<()> {
        if self.indices >= count {
            return Ok(());
        }
        let count = u32::try_from(count)
            .map_err(|_| E_INVALIDARG)?
            .checked_next_power_of_two()
            .ok_or(E_INVALIDARG)?
            .max(1024);
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: count.checked_mul(4).ok_or(E_INVALIDARG)?,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            Usage: D3D11_USAGE_IMMUTABLE,
            ..Default::default()
        };
        let values: Vec<u32> = (0..count).collect();
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: values.as_ptr().cast(),
            ..Default::default()
        };
        let mut input = None;
        unsafe {
            self.device
                .CreateBuffer(&desc, Some(&data), Some(&mut input))?;
            self.context
                .IASetVertexBuffers(0, 1, Some(&input), Some(&4), Some(&0));
        }
        self.indices = count as usize;
        Ok(())
    }

    fn draw(
        &mut self,
        target: &ID3D11Texture2D,
        clear: Color,
        uniforms: &Uniforms,
        f: &Instances,
        atlas: &Atlas<Texture>,
    ) -> Result<()> {
        self.ensure_indices(
            f.quads
                .len()
                .max(f.shadows.len())
                .max(f.sprites.len())
                .max(f.masks.len()),
        )?;
        let d = &self.device;
        let c = &self.context;
        let mut view = None;
        unsafe { d.CreateRenderTargetView(target, None, Some(&mut view))? }
        let mut bindings = [
            self.storage[0].update(d, c, &f.quads)?,
            self.storage[1].update(d, c, &f.masks)?,
            self.storage[2].update(d, c, &f.clips)?,
            None,
            self.storage[3].update(d, c, &f.shadows)?,
            None,
            self.storage[4].update(d, c, &f.sprites)?,
            None,
            None,
        ];
        let [width, height] = uniforms.viewport;
        let viewport = D3D11_VIEWPORT {
            Width: width,
            Height: height,
            MaxDepth: 1.,
            ..Default::default()
        };
        let [r, g, b, a] = rgba(clear, 1.);
        // Upload offsets, pitches, texture indices and primitive spans all
        // belong to this same immutable frame.
        unsafe {
            for upload in &atlas.uploads {
                let span = D3D11_BOX {
                    left: upload.x,
                    top: upload.y,
                    right: upload.x + upload.width,
                    bottom: upload.y + upload.height,
                    back: 1,
                    front: 0,
                };
                let pixels = &atlas.pixels[upload.offset..];
                c.UpdateSubresource(
                    &atlas.textures[upload.texture as usize].pixels,
                    0,
                    Some(&span),
                    pixels.as_ptr().cast(),
                    upload.row_pitch,
                    0,
                );
            }
            c.UpdateSubresource(
                &self.uniforms,
                0,
                None,
                bytemuck::bytes_of(uniforms).as_ptr().cast(),
                0,
                0,
            );
            c.RSSetViewports(Some(&[viewport]));
            c.ClearRenderTargetView(view.as_ref().unwrap(), &[r * a, g * a, b * a, a]);
            c.OMSetRenderTargets(Some(&[view]), None);
            c.VSSetShaderResources(0, Some(&bindings));
            c.PSSetShaderResources(0, Some(&bindings));
            for batch in &f.batches {
                let (program, slot) = match batch.kind() {
                    Kind::Quad => (0, None),
                    Kind::Mask => (1, Some(3)),
                    Kind::Shadow => (2, None),
                    Kind::Sprite => (3, Some(8)),
                };
                if let Some(slot) = slot {
                    let texture = &atlas.textures[batch.texture as usize].view;
                    c.PSSetShaderResources(slot, Some(&[Some(texture.clone())]));
                }
                c.VSSetShader(&self.programs[program].vertex, None);
                c.PSSetShader(&self.programs[program].pixel, None);
                c.DrawInstanced(4, batch.count, 0, batch.start);
            }
            bindings.fill(None);
            c.VSSetShaderResources(0, Some(&bindings));
            c.PSSetShaderResources(0, Some(&bindings));
            // ResizeBuffers requires no outstanding back-buffer references.
            c.OMSetRenderTargets(None, None);
        }
        Ok(())
    }
}

/// One flip-model swap chain and immediate context per window.
pub struct Renderer {
    gpu: Gpu,
    chain: Option<IDXGISwapChain1>,
    dimensions: (u32, u32),
    shaper: Shaper,
    correction: (f32, [f32; 4]),
    atlas: Atlas<Texture>,
    instances: Instances,
    thread: PhantomData<Rc<()>>,
}

impl Renderer {
    /// Share the inventory used by layout and reset the glyph cache.
    pub fn set_fonts(&mut self, fonts: super::Fonts) {
        self.shaper = Shaper::with_fonts(fonts);
        self.atlas = Atlas::new();
    }

    /// # Safety
    /// The Win32 HWND must belong to the current thread and stay valid for
    /// the renderer's lifetime. Only one swap chain may own a window.
    pub unsafe fn new(handle: RawWindowHandle) -> std::result::Result<Self, String> {
        let RawWindowHandle::Win32(h) = handle else {
            return Err("Expected a Win32 HWND".into());
        };
        Self::open(HWND(h.hwnd.get() as *mut _))
            .map_err(|e| format!("Direct3D initialization failed: {e}"))
    }

    /// A Direct3D device without an HWND, using WARP if necessary.
    pub fn offscreen() -> std::result::Result<Self, String> {
        Self::device()
            .and_then(|gpu| Self::with_device(gpu, None))
            .map_err(|e| format!("Direct3D initialization failed: {e}"))
    }

    fn device() -> Result<Gpu> {
        Gpu::create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| Gpu::create(D3D_DRIVER_TYPE_WARP))
    }

    fn open(hwnd: HWND) -> Result<Self> {
        Self::with_window(hwnd, Self::device()?)
    }

    fn with_window(hwnd: HWND, gpu: Gpu) -> Result<Self> {
        let spec = DXGI_SWAP_CHAIN_DESC1 {
            Width: 1,
            Height: 1,
            Format: FORMAT,
            SampleDesc: SAMPLE,
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            Scaling: DXGI_SCALING_STRETCH,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            ..Default::default()
        };
        let chain = unsafe {
            let factory: IDXGIFactory2 = gpu
                .device
                .cast::<IDXGIDevice>()?
                .GetAdapter()?
                .GetParent()?;
            let chain = factory.CreateSwapChainForHwnd(&gpu.device, hwnd, &spec, None, None)?;
            factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)?;
            chain
        };
        Self::with_device(gpu, Some(chain))
    }

    fn with_device(gpu: Gpu, chain: Option<IDXGISwapChain1>) -> Result<Self> {
        let shaper = Shaper::new()?;
        let correction = shaper.correction();
        Ok(Self {
            gpu,
            chain,
            dimensions: (1, 1),
            shaper,
            correction,
            atlas: Atlas::new(),
            instances: Instances::default(),
            thread: PhantomData,
        })
    }

    pub(crate) fn removed(&self) -> bool {
        unsafe { self.gpu.device.GetDeviceRemovedReason().is_err() }
    }

    pub(crate) fn recreate(
        &mut self,
        window: &winit::window::Window,
        fonts: super::Fonts,
    ) -> std::result::Result<(), String> {
        use raw_window_handle::HasWindowHandle;
        // Flip chains cannot share one HWND, even during replacement. Flush
        // deferred destruction before creating the new device and chain.
        let handle = window.window_handle().map_err(|e| e.to_string())?.as_raw();
        self.chain = None;
        unsafe {
            self.gpu.context.ClearState();
            self.gpu.context.Flush();
            *self = Self::new(handle)?;
        }
        self.set_fonts(fonts);
        Ok(())
    }

    /// Redraw the current back buffer from the logical scene and present it.
    pub fn render(
        &mut self,
        scene: &Scene,
        size: Size,
        scale: f32,
    ) -> std::result::Result<(), String> {
        if size.width == 0. || size.height == 0. {
            return Ok(());
        }
        let (w, h) = crate::instances::dimensions(size, scale, false)?;
        self.prepare(scene, size, scale)?;
        if let Err(e) = self.present(scene.clear, w, h) {
            self.atlas = Atlas::new();
            return Err(format!("Direct3D presentation failed: {e}"));
        }
        Ok(())
    }

    fn prepare(
        &mut self,
        scene: &Scene,
        size: Size,
        scale: f32,
    ) -> std::result::Result<(), String> {
        if self.shaper.reset_if_full() {
            self.atlas = Atlas::new()
        }
        let device = &self.gpu.device;
        if let Err(e) = self.atlas.encode(
            device,
            &mut self.instances,
            scene,
            size,
            scale,
            |atlas, list, draw, clip| self.shaper.encode(device, atlas, list, draw, clip),
        ) {
            self.atlas = Atlas::new();
            return Err(e);
        }
        Ok(())
    }

    fn draw(&mut self, target: &ID3D11Texture2D, clear: Color, w: u32, h: u32) -> Result<()> {
        let uniforms = Uniforms {
            viewport: [w as f32, h as f32],
            clips: self.instances.clips.len() as u32,
            contrast: self.correction.0,
            gamma: self.correction.1,
            ..Uniforms::zeroed()
        };
        self.gpu
            .draw(target, clear, &uniforms, &self.instances, &self.atlas)
    }

    fn present(&mut self, clear: Color, w: u32, h: u32) -> Result<()> {
        let chain = self.chain.as_ref().ok_or(E_INVALIDARG)?;
        if self.dimensions != (w, h) {
            unsafe { chain.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))? }
            self.dimensions = (w, h);
        }
        let target = unsafe { chain.GetBuffer(0)? };
        self.draw(&target, clear, w, h)?;
        unsafe {
            self.chain
                .as_ref()
                .unwrap()
                .Present(1, DXGI_PRESENT(0))
                .ok()
        }
    }

    /// Draw the scene without touching the back buffer and read straight RGBA.
    pub fn render_pixels(
        &mut self,
        scene: &Scene,
        size: Size,
        scale: f32,
    ) -> std::result::Result<crate::Image, String> {
        let (w, h) = crate::instances::dimensions(size, scale, true)?;
        self.prepare(scene, size, scale)?;
        let pixels = self.readback(scene.clear, w, h).map_err(|e| {
            self.atlas = Atlas::new();
            format!("Direct3D readback failed: {e}")
        })?;
        crate::instances::straight(w, h, pixels, true)
    }

    fn target_desc(w: u32, h: u32) -> D3D11_TEXTURE2D_DESC {
        D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: FORMAT,
            SampleDesc: SAMPLE,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            ..Default::default()
        }
    }

    fn readback(&mut self, clear: Color, w: u32, h: u32) -> Result<Vec<u8>> {
        let desc = Self::target_desc(w, h);
        let mut target = None;
        unsafe {
            self.gpu
                .device
                .CreateTexture2D(&desc, None, Some(&mut target))?
        }
        let target = required(target)?;
        self.draw(&target, clear, w, h)?;
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..desc
        };
        let mut copy = None;
        unsafe {
            self.gpu
                .device
                .CreateTexture2D(&staging_desc, None, Some(&mut copy))?
        }
        let copy = required(copy)?;
        let context = &self.gpu.context;
        let row_bytes = w as usize * 4;
        let mut bytes = Vec::with_capacity(row_bytes * h as usize);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // The staging copy is readable only for the duration of the map. Its
        // pitch is device-specific and includes padding the image must omit.
        unsafe {
            context.CopyResource(&copy, &target);
            context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let pitch = mapped.RowPitch as usize;
            if mapped.pData.is_null() || pitch < row_bytes {
                context.Unmap(&copy, 0);
                return Err(E_POINTER.into());
            }
            for row in 0..h as usize {
                let ptr = mapped.pData.cast::<u8>().add(row * pitch);
                bytes.extend_from_slice(std::slice::from_raw_parts(ptr, row_bytes));
            }
            context.Unmap(&copy, 0);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Draw, Font, Paint, Point, Rect};

    #[test]
    fn changed_bytes_cover_whole_records_and_new_tail() {
        let before = [1, 2, 3, 4, 5, 6];
        assert_eq!(changed(&before, &[1, 2, 9, 4, 5, 6], 2), 2..4);
        assert_eq!(changed(&before, &before[..4], 2), 4..4);
        assert_eq!(changed(&before[..2], &before, 2), 2..6);
    }

    // Exercise shader compilation, instance layout and the atlas without
    // requiring a desktop session or taking focus from the foreground app.
    #[test]
    fn warp_draws_cached_glyphs_with_subpixel_layout() {
        let gpu = Gpu::create(D3D_DRIVER_TYPE_WARP).unwrap();
        let mut renderer = Renderer::with_device(gpu, None).unwrap();
        let scene = Scene {
            clear: Color::WHITE,
            items: vec![Draw {
                node: Default::default(),
                origin: Point::ZERO,
                transform: Default::default(),
                clip: Rect::new(0., 0., 128., 64.),
                clips: Default::default(),
                opacity: 0.5,
                paint: Paint::Text {
                    origin: Point::new(1.5, 16.25),
                    text: "Hello".into(),
                    font: Font::default(),
                    color: Color::BLACK,
                    width: 120.,
                },
            }],
        };
        for first in [true, false] {
            let image = renderer
                .render_pixels(&scene, Size::new(127., 64.), 1.)
                .unwrap();
            assert_eq!(image.pixels.len(), 127 * 64 * 4);
            assert_eq!(!renderer.atlas.uploads.is_empty(), first);
            assert!(!renderer.instances.masks.is_empty());
        }
        let gpu = renderer.gpu;
        unsafe {
            gpu.context.Flush();
            gpu.device.GetDeviceRemovedReason().unwrap()
        }
    }
}
