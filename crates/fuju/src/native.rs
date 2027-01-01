//! Event-loop host. Use `run` for a single window, `run_windows` for several,
//! or `run_android` with a NativeActivity. Use [launch] for a custom event loop.
use crate::*;
#[cfg(not(target_os = "android"))]
use accesskit_winit::Adapter;
use accesskit_winit::{Event as Access, WindowEvent as AccessEvent};
use std::sync::Arc;
pub use winit;
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, LogicalSize},
    event::{Ime, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy},
    keyboard::{Key, PhysicalKey},
    window::{Window, WindowId},
};
#[cfg(target_os = "android")]
pub(crate) mod android;
#[cfg(target_vendor = "apple")]
mod apple_input;
mod environment;
mod images;
#[cfg(any(test, target_os = "android", target_vendor = "apple"))]
mod input;
pub use images::decode_image;
mod accessibility;
mod clipboard;
#[cfg(all(feature = "composition", not(target_os = "android")))]
pub mod composition;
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
mod application;
pub use application::{Application, ApplicationContext, ApplicationEvent, ApplicationProxy};
mod host;
pub use host::{NativeEvent, WindowContext, WindowProxy};

/// Initial configuration. An application owns its state across surface recreation.
pub struct WindowSpec {
    pub app: App,
    fonts: Fonts,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub backend: crate::gpu::GpuBackend,
    pub title: String,
    pub attributes: winit::window::WindowAttributes,
    hook: Option<host::Hook>,
    // The accessibility delegate belongs to the Activity, not its EGL/Vulkan surface.
    #[cfg(target_os = "android")]
    accessibility: Option<accesskit_android::InjectingAdapter>,
    #[cfg(all(target_os = "android", feature = "webview"))]
    paused_pages: Option<webview::WebViews>,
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
            #[cfg(target_os = "android")]
            accessibility: None,
            #[cfg(all(target_os = "android", feature = "webview"))]
            paused_pages: None,
            attributes: Window::default_attributes().with_inner_size(LogicalSize::new(900., 640.)),
        }
    }
}

#[cfg(not(target_os = "android"))]
pub fn run(title: impl Into<String>, build: impl FnOnce(&mut Ui)) -> Result<(), String> {
    run_windows(vec![WindowSpec::new(title, build)])
}

#[cfg(not(target_os = "android"))]
pub fn run_windows(windows: Vec<WindowSpec>) -> Result<(), String> {
    launch(
        EventLoop::<HostEvent>::with_user_event()
            .build()
            .map_err(|e| e.to_string())?,
        windows,
    )
}
#[cfg(target_os = "android")]
pub fn run_android(
    android: winit::platform::android::activity::AndroidApp,
    window: WindowSpec,
) -> Result<(), String> {
    use winit::platform::android::EventLoopBuilderExtAndroid;
    launch(
        EventLoop::<HostEvent>::with_user_event()
            .with_android_app(android)
            .build()
            .map_err(|e| e.to_string())?,
        vec![window],
    )
}

/// Event type for a caller-configured winit loop passed to [launch].
pub struct HostEvent(Message);

