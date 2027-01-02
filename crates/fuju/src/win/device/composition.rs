use super::*;
use crate::native::composition::{LayerPlacement, LayerTarget};
use raw_window_handle::HasWindowHandle;
use std::sync::Arc;
use windows::Win32::{
    Foundation::POINT,
    Graphics::{Direct2D::Common::D2D_RECT_F, DirectComposition::*},
};
use winit::window::Window;

type Fallible<T> = std::result::Result<T, String>;

pub(crate) struct Platform {
    _target: IDCompositionTarget,
    root: IDCompositionVisual,
    device: IDCompositionDevice,
    scratch: Option<((u32, u32), ID3D11Texture2D)>,
}

pub(crate) struct Layer {
    group: IDCompositionVisual,
    content: IDCompositionVisual,
    fade: Option<IDCompositionEffectGroup>,
    above: IDCompositionVisual,
    surface: Option<((u32, u32), IDCompositionSurface)>,
}

fn error(e: windows::core::Error) -> String {
    format!("DirectComposition: {e}")
}

impl Platform {
    pub(crate) fn new(window: &Arc<Window>, renderer: &mut Renderer) -> Fallible<Self> {
        let RawWindowHandle::Win32(h) = window.window_handle().map_err(|e| e.to_string())?.as_raw()
        else {
            return Err("Expected a Win32 HWND".into());
        };
        Self::attach(HWND(h.hwnd.get() as *mut _), renderer).map_err(error)
    }

    fn attach(hwnd: HWND, renderer: &Renderer) -> Result<Self> {
        let dxgi: IDXGIDevice = renderer.gpu.device.cast()?;
        unsafe {
            let device: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = device.CreateTargetForHwnd(hwnd, true)?;
            let root = device.CreateVisual()?;
            target.SetRoot(&root)?;
            Ok(Self {
                _target: target,
                root,
                device,
                scratch: None,
            })
        }
    }
    pub(crate) fn removed(&self) -> bool {
        unsafe {
            !self
                .device
                .CheckDeviceState()
                .is_ok_and(|ready| ready.as_bool())
        }
    }

    pub(crate) fn create(&self) -> Fallible<Layer> {
        unsafe {
            let group = self.device.CreateVisual().map_err(error)?;
            let content = self.device.CreateVisual().map_err(error)?;
            let above = self.device.CreateVisual().map_err(error)?;
            group.AddVisual(&content, true, None).map_err(error)?;
            group.AddVisual(&above, true, None).map_err(error)?;
            Ok(Layer {
                group,
                content,
                fade: None,
                above,
                surface: None,
            })
        }
    }
    pub(crate) fn finish<'a>(
        &mut self,
        layers: impl Iterator<Item = &'a Layer>,
        reorder: bool,
    ) -> Fallible<()> {
        unsafe {
            if reorder {
                self.root.RemoveAllVisuals().map_err(error)?;
                for layer in layers {
                    self.root
                        .AddVisual(&layer.group, true, None)
                        .map_err(error)?;
                }
            }
            self.device.Commit().map_err(error)
        }
    }

    fn draw(
        &mut self,
        renderer: &mut Renderer,
        clear: Color,
        size: (u32, u32),
        surface: &IDCompositionSurface,
    ) -> Result<()> {
        let (w, h) = size;
        if self.scratch.as_ref().is_none_or(|(last, _)| *last != size) {
            let mut buffer = None;
            unsafe {
                renderer.gpu.device.CreateTexture2D(
                    &Renderer::target_desc(w, h),
                    None,
                    Some(&mut buffer),
                )?
            }
            self.scratch = Some((size, required(buffer)?));
        }
        let source = &self.scratch.as_ref().unwrap().1;
        renderer.draw(source, clear, w, h)?;
        unsafe {
            let mut offset = POINT::default();
            let dest: IDXGISurface = surface.BeginDraw(None, &mut offset)?;
            let result = dest.cast::<ID3D11Texture2D>().and_then(|target| {
                if offset.x < 0 || offset.y < 0 {
                    return Err(E_INVALIDARG.into());
                }
                renderer.gpu.context.CopySubresourceRegion(
                    &target,
                    0,
                    offset.x as u32,
                    offset.y as u32,
                    0,
                    source,
                    0,
                    None,
                );
                Ok(())
            });
            drop(dest);
            let ended = surface.EndDraw();
            result.and(ended)
        }
    }
}

