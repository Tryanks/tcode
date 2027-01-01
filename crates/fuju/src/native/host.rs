//! UI-thread access to a live window. Native handles never enter the UI tree.
use super::*;
use std::{collections::VecDeque, sync::Weak};
use winit::window::Theme;

pub(super) type Hook = Box<dyn FnMut(&mut WindowContext<'_>, NativeEvent<'_>) -> bool>;
type Work = Box<dyn FnOnce(&mut WindowContext<'_>)>;
pub(super) type Posted = Box<dyn FnOnce(&mut WindowContext<'_>) + Send>;
struct Invoke(Work);

/// Lifecycle notifications for the native surface. Android can replace a
/// surface while the application and its state stay alive.
pub enum NativeEvent<'a> {
    Opened,
    Window(&'a WindowEvent),
    Presented,
    Suspended,
    Resumed,
    LowMemory,
    Closing,
}

/// The context is valid for one event, after dropping all UI tree borrows.
pub struct WindowContext<'a> {
    pub window: &'a Window,
    pub app: &'a mut App,
    pub events: &'a ActiveEventLoop,
    pub clipboard: &'a mut Clipboard,
    #[cfg(feature = "webview")]
    pub webviews: &'a mut webview::WebViews,
    #[cfg(target_os = "ios")]
    paste_target: Option<std::ptr::NonNull<std::ffi::c_void>>,
    fonts: &'a mut Fonts,
    renderer: &'a mut Renderer,
    proxy: WindowProxy,
    pending: &'a mut VecDeque<WindowSpec>,
}
impl WindowContext<'_> {
    /// A borrowed UIKit UIPasteConfigurationSupporting object. An application
    /// can use it as the weak target of a UIPasteControl on the main thread.
    /// The object belongs to the window. Do not modify it or retain the pointer.
    #[cfg(target_os = "ios")]
    pub fn ios_paste_target(&self) -> Option<std::ptr::NonNull<std::ffi::c_void>> {
        self.paste_target
    }

    /// Capture the current scene at window scale. This draws to a separate
    /// texture. OS decorations and overlay views have their own surfaces.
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
    /// Enqueue another top-level window. This accepts UI-local captures.
    pub fn open(&mut self, window: WindowSpec) {
        self.pending.push_back(window);
    }
    /// An address independent of this window's lifetime.
    pub fn application(&self) -> ApplicationProxy {
        ApplicationProxy(self.proxy.events.clone())
    }
    pub fn proxy(&self) -> WindowProxy {
        self.proxy.clone()
    }
    /// Route a menu action through the current keyboard focus chain.
    pub fn action<A: 'static>(&mut self, action: A) -> bool {
        self.app.action(action)
    }
    /// Ask every live window for permission before exiting.
    pub fn quit(&self) {
        let _ = self.proxy.events.send_event(HostEvent(Message::Quit));
    }
}

/// A worker can schedule UI work without retaining a native surface.
/// A replacement surface never receives callbacks for the old one.
#[derive(Clone)]
pub struct WindowProxy {
    events: EventLoopProxy<HostEvent>,
    id: WindowId,
    live: Weak<()>,
}
impl WindowProxy {
    pub fn id(&self) -> WindowId {
        self.id
    }
    pub fn is_alive(&self) -> bool {
        self.live.strong_count() > 0
    }
    pub fn post(
        &self,
        work: impl FnOnce(&mut WindowContext<'_>) + Send + 'static,
    ) -> Result<(), Gone> {
        if !self.is_alive() {
            return Err(Gone);
        }
        self.events
            .send_event(HostEvent(Message::Run(
                self.id,
                self.live.clone(),
                Box::new(work),
            )))
            .map_err(|_| Gone)
    }
    pub fn action<A: Send + 'static>(&self, action: A) -> Result<(), Gone> {
        self.post(move |cx| {
            cx.action(action);
        })
    }
}