enum Message {
    Continue,
    Quit,
    Application(application::Posted),
    Run(WindowId, std::sync::Weak<()>, host::Posted),
    Wake(WindowId),
    #[cfg(any(target_os = "android", target_vendor = "apple"))]
    TextInput(i64, input::Update),
    #[cfg(target_os = "macos")]
    EditCommand(i64, i64, TextCommand),
    #[cfg(any(target_vendor = "apple", target_os = "windows"))]
    Environment(WindowId),
    #[cfg(target_os = "android")]
    AndroidBack(i64),
    #[cfg(target_os = "linux")]
    Preferences(environment::Desktop),
    Access(Access),
}
impl From<Access> for HostEvent {
    fn from(v: Access) -> Self {
        Self(Message::Access(v))
    }
}
struct Host {
    application: Application,
    started: bool,
    proxy: EventLoopProxy<HostEvent>,
    clipboard: Clipboard,
    #[cfg(target_os = "linux")]
    portal: environment::Portal,
    windows: Vec<Surface>,
    pending: std::collections::VecDeque<WindowSpec>,
    active: bool,
    error: Option<String>,
}
struct Surface {
    live: Arc<()>,
    #[cfg(target_vendor = "apple")]
    _settings: environment::Observer,
    #[cfg(feature = "webview")]
    webviews: webview::WebViews,
    #[cfg(all(feature = "composition", not(target_os = "android")))]
    composition: composition::Stack,
    renderer: Renderer,
    scene: Scene,
    #[cfg(not(target_os = "android"))]
    adapter: Adapter,
    window: Arc<Window>,
    pointer: Point,
    mods: Modifiers,
    pinch_scale: f32,
    rotation: f32,
    cursor: Cursor,
    ime: Option<InputPurpose>,
    #[cfg(target_os = "android")]
    keyboard: Option<android::ime::Keyboard>,
    #[cfg(target_vendor = "apple")]
    keyboard: Option<apple_input::Keyboard>,
    spec: WindowSpec,
}
/// Run the native host in a caller-built event loop. Configure platform
/// initialization, app identity and activation policy on its builder.
pub fn launch(events: EventLoop<HostEvent>, windows: Vec<WindowSpec>) -> Result<(), String> {
    if windows.is_empty() {
        return Ok(());
    }
    Application::new().launch(events, windows)
}
fn logical_key(key: &Key) -> String {
    match key {
        Key::Character(s) => s.to_string(),
        Key::Named(winit::keyboard::NamedKey::Super) => "Meta".into(),
        Key::Named(k) => format!("{k:?}"),
        Key::Dead(_) => "Dead".into(),
        _ => String::new(),
    }
}

fn key_input(event: &winit::event::KeyEvent, modifiers: Modifiers) -> KeyInput {
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    let unmodified = {
        use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
        let key = logical_key(&event.key_without_modifiers());
        (!key.is_empty()).then_some(key)
    };
    #[cfg(any(target_os = "ios", target_os = "android"))]
    let unmodified = None;
    use winit::keyboard::KeyCode;
    let code = match event.physical_key {
        PhysicalKey::Code(KeyCode::SuperLeft) => "MetaLeft".into(),
        PhysicalKey::Code(KeyCode::SuperRight) => "MetaRight".into(),
        PhysicalKey::Code(code) => format!("{code:?}"),
        _ => String::new(),
    };
    KeyInput {
        key: logical_key(&event.logical_key),
        code,
        unmodified,
        ime_action: None,
        text: event.text.as_ref().map(ToString::to_string),
        modifiers,
        down: event.state.is_pressed(),
        repeat: event.repeat,
    }
}