impl Layer {
    pub(crate) fn target<'a>(&'a self, window: &'a Window) -> Fallible<LayerTarget<'a>> {
        Ok(LayerTarget {
            window,
            visual: &self.content,
        })
    }
    pub(crate) fn place(
        &mut self,
        platform: &mut Platform,
        placement: Option<LayerPlacement>,
    ) -> Fallible<()> {
        if let Some(p) = placement {
            let r = p.pixels();
            let visible = p.crop();
            let clip = D2D_RECT_F {
                left: visible.x as f32,
                top: visible.y as f32,
                right: visible.x as f32 + visible.width as f32,
                bottom: visible.y as f32 + visible.height as f32,
            };
            unsafe {
                self.content.SetOffsetX2(r.x as f32).map_err(error)?;
                self.content.SetOffsetY2(r.y as f32).map_err(error)?;
                self.content.SetClip2(&clip).map_err(error)?;
                if p.opacity < 1. {
                    let fade = match &self.fade {
                        Some(effect) => effect,
                        None => {
                            let effect = platform.device.CreateEffectGroup().map_err(error)?;
                            self.content.SetEffect(&effect).map_err(error)?;
                            self.fade.insert(effect)
                        }
                    };
                    fade.SetOpacity2(p.opacity).map_err(error)?;
                } else if self.fade.take().is_some() {
                    self.content.SetEffect(None).map_err(error)?;
                }
            }
        }
        Ok(())
    }
    pub(crate) fn foreground(
        &mut self,
        platform: &mut Platform,
        renderer: &mut Renderer,
        scene: &Scene,
        size: Size,
        scale: f32,
    ) -> Fallible<bool> {
        if scene.items.is_empty() {
            if self.surface.take().is_some() {
                unsafe { self.above.SetContent(None).map_err(error)? }
            }
            return Ok(false);
        }
        let dims = crate::instances::dimensions(size, scale, false)?;
        if self.surface.as_ref().is_none_or(|(last, _)| *last != dims) {
            let surface = unsafe {
                let surface = platform
                    .device
                    .CreateSurface(dims.0, dims.1, FORMAT, DXGI_ALPHA_MODE_PREMULTIPLIED)
                    .map_err(error)?;
                self.above.SetContent(&surface).map_err(error)?;
                surface
            };
            self.surface = Some((dims, surface));
        }
        renderer.prepare(scene, size, scale)?;
        platform
            .draw(
                renderer,
                scene.clear,
                dims,
                &self.surface.as_ref().unwrap().1,
            )
            .map_err(|e| {
                renderer.atlas = Atlas::new();
                error(e)
            })?;
        Ok(false)
    }
}

#[test]
fn cropped_visual_survives_fading_detachment_and_device_replacement() {
    use crate::{App, Rect};
    use windows::{
        Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP},
        core::w,
    };
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            320,
            200,
            None,
            None,
            None,
            None,
        )
        .unwrap()
    };
    for _ in 0..2 {
        let mut renderer =
            Renderer::with_window(hwnd, Gpu::create(D3D_DRIVER_TYPE_WARP).unwrap()).unwrap();
        let mut platform = Platform::attach(hwnd, &renderer).unwrap();
        let mut layer = platform.create().unwrap();
        let mut app = App::new(|ui| {
            ui.text("Above the page");
        });
        app.resize(Size::new(160., 100.), 2.);
        app.set_clear(Color::TRANSPARENT);
        let foreground = app.scene();
        for (x, opacity) in [(-10., 1.), (-21., 0.6), (-12., 0.3), (-12., 1.)] {
            let placement = LayerPlacement {
                bounds: Rect::new(x, 20., 180., 90.),
                viewport: Rect::new(5., 20., 150., 80.),
                scale: 2.,
                opacity,
                enabled: true,
                focused: false,
            };
            layer.place(&mut platform, Some(placement)).unwrap();
            layer
                .foreground(
                    &mut platform,
                    &mut renderer,
                    &foreground,
                    app.size(),
                    app.scale(),
                )
                .unwrap();
            renderer
                .render(&Scene::default(), app.size(), app.scale())
                .unwrap();
            platform.finish([&layer].into_iter(), true).unwrap();
            assert!(!platform.removed());
            layer.place(&mut platform, None).unwrap();
            platform.finish(std::iter::empty(), true).unwrap();
        }
        unsafe { renderer.gpu.device.GetDeviceRemovedReason().unwrap() }
    }
    unsafe { DestroyWindow(hwnd).unwrap() }
}