impl WindowSpec {
    /// Install a native surface delegate. Returning true consumes input.
    /// Resize, painting, focus and lifetime events always reach the host.
    pub fn on_event(
        mut self,
        f: impl FnMut(&mut WindowContext<'_>, NativeEvent<'_>) -> bool + 'static,
    ) -> Self {
        self.hook = Some(Box::new(f));
        self
    }
    /// Configure the native window before it is created.
    pub fn attributes(mut self, attributes: winit::window::WindowAttributes) -> Self {
        self.attributes = attributes;
        self
    }
}

impl WindowHandle {
    /// Run native work on the window thread after the current callback
    /// and its UI updates finish. A non-native host can ignore this request.
    pub fn native(self, cx: &mut Cx, work: impl FnOnce(&mut WindowContext<'_>) + 'static) {
        self.request(cx, WindowRequest::Host(Box::new(Invoke(Box::new(work)))));
    }
    pub fn open(self, cx: &mut Cx, window: impl FnOnce() -> WindowSpec + 'static) {
        self.native(cx, move |host| host.open(window()));
    }
}

impl Surface {
    pub(super) fn update_window(&mut self) {
        let window = &self.window;
        let scale = window.scale_factor();
        // UIKit's inner size already excludes the safe area. Input,
        // the Metal layer and the web children all use the full view.
        #[cfg(target_os = "ios")]
        let physical = window.outer_size();
        #[cfg(not(target_os = "ios"))]
        let physical = window.inner_size();
        let logical = physical.to_logical::<f32>(scale);
        self.spec.app.update_window(|info| {
            info.size = Size::new(logical.width, logical.height);
            info.scale = scale as f32;
            #[cfg(not(target_os = "android"))]
            {
                info.fullscreen = window.fullscreen().is_some();
            }
            info.maximized = window.is_maximized();
            if let Some(theme) = window.theme() {
                info.preferences.colors = colors(theme);
            }
        });
    }
}
pub(super) fn colors(theme: Theme) -> ColorScheme {
    match theme {
        Theme::Dark => ColorScheme::Dark,
        Theme::Light => ColorScheme::Light,
    }
}

impl Host {
    pub(super) fn context<'a>(
        &'a mut self,
        events: &'a ActiveEventLoop,
        index: usize,
    ) -> WindowContext<'a> {
        let surface = &mut self.windows[index];
        WindowContext {
            app: &mut surface.spec.app,
            #[cfg(target_os = "ios")]
            paste_target: surface
                .keyboard
                .as_ref()
                .and_then(|k| std::ptr::NonNull::new(k.paste_target())),
            fonts: &mut surface.spec.fonts,
            renderer: &mut surface.renderer,
            window: &surface.window,
            clipboard: &mut self.clipboard,
            events,
            pending: &mut self.pending,
            #[cfg(feature = "webview")]
            webviews: &mut surface.webviews,
            proxy: WindowProxy {
                events: self.proxy.clone(),
                id: surface.window.id(),
                live: Arc::downgrade(&surface.live),
            },
        }
    }
    pub(super) fn notify(
        &mut self,
        events: &ActiveEventLoop,
        index: usize,
        event: NativeEvent<'_>,
    ) -> bool {
        let Some(mut handler) = self.windows[index].spec.hook.take() else {
            return false;
        };
        let result = handler(&mut self.context(events, index), event);
        self.windows[index].spec.hook = Some(handler);
        result
    }
    pub(super) fn close(&mut self, events: &ActiveEventLoop, index: usize) {
        self.notify(events, index, NativeEvent::Closing);
        #[cfg(feature = "webview")]
        self.windows[index].webviews.clear();
        let id = self.windows[index].window.id();
        self.windows.remove(index);
        self.application_event(events, ApplicationEvent::WindowClosed(id));
    }
    pub(super) fn quit(&mut self, events: &ActiveEventLoop) {
        if self.windows.iter_mut().all(|w| w.spec.app.allow_close()) {
            for i in (0..self.windows.len()).rev() {
                self.close(events, i)
            }
            self.pending.clear();
            events.exit();
        }
    }
    /// Commands can enqueue further work. Limit consecutive passes so
    /// callbacks that continually enqueue themselves cannot stall dispatch.
    pub(super) fn service(&mut self, events: &ActiveEventLoop) -> Result<(), String> {
        if !self.active || events.exiting() {
            return Ok(());
        }
        for _ in 0..32 {
            let opening = self.pending.len();
            for _ in 0..opening {
                let spec = self.pending.pop_front().unwrap();
                let surface = Surface::open(events, self.proxy.clone(), spec)?;
                let index = self.windows.len();
                self.windows.push(surface);
                #[cfg(target_os = "linux")]
                self.portal.current.apply(&mut self.windows[index]);
                self.notify(events, index, NativeEvent::Opened);
                let id = self.windows[index].window.id();
                self.application_event(events, ApplicationEvent::WindowOpened(id));
                self.windows[index].spec.app.flush();
            }
            let mut did_work = false;
            for index in (0..self.windows.len()).rev() {
                if !self.windows[index].spec.app.has_window_requests() {
                    continue;
                }
                did_work = true;
                let requests = self.windows[index].spec.app.take_window_requests();
                for request in requests {
                    let s = &mut self.windows[index];
                    match request {
                        WindowRequest::Title(title) => {
                            s.window.set_title(&title);
                            s.spec.title = title;
                            s.update_access();
                        }
                        WindowRequest::Fullscreen(want) => {
                            #[cfg(target_os = "android")]
                            if s.keyboard.is_some() {
                                s.spec.app.update_window(|info| info.fullscreen = want);
                                s.window.request_redraw();
                            }
                            #[cfg(not(target_os = "android"))]
                            {
                                s.window.set_fullscreen(
                                    want.then_some(winit::window::Fullscreen::Borderless(None)),
                                );
                                s.update_window();
                            }
                        }
                        WindowRequest::ReadClipboard { format, reply } => {
                            if reply.is_live(&s.spec.app) {
                                let value = match format {
                                    ClipboardFormat::Text => self.clipboard.read(),
                                    ClipboardFormat::Html => self.clipboard.read_html(),
                                };
                                reply.resolve(&mut s.spec.app, value);
                            }
                        }
                        WindowRequest::WriteClipboardPng { png, reply } => {
                            let copied = self.clipboard.write_png(&png);
                            reply.resolve(&mut s.spec.app, copied);
                        }
                        WindowRequest::WriteClipboard { text, html, reply } => {
                            let copied = match html {
                                Some(markup) => self.clipboard.write_html(markup, text),
                                None => self.clipboard.write(text),
                            };
                            if let Some(done) = reply {
                                done.resolve(&mut s.spec.app, copied);
                            }
                        }
                        WindowRequest::Focus => s.window.focus_window(),
                        WindowRequest::ShowKeyboard(id) => {
                            if s.spec.app.focused() == Some(id)
                                && s.spec.app.input_purpose().is_some()
                            {
                                #[cfg(any(target_os = "android", target_vendor = "apple"))]
                                if let Some(k) = &s.keyboard {
                                    k.show()?;
                                    continue;
                                }
                                s.window.set_ime_allowed(true);
                            }
                        }
                        WindowRequest::Redraw => s.window.request_redraw(),
                        WindowRequest::RequestClose if !s.spec.app.allow_close() => {}
                        WindowRequest::Close | WindowRequest::RequestClose => {
                            self.close(events, index);
                            break;
                        }
                        WindowRequest::Host(value) => {
                            if let Ok(invoke) = value.downcast::<Invoke>() {
                                (invoke.0)(&mut self.context(events, index));
                            }
                        }
                    }
                }
            }
            if self.pending.is_empty() && !did_work {
                break;
            }
        }
        if self.windows.is_empty() && self.pending.is_empty() && !self.application.keep_alive {
            events.exit();
            return Ok(());
        }
        for surface in &mut self.windows {
            if surface.spec.app.needs_frame() {
                // A second key can arrive before the next display callback.
                #[cfg(target_os = "macos")]
                if let Some(input) = &mut surface.keyboard {
                    input.sync(&surface.spec.app)?;
                }
                surface.window.request_redraw();
            }
        }
        if !self.pending.is_empty() {
            let _ = self.proxy.send_event(HostEvent(Message::Continue));
        }
        Ok(())
    }
}