impl Surface {
    fn open(
        events: &ActiveEventLoop,
        proxy: EventLoopProxy<HostEvent>,
        mut spec: WindowSpec,
    ) -> Result<Self, String> {
        // Android applies immersive mode through the Activity. Keep the
        // requested state in the App across replacements of the surface.
        #[cfg(target_os = "android")]
        if spec.attributes.fullscreen.take().is_some() {
            spec.app.update_window(|info| info.fullscreen = true);
        }
        let attrs = spec
            .attributes
            .clone()
            .with_title(&spec.title)
            .with_visible(false);
        let window = Arc::new(events.create_window(attrs).map_err(|e| e.to_string())?);
        #[cfg(not(target_os = "android"))]
        let adapter = Adapter::with_event_loop_proxy(events, &window, proxy.clone());
        #[cfg(target_os = "ios")]
        environment::attach_scene(&window, spec.attributes.visible)?;
        let id = window.id();
        #[cfg(target_os = "windows")]
        environment::observe(&window, proxy.clone());
        #[cfg(target_vendor = "apple")]
        let observer = environment::Observer::new(id, proxy.clone());
        #[cfg(target_os = "android")]
        let keyboard = {
            use winit::platform::android::ActiveEventLoopExtAndroid;
            if spec.accessibility.is_none() {
                spec.accessibility =
                    android::accessibility::attach(events.android_app(), id, proxy.clone())?;
            }
            let input = android::ime::Keyboard::new(events.android_app(), proxy.clone());
            if input.is_none() {
                spec.app.update_window(|info| info.fullscreen = false);
            }
            input
        };
        #[cfg(target_vendor = "apple")]
        let keyboard = Some(apple_input::Keyboard::new(&window, proxy.clone())?);
        spec.app.set_waker(move || {
            let _ = proxy.send_event(HostEvent(Message::Wake(id)));
        });
        #[cfg(any(target_vendor = "apple", target_os = "windows"))]
        let renderer = {
            use raw_window_handle::HasWindowHandle;
            let handle = window.window_handle().map_err(|e| e.to_string())?.as_raw();
            // The renderer is dropped before the associated window on its UI thread.
            let mut renderer = unsafe { Renderer::new(handle) }?;
            renderer.set_fonts(spec.fonts.clone());
            renderer
        };
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let renderer = Renderer::with_backend(window.clone(), spec.fonts.clone(), spec.backend)?;
        let visible = spec.attributes.visible;
        let mut surface = Self {
            live: Arc::new(()),
            #[cfg(target_vendor = "apple")]
            _settings: observer,
            #[cfg(feature = "webview")]
            webviews: Default::default(),
            window,
            renderer,
            #[cfg(all(feature = "composition", not(target_os = "android")))]
            composition: Default::default(),
            scene: Scene::default(),
            #[cfg(not(target_os = "android"))]
            adapter,
            pointer: Point::ZERO,
            mods: Modifiers::default(),
            pinch_scale: 1.,
            rotation: 0.,
            cursor: Cursor::Default,
            spec,
            ime: None,
            #[cfg(any(target_os = "android", target_vendor = "apple"))]
            keyboard,
        };
        #[cfg(all(target_os = "android", feature = "webview"))]
        {
            use winit::platform::android::ActiveEventLoopExtAndroid;
            if let Some(pages) = surface.spec.paused_pages.take() {
                surface.webviews = pages;
            }
            surface.webviews.set_activity(events.android_app());
            surface.webviews.pause(false)?;
        }
        surface.update_window();
        surface.window.set_visible(visible);
        surface.preferences();
        surface.spec.app.update_window(|info| {
            info.suspended = false;
            info.focused = surface.window.has_focus();
        });
        surface.window.request_redraw();
        Ok(surface)
    }
    fn paint_once(&mut self) -> Result<(), String> {
        let app = &mut self.spec.app;
        #[cfg(all(feature = "composition", not(target_os = "android")))]
        self.composition
            .paint(app, &self.window, &mut self.renderer, &mut self.scene)?;
        #[cfg(not(all(feature = "composition", not(target_os = "android"))))]
        app.paint_current(&mut self.scene);
        self.renderer.render(&self.scene, app.size(), app.scale())
    }

