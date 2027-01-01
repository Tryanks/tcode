//! Linux and Android renderer. Both wgpu backends consume the same primitive
//! arrays and use the WGSL scene shaders from Fuju. Each surface image receives
//! a complete frame, with no assumptions about the order of image acquisition.
#[cfg(all(feature = "composition", target_os = "linux"))]
pub(crate) mod composition;
mod data;
mod readback;
mod text;
mod textures;

#[cfg(target_os = "android")]
use crate::native::Window;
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
#[cfg(not(target_os = "android"))]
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
    window: Option<Arc<Window>>,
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
        Self::create(Some(window), fonts, backend)
    }

    /// A device for rendering images without an event loop or surface.
    pub fn offscreen() -> Result<Self, String> {
        Self::offscreen_with_backend(GpuBackend::Auto)
    }

    /// Choose the same backend for headless rendering as for a window.
    pub fn offscreen_with_backend(backend: GpuBackend) -> Result<Self, String> {
        Self::create(None, crate::PortableFonts::default(), backend)
    }

    fn create(
        window: Option<Arc<Window>>,
        fonts: crate::PortableFonts,
        backend: GpuBackend,
    ) -> Result<Self, String> {
        let state = Some(State::open(window.as_ref(), fonts.clone(), backend)?);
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
            #[cfg(all(feature = "composition", target_os = "linux"))]
            {
                state.font_revision = state.font_revision.wrapping_add(1);
            }
        }
        self.fonts = fonts;
    }

    fn ensure_device(&mut self) -> Result<(), String> {
        if self
            .state
            .as_ref()
            .is_none_or(|s| s.lost.load(Ordering::Acquire))
        {
            self.state = None;
            self.state = Some(State::open(
                self.window.as_ref(),
                self.fonts.clone(),
                self.backend,
            )?);
        }
        Ok(())
    }

    /// Render to a separate texture and return straight RGBA without presenting.
    /// The calling thread waits for the GPU copy.
    pub fn render_pixels(
        &mut self,
        scene: &Scene,
        size: Size,
        scale: f32,
    ) -> Result<crate::Image, String> {
        self.ensure_device()?;
        let state = self.state.as_mut().unwrap();
        state.painter.pixels(scene, size, scale, state.format)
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
            self.ensure_device()?;
            let state = self.state.as_mut().unwrap();
            let window = self.window.as_ref().ok_or("No window to present to")?;
            let port = state.presentation.as_mut().unwrap();
            match port.present(&mut state.painter, scene, size, scale, Some(window))? {
                Present::Done => return Ok(()),
                Present::Lost => self.state = None,
                Present::Retry => continue,
                Present::Later => break,
            }
        }
        if let Some(window) = &self.window {
            window.request_redraw()
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

struct Presentation {
    surface: Surface<'static>,
    config: SurfaceConfiguration,
    configured: bool,
}

enum Present {
    Done,
    Lost,
    Retry,
    Later,
}

impl Presentation {
    fn present(
        &mut self,
        painter: &mut Painter,
        scene: &Scene,
        size: Size,
        scale: f32,
        window: Option<&Window>,
    ) -> Result<Present, String> {
        let w = (size.width * scale).round() as u32;
        let h = (size.height * scale).round() as u32;
        if !self.configured || self.config.width != w || self.config.height != h {
            let max = painter.device.limits().max_texture_dimension_2d;
            if w > max || h > max {
                return Err(format!("Surface {w} × {h} exceeds device limit {max}"));
            }
            self.config.width = w;
            self.config.height = h;
            self.surface.configure(&painter.device, &self.config);
            self.configured = true;
        }
        use CurrentSurfaceTexture as Frame;
        let frame = match self.surface.get_current_texture() {
            Frame::Success(frame) => frame,
            Frame::Suboptimal(frame) => {
                self.configured = false;
                frame
            }
            Frame::Outdated => {
                self.configured = false;
                return Ok(Present::Retry);
            }
            Frame::Lost => return Ok(Present::Lost),
            Frame::Timeout => return Ok(Present::Later),
            Frame::Occluded => return Ok(Present::Done),
            Frame::Validation => return Err("Could not acquire the wgpu surface".into()),
        };
        let view = frame.texture.create_view(&TextureViewDescriptor {
            format: Some(self.config.format.remove_srgb_suffix()),
            ..Default::default()
        });
        painter.paint(scene, size, scale, &view)?;
        #[cfg(target_os = "android")]
        let _ = window;
        #[cfg(not(target_os = "android"))]
        if let Some(window) = window {
            window.pre_present_notify();
        }
        painter.queue.present(frame);
        Ok(Present::Done)
    }
}

struct State {
    #[cfg(all(feature = "composition", target_os = "linux"))]
    instance: Instance,
    #[cfg(all(feature = "composition", target_os = "linux"))]
    adapter: Adapter,
    #[cfg(all(feature = "composition", target_os = "linux"))]
    font_revision: u64,
    presentation: Option<Presentation>,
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
        window: Option<&Arc<Window>>,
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
        window: Option<&Arc<Window>>,
        fonts: crate::PortableFonts,
        backends: Backends,
        automatic: bool,
    ) -> Result<Self, String> {
        let mut desc = match window {
            Some(w) => InstanceDescriptor::new_with_display_handle(Box::new(w.clone())),
            None => InstanceDescriptor::new_without_display_handle(),
        };
        desc.backends = backends;
        let instance = Instance::new(desc);
        let surface = window
            .map(|w| instance.create_surface(w.clone()))
            .transpose()
            .map_err(|e| e.to_string())?;
        let adapter = pollster::block_on(instance.request_adapter(&RequestAdapterOptions {
            compatible_surface: surface.as_ref(),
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
        let (presentation, format) = if let Some(surface) = surface {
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
            (
                Some(Presentation {
                    surface,
                    config,
                    configured: false,
                }),
                format,
            )
        } else {
            (None, TextureFormat::Rgba8Unorm)
        };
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
        let weak = window.map(Arc::downgrade).unwrap_or_default();
        device.set_device_lost_callback(move |_, _| {
            signal.store(true, Ordering::Release);
            if let Some(w) = weak.upgrade() {
                w.request_redraw()
            }
        });
        let painter = Painter::new(device, queue, format, storage, fonts)?;
        Ok(Self {
            #[cfg(all(feature = "composition", target_os = "linux"))]
            instance,
            #[cfg(all(feature = "composition", target_os = "linux"))]
            adapter,
            #[cfg(all(feature = "composition", target_os = "linux"))]
            font_revision: 0,
            presentation,
            format,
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
        self.textures.prepare(
            (&self.device, &self.queue),
            &self.pipelines,
            scene,
            (size, scale),
            data,
        )?;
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
                    pass.set_bind_group(1, self.textures.group(batch.texture), &[])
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
