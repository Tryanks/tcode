//! Linux and Android renderer. Both wgpu backends consume the same primitive
//! arrays and use the WGSL scene shaders from Fuju. Each surface image receives
//! a complete frame, with no assumptions about the order of image acquisition.
mod data;
mod textures;

use crate::{
    Scene, Size,
    instances::{Instances, Kind, rgba},
};
use data::Data;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use textures::Textures;
use wgpu::*;
use winit::window::Window;

const STORAGE_SHADER: &str = concat!(include_str!("scene.wgsl"), include_str!("storage.wgsl"));
const TEXEL_SHADER: &str = concat!(include_str!("scene.wgsl"), include_str!("texels.wgsl"));

/// Select a wgpu backend. The automatic mode tries Vulkan, then GL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GpuBackend {
    #[default]
    Auto,
    Vulkan,
    Gl,
}

/// A window surface and the resources tied to its rendering device.
pub struct Renderer {
    window: Arc<Window>,
    state: Option<State>,
    backend: GpuBackend,
    fonts: crate::PortableFonts,
}

impl Renderer {
    pub fn new(window: Arc<Window>) -> Result<Self, String> {
        Self::with_fonts(window, crate::PortableFonts::default())
    }
    pub fn with_fonts(window: Arc<Window>, fonts: crate::PortableFonts) -> Result<Self, String> {
        Self::with_backend(window, fonts, GpuBackend::Auto)
    }
    pub fn with_backend(
        window: Arc<Window>,
        fonts: crate::PortableFonts,
        backend: GpuBackend,
    ) -> Result<Self, String> {
        let state = Some(State::open(&window, fonts.clone(), backend)?);
        Ok(Self {
            window,
            state,
            backend,
            fonts,
        })
    }

    /// Replace the shaping system and discard rasters made with the old faces.
    pub fn set_fonts(&mut self, fonts: crate::PortableFonts) {
        if let Some(state) = &mut self.state {
            state.painter.textures.set_fonts(fonts.clone());
        }
        self.fonts = fonts;
    }

    /// Render in logical pixels. A detached, minimized or occluded window can
    /// skip a frame. Surface loss discards all device-specific cache entries.
    pub fn render(&mut self, scene: &Scene, size: Size, scale: f32) -> Result<(), String> {
        if size.width <= 0. || size.height <= 0. {
            return Ok(());
        }
        if !size.width.is_finite() || !size.height.is_finite() || !scale.is_finite() || scale <= 0.
        {
            return Err("Invalid window size or scale".into());
        }
        let w = (size.width * scale).round() as u32;
        let h = (size.height * scale).round() as u32;
        if w == 0 || h == 0 {
            return Ok(());
        }
        for _ in 0..2 {
            if self
                .state
                .as_ref()
                .is_none_or(|s| s.lost.load(Ordering::Acquire))
            {
                self.state = None;
                self.state = Some(State::open(&self.window, self.fonts.clone(), self.backend)?);
            }
            let state = self.state.as_mut().unwrap();
            if !state.configured || state.config.width != w || state.config.height != h {
                let max = state.painter.device.limits().max_texture_dimension_2d;
                if w > max || h > max {
                    return Err(format!("Surface {w} × {h} exceeds device limit {max}"));
                }
                state.config.width = w;
                state.config.height = h;
                state
                    .surface
                    .configure(&state.painter.device, &state.config);
                state.configured = true;
            }
            use CurrentSurfaceTexture as Frame;
            let frame = match state.surface.get_current_texture() {
                Frame::Success(frame) => frame,
                Frame::Suboptimal(frame) => {
                    state.configured = false;
                    frame
                }
                Frame::Outdated => {
                    state.configured = false;
                    continue;
                }
                Frame::Lost => {
                    self.state = None;
                    continue;
                }
                Frame::Timeout => {
                    self.window.request_redraw();
                    return Ok(());
                }
                Frame::Occluded => return Ok(()),
                Frame::Validation => return Err("Could not acquire the wgpu surface".into()),
            };
            let view = frame.texture.create_view(&TextureViewDescriptor {
                format: Some(state.format),
                ..Default::default()
            });
            state.painter.paint(scene, size, scale, &view)?;
            self.window.pre_present_notify();
            state.painter.queue.present(frame);
            return Ok(());
        }
        self.window.request_redraw();
        Ok(())
    }
}

#[cfg(test)]
mod tests;

struct State {
    surface: Surface<'static>,
    config: SurfaceConfiguration,
    configured: bool,
    format: TextureFormat,
    lost: Arc<AtomicBool>,
    painter: Painter,
}