    fn paint_frame(&mut self) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            if self.device_removed() {
                self.replace_device()?;
            }
            let result = self.paint_once();
            if result.is_err() && self.device_removed() {
                self.replace_device()?;
                return self.paint_once();
            }
            result
        }
        #[cfg(not(target_os = "windows"))]
        self.paint_once()
    }

    #[cfg(target_os = "windows")]
    fn device_removed(&self) -> bool {
        #[cfg(feature = "composition")]
        if self.composition.removed() {
            return true;
        }
        self.renderer.removed()
    }

    #[cfg(target_os = "windows")]
    fn replace_device(&mut self) -> Result<(), String> {
        // Drop clients and the old composition target before replacing the
        // swap chain. The next paint reattaches every visible client.
        #[cfg(feature = "composition")]
        {
            self.composition = Default::default();
        }
        self.renderer
            .recreate(&self.window, self.spec.fonts.clone())
    }

    fn update_access(&mut self) {
        #[cfg(not(target_os = "android"))]
        let adapter = &mut self.adapter;
        #[cfg(target_os = "android")]
        let Some(adapter) = self.spec.accessibility.as_mut() else {
            return;
        };
        adapter.update_if_active(|| accessibility::update(&self.spec.app, &self.spec.title));
    }
    fn input(&mut self, event: WindowEvent, clipboard: &mut Clipboard) -> Result<(), String> {
        let app = &mut self.spec.app;
        let scale = self.window.scale_factor();
        let pos = |p: winit::dpi::PhysicalPosition<f64>| {
            Point::new((p.x / scale) as f32, (p.y / scale) as f32)
        };
        let modifiers = self.mods;
        let position = self.pointer;
        let event = match event {
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.update_window();
                #[cfg(any(target_vendor = "apple", target_os = "android"))]
                self.preferences();
                self.window.request_redraw();
                return Ok(());
            }
            WindowEvent::ThemeChanged(theme) => {
                app.update_window(|info| info.preferences.colors = host::colors(theme));
                self.window.request_redraw();
                return Ok(());
            }
            WindowEvent::Occluded(value) => {
                app.update_window(|info| info.occluded = value);
                if !value {
                    self.window.request_redraw();
                }
                return Ok(());
            }
            WindowEvent::RedrawRequested => {
                let size = app.size();
                if size.width <= 0. || size.height <= 0. {
                    return Ok(());
                }
                app.tick();
                self.paint_frame()?;
                let app = &mut self.spec.app;
                #[cfg(feature = "webview")]
                self.webviews.sync(&self.window, app)?;
                let caret = app.caret();
                let purpose = app.input_purpose();
                #[cfg(any(target_os = "android", target_vendor = "apple"))]
                let purpose = if let Some(keyboard) = &mut self.keyboard {
                    keyboard.sync(app)?;
                    purpose.filter(|_| keyboard.mirror.current.is_none())
                } else {
                    purpose
                };
                if self.ime != purpose {
                    use winit::window::ImePurpose;
                    self.ime = purpose;
                    if let Some(purpose) = purpose {
                        self.window.set_ime_purpose(match purpose {
                            InputPurpose::Password => ImePurpose::Password,
                            InputPurpose::Terminal => ImePurpose::Terminal,
                            _ => ImePurpose::Normal,
                        });
                    }
                    self.window.set_ime_allowed(self.ime.is_some());
                }
                if let Some(c) = caret {
                    self.window.set_ime_cursor_area(
                        LogicalPosition::new(c.x, c.y),
                        LogicalSize::new(c.width, c.height),
                    );
                }
                self.update_cursor();
                self.update_access();
                if self.spec.app.needs_frame() {
                    self.window.request_redraw()
                }
                return Ok(());
            }
            WindowEvent::ModifiersChanged(m) => {
                let s = m.state();
                self.mods = Modifiers {
                    ctrl: s.control_key(),
                    meta: s.super_key(),
                    alt: s.alt_key(),
                    shift: s.shift_key(),
                };
                Event::ModifiersChanged(self.mods)
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = pos(position);
                Event::PointerMove(self.pointer)
            }
            WindowEvent::CursorLeft { .. } => Event::PointerLeave,
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    MouseButton::Left => Button::Primary,
                    MouseButton::Right => Button::Secondary,
                    MouseButton::Middle => Button::Middle,
                    MouseButton::Back => Button::Other(4),
                    MouseButton::Forward => Button::Other(5),
                    MouseButton::Other(i) => Button::Other(i),
                };
                if state.is_pressed() {
                    Event::PointerDown {
                        position,
                        button,
                        modifiers,
                    }
                } else {
                    Event::PointerUp {
                        position,
                        button,
                        modifiers,
                    }
                }
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                let notched = matches!(delta, MouseScrollDelta::LineDelta(..));
                let delta = match delta {
                    MouseScrollDelta::LineDelta(x, y) => Point::new(-x * 32., -y * 32.),
                    MouseScrollDelta::PixelDelta(p) => Point::ZERO - pos(p),
                };
                app.wheel(
                    position,
                    delta,
                    modifiers,
                    notched,
                    (!notched).then(|| touch_phase(phase)),
                );
                self.after_input();
                return Ok(());
            }
            WindowEvent::PinchGesture { delta, phase, .. } if delta.is_finite() => {
                if phase == TouchPhase::Started {
                    self.pinch_scale = 1.;
                    self.rotation = 0.;
                }
                self.pinch_scale = (self.pinch_scale * (1. + delta as f32)).clamp(0.001, 1000.);
                Event::Pinch {
                    phase: touch_phase(phase),
                    center: position,
                    scale: self.pinch_scale,
                    rotation: self.rotation,
                }
            }
            WindowEvent::RotationGesture { delta, phase, .. } if delta.is_finite() => {
                if phase == TouchPhase::Started {
                    self.pinch_scale = 1.;
                    self.rotation = 0.;
                }
                self.rotation -= delta.to_radians();
                Event::Pinch {
                    phase: touch_phase(phase),
                    center: position,
                    scale: self.pinch_scale,
                    rotation: self.rotation,
                }
            }
            WindowEvent::Touch(t) => {
                let phase = touch_phase(t.phase);
                app.touch(t.id, phase, pos(t.location));
                self.after_input();
                return Ok(());
            }
            WindowEvent::Ime(Ime::Preedit(text, range)) => Event::Preedit {
                text,
                selection: range.map(|(a, b)| a..b),
            },
            WindowEvent::Ime(Ime::Commit(text)) => Event::Text(text),
            WindowEvent::Ime(Ime::Disabled) => Event::Preedit {
                text: String::new(),
                selection: None,
            },
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                let input = key_input(&event, modifiers);
                let down = input.down;
                let paste = down
                    && app.editing_convention().command(&input.key, modifiers)
                        == Some(TextCommand::Paste);
                let focused = app.focused();
                let handled = app.key_input_with_clipboard(input, |text| clipboard.write(text));
                // An event handler may have removed or replaced the editor.
                if app.focused() != focused {
                    self.after_input();
                    return Ok(());
                }
                if !handled && paste {
                    if let Some(s) = clipboard.read() {
                        app.event(Event::Paste(s));
                    }
                } else if !handled
                    && down
                    && !modifiers.meta
                    && (!modifiers.ctrl || modifiers.alt)
                    && let Some(text) = event.text
                    && text.chars().all(|c| !c.is_control())
                {
                    app.event(Event::Text(text.to_string()));
                }
                self.after_input();
                return Ok(());
            }
            WindowEvent::HoveredFile(file) => {
                app.drag_external(DragData::new(vec![file]), position);
                self.after_input();
                return Ok(());
            }
            WindowEvent::HoveredFileCancelled => {
                app.cancel_drag();
                self.after_input();
                return Ok(());
            }
            WindowEvent::DroppedFile(file) => {
                app.drop_files(vec![file], position);
                self.after_input();
                return Ok(());
            }
            WindowEvent::Focused(value) => {
                if !value {
                    self.mods = Modifiers::default();
                }
                Event::WindowFocus(value)
            }
            _ => return Ok(()),
        };
        app.event(event);
        self.after_input();
        Ok(())
    }
    fn update_cursor(&mut self) {
        let cursor = self.spec.app.cursor();
        if self.cursor == cursor {
            return;
        }
        self.cursor = cursor;
        self.window.set_cursor_visible(cursor != Cursor::Hidden);
        use winit::window::CursorIcon as Icon;
        self.window.set_cursor(match cursor {
            Cursor::Default | Cursor::Hidden => Icon::Default,
            Cursor::Pointer => Icon::Pointer,
            Cursor::Text => Icon::Text,
            Cursor::VerticalText => Icon::VerticalText,
            Cursor::Crosshair => Icon::Crosshair,
            Cursor::Grab => Icon::Grab,
            Cursor::Grabbing => Icon::Grabbing,
            Cursor::NotAllowed => Icon::NotAllowed,
            Cursor::Copy => Icon::Copy,
            Cursor::Alias => Icon::Alias,
            Cursor::ContextMenu => Icon::ContextMenu,
            Cursor::Help => Icon::Help,
            Cursor::Wait => Icon::Wait,
            Cursor::Progress => Icon::Progress,
            Cursor::Move => Icon::Move,
            Cursor::ResizeHorizontal => Icon::EwResize,
            Cursor::ResizeVertical => Icon::NsResize,
            Cursor::ResizeNwSe => Icon::NwseResize,
            Cursor::ResizeNeSw => Icon::NeswResize,
            Cursor::ResizeColumn => Icon::ColResize,
            Cursor::ResizeRow => Icon::RowResize,
            Cursor::ZoomIn => Icon::ZoomIn,
            Cursor::ZoomOut => Icon::ZoomOut,
        });
    }
    fn after_input(&mut self) {
        self.update_cursor();
        if self.spec.app.needs_frame() {
            self.window.request_redraw()
        }
    }
}

