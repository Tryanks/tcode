use crate::*;
const CARET_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);
mod accessibility;
mod clipboard;
mod images;
#[cfg(any(test, target_os = "android", target_vendor = "apple"))]
mod input;
pub use images::decode_image;
#[cfg(target_os = "android")]
mod activity;
#[cfg(target_os = "android")]
pub(crate) mod android;
#[cfg(target_os = "android")]
pub use activity::*;
#[cfg(not(target_os = "android"))]
mod runner;
#[cfg(not(target_os = "android"))]
pub use runner::*;
#[cfg(not(target_os = "android"))]
pub use winit;
#[cfg(not(target_os = "android"))]
use winit::{dpi::LogicalSize, window::Window};
type Hook = Box<dyn FnMut(&mut WindowContext<'_>, NativeEvent<'_>) -> bool>;
type Work = Box<dyn FnOnce(&mut WindowContext<'_>)>;
struct Invoke(Work);

#[cfg(target_vendor = "apple")]
pub use crate::apple::{Fonts, Renderer};
#[cfg(target_os = "windows")]
pub use crate::win::{Fonts, Renderer};
#[cfg(any(target_os = "android", target_os = "linux"))]
pub use crate::{PortableFonts as Fonts, gpu::Renderer};
pub use clipboard::Clipboard;
#[cfg(target_os = "android")]
pub use clipboard::ClipboardDocument;
pub use raw_window_handle;
pub enum NativeEvent<'a> {
    Opened,
    #[cfg(not(target_os = "android"))]
    Window(&'a winit::event::WindowEvent),
    #[cfg(target_os = "android")]
    Window(&'a android_activity::MainEvent<'a>),
    Presented,
    Suspended,
    Resumed,
    LowMemory,
    Closing,
}

impl WindowContext<'_> {
    pub fn capture(&mut self) -> Result<Image, String> {
        self.capture_region(self.app.size().into())
    }

    /// Capture the intersection with the window, in logical coordinates.
    /// This does not advance the clock, swap buffers or eat the next redraw.
    pub fn capture_region(&mut self, rect: Rect) -> Result<Image, String> {
        let size = self.app.size();
        let area = rect.intersection(size.into());
        if area.is_empty() {
            return Err("Empty capture area".into());
        }
        let mut scene = self.app.snapshot();
        if area != Rect::from(size) {
            scene = scene.crop(area);
        }
        self.renderer
            .render_pixels(&scene, area.size(), self.app.scale())
    }

    /// Replace this window's application fonts, including the set used on resume.
    /// An empty slice restores system fonts alone.
    pub fn set_fonts(&mut self, faces: &[Typeface]) -> Result<(), String> {
        let fonts = load_faces(faces)?;
        self.app.set_text_system(fonts.clone());
        self.renderer.set_fonts(fonts.clone());
        *self.fonts = fonts;
        Ok(())
    }
    pub fn action<A: 'static>(&mut self, action: A) -> bool {
        self.app.action(action)
    }
}

pub struct WindowSpec {
    pub app: App,
    fonts: Fonts,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub backend: crate::gpu::GpuBackend,
    pub title: String,
    #[cfg(not(target_os = "android"))]
    pub attributes: winit::window::WindowAttributes,
    hook: Option<Hook>,
}
fn load_faces(faces: &[Typeface]) -> Result<Fonts, String> {
    #[cfg(any(target_vendor = "apple", target_os = "windows"))]
    {
        Fonts::with_faces(faces)
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        Ok(Fonts::with_faces(faces))
    }
}
impl WindowSpec {
    /// Create an independent target with the same font inventory and GPU
    /// preference as this window. No native window or event loop is needed.
    pub fn offscreen_renderer(&self) -> Result<Renderer, String> {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let mut renderer = Renderer::offscreen_with_backend(self.backend)?;
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let mut renderer = Renderer::offscreen()?;
        renderer.set_fonts(self.fonts.clone());
        Ok(renderer)
    }

    /// Use the same application fonts for layout and painting, without installing
    /// them for other windows or applications.
    pub fn with_fonts(mut self, faces: &[Typeface]) -> Result<Self, String> {
        self.fonts = load_faces(faces)?;
        self.app.set_text_system(self.fonts.clone());
        Ok(self)
    }
    pub fn new(title: impl Into<String>, build: impl FnOnce(&mut Ui)) -> Self {
        Self::mount(title, Fonts::default(), build)
    }
    /// Install application fonts before the first binding or measurement runs.
    pub fn new_with_fonts(
        title: impl Into<String>,
        faces: &[Typeface],
        build: impl FnOnce(&mut Ui),
    ) -> Result<Self, String> {
        Ok(Self::mount(title, load_faces(faces)?, build))
    }
    fn mount(title: impl Into<String>, fonts: Fonts, build: impl FnOnce(&mut Ui)) -> Self {
        let mut app = App::with_text_system(fonts.clone(), |_| {});
        app.system_caret_blink(CARET_INTERVAL);
        #[cfg(target_vendor = "apple")]
        app.set_editing_convention(EditingConvention::Apple);
        App::mount(&mut app, build);
        Self {
            app,
            fonts,
            #[cfg(any(target_os = "linux", target_os = "android"))]
            backend: Default::default(),
            title: title.into(),
            hook: None,
            #[cfg(not(target_os = "android"))]
            attributes: Window::default_attributes().with_inner_size(LogicalSize::new(900., 640.)),
        }
    }
}

impl WindowSpec {
    pub fn on_event(
        mut self,
        f: impl FnMut(&mut WindowContext<'_>, NativeEvent<'_>) -> bool + 'static,
    ) -> Self {
        self.hook = Some(Box::new(f));
        self
    }
}
impl WindowHandle {
    pub fn native(self, cx: &mut Cx, work: impl FnOnce(&mut WindowContext<'_>) + 'static) {
        self.request(cx, WindowRequest::Host(Box::new(Invoke(Box::new(work)))));
    }
}
impl Clipboard {
    fn dispatch_key(&mut self, app: &mut App, input: KeyInput) -> bool {
        let down = input.down;
        let modifiers = input.modifiers;
        let paste = down
            && app.editing_convention().command(&input.key, modifiers) == Some(TextCommand::Paste);
        let focused = app.focused();
        let text = input.text.clone();
        if app.key_input_with_clipboard(input, |text| self.write(text)) || app.focused() != focused
        {
            return true;
        }
        if paste {
            return self.read().is_some_and(|s| app.event(Event::Paste(s)));
        }
        down && !modifiers.meta
            && (!modifiers.ctrl || modifiers.alt)
            && text.is_some_and(|s| {
                !s.is_empty() && s.chars().all(|c| !c.is_control()) && app.event(Event::Text(s))
            })
    }

    fn resolve_read(
        &mut self,
        app: &mut App,
        format: ClipboardFormat,
        reply: Reply<Option<String>>,
    ) {
        if reply.is_live(app) {
            let value = match format {
                ClipboardFormat::Text => self.read(),
                ClipboardFormat::Html => self.read_html(),
            };
            reply.resolve(app, value);
        }
    }

    fn resolve_write(
        &mut self,
        app: &mut App,
        text: String,
        html: Option<String>,
        reply: Option<Reply<bool>>,
    ) {
        let copied = match html {
            Some(markup) => self.write_html(markup, text),
            None => self.write(text),
        };
        if let Some(done) = reply {
            done.resolve(app, copied);
        }
    }
}