fn supports_storage(adapter: &Adapter) -> bool {
    let limits = adapter.limits();
    adapter
        .get_downlevel_capabilities()
        .flags
        .contains(DownlevelFlags::VERTEX_STORAGE | DownlevelFlags::FRAGMENT_STORAGE)
        && limits.max_storage_buffers_per_shader_stage >= 2
        && limits.max_storage_buffer_binding_size >= 128
}

fn required_limits(adapter: &Adapter, storage: bool) -> Limits {
    let supported = adapter.limits();
    let mut limits = Limits::downlevel_webgl2_defaults().using_resolution(supported.clone());
    if storage {
        limits.max_storage_buffers_per_shader_stage = 2;
        limits.max_storage_buffer_binding_size = supported
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
    }
    limits
}

impl State {
    fn open(
        window: &Arc<Window>,
        fonts: crate::PortableFonts,
        preference: GpuBackend,
    ) -> Result<Self, String> {
        let backend = |backends| {
            Self::open_backend(
                window,
                fonts.clone(),
                backends,
                preference == GpuBackend::Auto,
            )
        };
        match preference {
            GpuBackend::Vulkan => backend(Backends::VULKAN),
            GpuBackend::Gl => backend(Backends::GL),
            GpuBackend::Auto => backend(Backends::VULKAN).or_else(|vk| {
                backend(Backends::GL).map_err(|gl| format!("Vulkan: {vk}. GL: {gl}"))
            }),
        }
    }
    fn open_backend(
        window: &Arc<Window>,
        fonts: crate::PortableFonts,
        backends: Backends,
        automatic: bool,
    ) -> Result<Self, String> {
        let mut desc = InstanceDescriptor::new_with_display_handle(Box::new(window.clone()));
        desc.backends = backends;
        let instance = Instance::new(desc);
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| e.to_string())?;
        let adapter = pollster::block_on(instance.request_adapter(&RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        if automatic && cfg!(target_os = "android") && backends == Backends::VULKAN {
            let info = adapter.get_info();
            // The emulator's gfxstream Vulkan driver can stall permanently
            // compiling the quad pipeline on SwiftShader. Try wgpu's GLES
            // backend before allocating a device on that adapter.
            if info.name.contains("SwiftShader")
                && (info.name.contains("GFXStream") || info.driver.contains("gfxstream"))
            {
                return Err("Android SwiftShader over gfxstream requires GLES".into());
            }
        }
        let mut config = surface
            .get_default_config(&adapter, 1, 1)
            .ok_or("No compatible surface format")?;
        // Fuju blends premultiplied values in the sRGB transfer curve. Never
        // apply a second transfer function on the way to the window.
        let caps = surface.get_capabilities(&adapter);
        let flags = adapter.get_downlevel_capabilities().flags;
        if let Some(format) = caps
            .formats
            .iter()
            .copied()
            .find(|f| matches!(f, TextureFormat::Bgra8Unorm | TextureFormat::Rgba8Unorm))
        {
            config.format = format;
        }
        let format = config.format.remove_srgb_suffix();
        if format != config.format {
            if !flags.contains(DownlevelFlags::SURFACE_VIEW_FORMATS) {
                return Err("Surface has no linear color view".into());
            }
            config.view_formats.push(format);
        }
        let storage = supports_storage(&adapter);
        let limits = required_limits(&adapter, storage);
        let (device, queue) = pollster::block_on(adapter.request_device(&DeviceDescriptor {
            label: Some("Fuju"),
            required_limits: limits,
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let lost = Arc::new(AtomicBool::new(false));
        let signal = lost.clone();
        let weak = Arc::downgrade(window);
        device.set_device_lost_callback(move |_, _| {
            signal.store(true, Ordering::Release);
            if let Some(w) = weak.upgrade() {
                w.request_redraw()
            }
        });
        let painter = Painter::new(device, queue, format, storage, fonts)?;
        Ok(Self {
            surface,
            config,
            format,
            configured: false,
            painter,
            lost,
        })
    }
}

struct Painter {
    device: Device,
    queue: Queue,
    pipelines: [Pipeline; 4],
    uniforms: Buffer,
    clips: Data,
    textures: Textures,
    instances: Instances,
}

impl Painter {
    fn new(
        device: Device,
        queue: Queue,
        format: TextureFormat,
        storage: bool,
        fonts: crate::PortableFonts,
    ) -> Result<Self, String> {
        let scope = device.push_error_scope(ErrorFilter::Validation);
        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Fuju scene"),
            source: ShaderSource::Wgsl(
                if storage {
                    STORAGE_SHADER
                } else {
                    TEXEL_SHADER
                }
                .into(),
            ),
        });
        let uniforms = device.create_buffer(&BufferDescriptor {
            label: Some("Fuju viewport"),
            size: 48,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let clips = Data::new(&device, storage, 128)?;
        let make = |name, binding| Pipeline::new(&device, &shader, format, storage, name, binding);
        let pipelines = [
            make("quad", 1)?,
            make("mono_sprite", 2)?,
            make("shadow", 4)?,
            make("poly_sprite", 6)?,
        ];
        if let Some(e) = pollster::block_on(scope.pop()) {
            return Err(e.to_string());
        }
        let textures = Textures::new(&device, fonts);
        Ok(Self {
            device,
            queue,
            pipelines,
            uniforms,
            clips,
            textures,
            instances: Instances::default(),
        })
    }

    fn paint(
        &mut self,
        scene: &Scene,
        size: Size,
        scale: f32,
        target: &TextureView,
    ) -> Result<(), String> {
        let data = &mut self.instances;
        data.reset(size, scale);
        self.textures
            .prepare((&self.device, &self.queue), &self.pipelines, scene, data)?;
        let [width, height] = [(size.width * scale).round(), (size.height * scale).round()];
        let mut uniforms = [0u32; 12];
        uniforms[0] = width.to_bits();
        uniforms[1] = height.to_bits();
        uniforms[2] = data.clips.len() as u32;
        self.queue
            .write_buffer(&self.uniforms, 0, bytemuck::cast_slice(&uniforms));
        let resized =
            self.clips
                .write(&self.device, &self.queue, bytemuck::cast_slice(&data.clips))?;
        let arrays = [
            bytemuck::cast_slice(&data.quads),
            bytemuck::cast_slice(&data.masks),
            bytemuck::cast_slice(&data.shadows),
            bytemuck::cast_slice(&data.sprites),
        ];
        for (p, bytes) in self.pipelines.iter_mut().zip(arrays) {
            if resized {
                p.group = None;
            }
            if !bytes.is_empty() {
                p.prepare(
                    &self.device,
                    &self.queue,
                    &self.uniforms,
                    &self.clips,
                    bytes,
                )?
            }
        }
        let mut commands = self
            .device
            .create_command_encoder(&CommandEncoderDescriptor {
                label: Some("Fuju frame"),
            });
        let [r, g, b, a] = rgba(scene.clear, 1.).map(f64::from);
        {
            let mut pass = commands.begin_render_pass(&RenderPassDescriptor {
                label: Some("Fuju scene"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations {
                        load: LoadOp::Clear(wgpu::Color {
                            r: r * a,
                            g: g * a,
                            b: b * a,
                            a,
                        }),
                        store: StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            for batch in &data.batches {
                let kind = batch.kind();
                let p = &self.pipelines[match kind {
                    Kind::Quad => 0,
                    Kind::Mask => 1,
                    Kind::Shadow => 2,
                    Kind::Sprite => 3,
                }];
                pass.set_pipeline(&p.pipeline);
                pass.set_bind_group(0, p.group.as_ref().unwrap(), &[]);
                if matches!(kind, Kind::Mask | Kind::Sprite) {
                    pass.set_bind_group(1, &self.textures.groups[batch.texture as usize], &[])
                }
                pass.draw(0..4, batch.start..batch.start + batch.count);
            }
        }
        self.queue.submit([commands.finish()]);
        Ok(())
    }
}

struct Pipeline {
    pipeline: RenderPipeline,
    binding: u32,
    array: Data,
    group: Option<BindGroup>,
}

impl Pipeline {
    fn new(
        device: &Device,
        shader: &ShaderModule,
        format: TextureFormat,
        storage: bool,
        name: &str,
        binding: u32,
    ) -> Result<Self, String> {
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some(name),
            layout: None,
            vertex: VertexState {
                module: shader,
                entry_point: Some(&format!("{name}_vertex")),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(FragmentState {
                module: shader,
                entry_point: Some(&format!("{name}_fragment")),
                compilation_options: Default::default(),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Ok(Self {
            pipeline,
            binding,
            array: Data::new(device, storage, 128)?,
            group: None,
        })
    }
    fn prepare(
        &mut self,
        device: &Device,
        queue: &Queue,
        uniforms: &Buffer,
        clips: &Data,
        bytes: &[u8],
    ) -> Result<(), String> {
        if self.array.write(device, queue, bytes)? || self.group.is_none() {
            self.group = Some(device.create_bind_group(&BindGroupDescriptor {
                label: Some("Fuju instances"),
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: uniforms.as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 3,
                        resource: clips.resource(),
                    },
                    BindGroupEntry {
                        binding: self.binding,
                        resource: self.array.resource(),
                    },
                ],
            }));
        }
        Ok(())
    }
}