impl Host {
    fn with_boundary(
        &mut self,
        events: &ActiveEventLoop,
        f: impl FnOnce(&mut Self) -> Result<(), String>,
    ) {
        if self.error.is_some() {
            return;
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            f(self)?;
            self.service(events)
        }));
        if let Err(e) = result.unwrap_or_else(|_| Err("Application callback panicked".to_owned())) {
            for surface in &mut self.windows {
                surface.spec.app.mark_failed()
            }
            self.error = Some(e);
            events.exit();
        }
    }
}
impl ApplicationHandler<HostEvent> for Host {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        self.with_boundary(events, |host| {
            if !host.active {
                host.active = true;
                if host.started {
                    host.application_event(events, ApplicationEvent::Resumed);
                } else {
                    host.started = true;
                    host.application_event(events, ApplicationEvent::Started);
                }
                for i in 0..host.windows.len() {
                    let s = &mut host.windows[i];
                    s.spec.app.update_window(|info| info.suspended = false);
                    s.update_window();
                    s.preferences();
                    s.window.request_redraw();
                    host.notify(events, i, NativeEvent::Resumed);
                }
            }
            Ok(())
        });
    }
    fn suspended(&mut self, events: &ActiveEventLoop) {
        self.with_boundary(events, |host| {
            if !host.active {
                return Ok(());
            }
            host.active = false;
            host.application_event(events, ApplicationEvent::Suspended);
            for i in 0..host.windows.len() {
                let app = &mut host.windows[i].spec.app;
                app.update_window(|info| info.suspended = true);
                app.flush();
                host.notify(events, i, NativeEvent::Suspended);
            }
            #[cfg(target_os = "android")]
            for s in host.windows.drain(..) {
                #[cfg(feature = "webview")]
                let mut s = s;
                #[cfg(feature = "webview")]
                {
                    s.webviews.pause(true)?;
                    s.spec.paused_pages = Some(s.webviews);
                }
                host.pending.push_back(s.spec);
            }
            Ok(())
        })
    }
    fn exiting(&mut self, events: &ActiveEventLoop) {
        self.with_boundary(events, |host| {
            host.active = false;
            host.application_event(events, ApplicationEvent::Exiting);
            Ok(())
        })
    }
    fn memory_warning(&mut self, events: &ActiveEventLoop) {
        self.with_boundary(events, |host| {
            host.application_event(events, ApplicationEvent::LowMemory);
            for i in 0..host.windows.len() {
                host.notify(events, i, NativeEvent::LowMemory);
            }
            Ok(())
        })
    }
    fn window_event(&mut self, events: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.with_boundary(events, |host| {
            let Some(i) = host.windows.iter().position(|s| s.window.id() == id) else {
                return Ok(());
            };
            let s = &mut host.windows[i];
            #[cfg(not(target_os = "android"))]
            s.adapter.process_event(&s.window, &event);
            if matches!(
                event,
                WindowEvent::Focused(true) | WindowEvent::ThemeChanged(_)
            ) {
                s.preferences();
            }
            let handled = host.notify(events, i, NativeEvent::Window(&event));
            let s = &mut host.windows[i];
            if matches!(event, WindowEvent::CloseRequested | WindowEvent::Destroyed) {
                if matches!(event, WindowEvent::Destroyed) || s.spec.app.allow_close() {
                    host.close(events, i);
                }
                return Ok(());
            }
            let redraw = matches!(event, WindowEvent::RedrawRequested);
            if !handled
                || matches!(
                    event,
                    WindowEvent::Resized(_)
                        | WindowEvent::ScaleFactorChanged { .. }
                        | WindowEvent::RedrawRequested
                        | WindowEvent::Focused(_)
                        | WindowEvent::ThemeChanged(_)
                        | WindowEvent::Occluded(_)
                        | WindowEvent::ModifiersChanged(_)
                )
            {
                #[cfg(target_os = "linux")]
                let changed = matches!(
                    event,
                    WindowEvent::Resized(_)
                        | WindowEvent::ScaleFactorChanged { .. }
                        | WindowEvent::ThemeChanged(_)
                );
                s.input(event, &mut host.clipboard)?;
                #[cfg(target_os = "linux")]
                if changed {
                    host.portal.current.apply(s);
                }
                if redraw && s.spec.app.size().width > 0. && s.spec.app.size().height > 0. {
                    host.notify(events, i, NativeEvent::Presented);
                }
            }
            Ok(())
        })
    }
    fn user_event(&mut self, events: &ActiveEventLoop, event: HostEvent) {
        self.with_boundary(events, |host| {
            let (id, access) = match event.0 {
                Message::Continue => return Ok(()),
                Message::Quit => {
                    host.quit(events);
                    return Ok(());
                }
                Message::Application(work) => {
                    host.application_work(events, work);
                    return Ok(());
                }
                Message::Run(id, live, work) => {
                    if let Some(i) = host
                        .windows
                        .iter()
                        .position(|s| s.window.id() == id && live.ptr_eq(&Arc::downgrade(&s.live)))
                    {
                        work(&mut host.context(events, i));
                        host.windows[i].spec.app.flush();
                    }
                    return Ok(());
                }
                #[cfg(any(target_vendor = "apple", target_os = "windows"))]
                Message::Environment(id) => {
                    if let Some(s) = host.windows.iter_mut().find(|s| s.window.id() == id) {
                        s.preferences();
                        s.spec.app.flush();
                    }
                    return Ok(());
                }
                #[cfg(target_os = "linux")]
                Message::Preferences(desktop) => {
                    host.portal.current = desktop;
                    for s in &mut host.windows {
                        desktop.apply(s);
                        s.spec.app.flush();
                    }
                    return Ok(());
                }
                #[cfg(target_os = "android")]
                Message::AndroidBack(id) => {
                    if let Some(surface) = host
                        .windows
                        .iter_mut()
                        .find(|s| s.keyboard.as_ref().is_some_and(|k| k.id == id))
                    {
                        surface.spec.app.go_back();
                        surface.after_input();
                    }
                    return Ok(());
                }
                #[cfg(any(target_os = "android", target_vendor = "apple"))]
                Message::TextInput(id, update) => {
                    for surface in &mut host.windows {
                        if let Some(k) = &mut surface.keyboard
                            && k.id == id
                        {
                            k.mirror.receive(&mut surface.spec.app, update);
                            surface.window.request_redraw();
                            break;
                        }
                    }
                    return Ok(());
                }
                #[cfg(target_os = "macos")]
                Message::EditCommand(id, session, command) => {
                    for surface in &mut host.windows {
                        let Some(k) = &surface.keyboard else { continue };
                        if k.id != id {
                            continue;
                        }
                        let app = &mut surface.spec.app;
                        app.flush();
                        if !k.mirror.accepts(app, session) {
                            break;
                        }
                        let handled = app.event_with_clipboard(Event::TextCommand(command), |s| {
                            host.clipboard.write(s)
                        });
                        if !handled
                            && command == TextCommand::Paste
                            && k.mirror.accepts(app, session)
                            && let Some(text) = host.clipboard.read()
                        {
                            app.event(Event::Paste(text));
                        }
                        surface.after_input();
                        break;
                    }
                    return Ok(());
                }
                Message::Wake(id) => (id, None),
                Message::Access(e) => (e.window_id, Some(e.window_event)),
            };
            let Some(s) = host.windows.iter_mut().find(|s| s.window.id() == id) else {
                return Ok(());
            };
            let app = &mut s.spec.app;
            app.flush();
            match access {
                Some(AccessEvent::InitialTreeRequested) => s.update_access(),
                Some(AccessEvent::ActionRequested(req)) => accessibility::act(app, req),
                _ => (),
            }
            s.after_input();
            Ok(())
        })
    }
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        self.with_boundary(events, |host| {
            use std::time::Instant;
            use winit::event_loop::ControlFlow;
            if !host.active {
                events.set_control_flow(ControlFlow::Wait);
                return Ok(());
            }
            let mut deadline = None;
            for surface in &mut host.windows {
                #[cfg(target_os = "android")]
                environment::content_area(
                    &mut surface.spec.app,
                    &surface.window,
                    surface.keyboard.as_ref().and_then(|k| k.mirror.safe_area),
                );
                let size = surface.spec.app.size();
                if size.width <= 0. || size.height <= 0. {
                    continue;
                }
                let next = surface.spec.app.next_wake();
                #[cfg(all(target_os = "linux", feature = "webview"))]
                let next = if surface.webviews.pump() {
                    let interval = std::time::Duration::from_millis(16);
                    Some(next.map_or(interval, |t| t.min(interval)))
                } else {
                    next
                };
                if let Some(remaining) = next {
                    if remaining.is_zero() {
                        surface.window.request_redraw();
                    } else if let Some(at) = Instant::now().checked_add(remaining) {
                        deadline = Some(deadline.map_or(at, |old: Instant| old.min(at)))
                    }
                }
            }
            events.set_control_flow(deadline.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
            Ok(())
        })
    }
}

fn touch_phase(phase: TouchPhase) -> Touch {
    match phase {
        TouchPhase::Started => Touch::Start,
        TouchPhase::Moved => Touch::Move,
        TouchPhase::Ended => Touch::End,
        TouchPhase::Cancelled => Touch::Cancel,
    }
}
