use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use crate::scene::{Component, IntoWidget, Widget};
use crate::session::{ClientUi, ModelCx, Surface};
use fuju::native::composition::{LayerClient, LayerPlacement};
use fuju::{Addr, Button, Cursor, Cx, Event, Modifiers, Point, Rect, ScrollSource, Size};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2CompositionControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, CursorChangedEventHandler,
    ExecuteScriptCompletedHandler, FocusChangedEventHandler,
};
use windows::Win32::Foundation::{E_POINTER, HWND, POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_NO, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE,
};
use windows_core::{HSTRING, Interface as _, PCWSTR};

pub(super) struct Environment {
    user_data: PathBuf,
    arguments: String,
    _temporary: Option<tempfile::TempDir>,
    created: async_lock::Mutex<Option<ICoreWebView2Environment>>,
}

impl Environment {
    pub(super) fn new(proxy: Option<&tcode_traverse::preview::ProxyEntry>) -> Result<Self, String> {
        let local_profile = crate::client_data_dir()
            .ok_or_else(|| "client data directory was not set at startup".to_string())?
            .join("WebView2");
        let temporary = if proxy.is_some() {
            Some(
                tempfile::Builder::new()
                    .prefix("tcode-preview-")
                    .tempdir()
                    .map_err(|error| error.to_string())?,
            )
        } else {
            None
        };
        let user_data = temporary
            .as_ref()
            .map_or(local_profile, |directory| directory.path().to_path_buf());
        std::fs::create_dir_all(&user_data).map_err(|error| {
            format!(
                "failed to create WebView2 user-data directory {}: {error}",
                user_data.display()
            )
        })?;
        log::debug!(
            "preview: using WebView2 user-data directory {}",
            user_data.display()
        );
        Ok(Self {
            user_data,
            arguments: super::proxy::browser_arguments(proxy),
            _temporary: temporary,
            created: async_lock::Mutex::new(None),
        })
    }

    async fn get(&self) -> Result<ICoreWebView2Environment, String> {
        let mut created = self.created.lock().await;
        if let Some(environment) = created.as_ref() {
            return Ok(environment.clone());
        }
        let (tx, rx) = async_channel::bounded(1);
        let options = CoreWebView2EnvironmentOptions::default();
        unsafe {
            options.set_additional_browser_arguments(self.arguments.clone());
            options.set_language(user_language());
        }
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |result, environment| {
                let _ =
                    tx.try_send(result.and_then(|()| environment.ok_or_else(|| E_POINTER.into())));
                Ok(())
            },
        ));
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                &HSTRING::from(self.user_data.as_path()),
                &ICoreWebView2EnvironmentOptions::from(options),
                &handler,
            )
        }
        .map_err(|error| error.to_string())?;
        let environment = rx
            .recv()
            .await
            .map_err(|_| "WebView2 environment creation was cancelled".to_string())?
            .map_err(|error| error.to_string())?;
        *created = Some(environment.clone());
        Ok(environment)
    }
}

fn user_language() -> String {
    use windows::Win32::Globalization::{
        GetUserDefaultUILanguage, LCIDToLocaleName, LOCALE_ALLOW_NEUTRAL_NAMES, MAX_LOCALE_NAME,
    };
    let mut name = [0u16; MAX_LOCALE_NAME as usize];
    let length = unsafe {
        LCIDToLocaleName(
            u32::from(GetUserDefaultUILanguage()),
            Some(&mut name),
            LOCALE_ALLOW_NEUTRAL_NAMES,
        )
    };
    let length = usize::try_from(length).unwrap_or(0).saturating_sub(1);
    String::from_utf16_lossy(&name[..length.min(name.len())])
}

pub(super) async fn create(
    environment: Rc<Environment>,
    parent: async_channel::Receiver<Result<HWND, String>>,
    private: bool,
) -> Result<ICoreWebView2CompositionController, String> {
    let parent = parent
        .recv()
        .await
        .map_err(|_| "the preview window closed".to_string())??;
    let environment = environment.get().await?;
    let (tx, rx) = async_channel::bounded(1);
    let handler = CreateCoreWebView2CompositionControllerCompletedHandler::create(Box::new(
        move |result, controller| {
            let _ = tx.try_send(result.and_then(|()| controller.ok_or_else(|| E_POINTER.into())));
            Ok(())
        },
    ));
    let started = (|| unsafe {
        let environment = environment.cast::<ICoreWebView2Environment10>()?;
        let options = environment.CreateCoreWebView2ControllerOptions()?;
        options.SetIsInPrivateModeEnabled(private)?;
        environment.CreateCoreWebView2CompositionControllerWithOptions(parent, &options, &handler)
    })();
    started.map_err(|error| error.to_string())?;
    rx.recv()
        .await
        .map_err(|_| "WebView2 controller creation was cancelled".to_string())?
        .map_err(|error| error.to_string())
}

pub(super) fn core_webview(
    controller: &ICoreWebView2CompositionController,
) -> windows_core::Result<ICoreWebView2> {
    unsafe { controller.cast::<ICoreWebView2Controller>()?.CoreWebView2() }
}

pub(super) fn discard(controller: &ICoreWebView2CompositionController) {
    if let Ok(controller) = controller.cast::<ICoreWebView2Controller>() {
        let _ = unsafe { controller.Close() };
    }
}

pub struct RawWebView {
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
}

impl RawWebView {
    fn new(controller: ICoreWebView2Controller) -> windows_core::Result<Self> {
        let webview = unsafe { controller.CoreWebView2()? };
        unsafe {
            let settings = webview.Settings()?;
            settings.SetIsStatusBarEnabled(false)?;
            settings.SetAreDefaultContextMenusEnabled(true)?;
            settings.SetIsZoomControlEnabled(false)?;
            settings.SetAreDevToolsEnabled(true)?;
            settings
                .cast::<ICoreWebView2Settings5>()?
                .SetIsPinchZoomEnabled(false)?;
            settings
                .cast::<ICoreWebView2Settings6>()?
                .SetIsSwipeNavigationEnabled(false)?;
            controller.SetIsVisible(false)?;
        }
        Ok(Self {
            controller,
            webview,
        })
    }

    pub(super) fn webview(&self) -> &ICoreWebView2 {
        &self.webview
    }

    pub fn load_url(&self, url: &str) -> Result<(), String> {
        unsafe { self.webview.Navigate(&HSTRING::from(url)) }.map_err(|error| error.to_string())
    }

    pub fn reload(&self) -> Result<(), String> {
        unsafe { self.webview.Reload() }.map_err(|error| error.to_string())
    }

    pub fn evaluate_script_with_callback(
        &self,
        script: &str,
        callback: impl FnOnce(String) + 'static,
    ) -> Result<(), String> {
        let handler = ExecuteScriptCompletedHandler::create(Box::new(move |_, result| {
            callback(result);
            Ok(())
        }));
        unsafe { self.webview.ExecuteScript(&HSTRING::from(script), &handler) }
            .map_err(|error| error.to_string())
    }
}

impl Drop for RawWebView {
    fn drop(&mut self) {
        let _ = unsafe { self.controller.Close() };
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Presentation {
    cursor: Cursor,
    visible: bool,
    opacity: f32,
    interactive: bool,
}

struct Page {
    raw: RawWebView,
    composition: ICoreWebView2CompositionController,
    parent: HWND,
    events: super::page_agent::Events,
    bounds: Cell<Rect>,
    scale: Cell<f32>,
    ahead: Cell<Size>,
    presentation: Cell<Presentation>,
    notify: RefCell<Option<Addr<Presentation>>>,
    placed: Cell<Option<RECT>>,
    focused: Cell<bool>,
    pressed: Cell<Option<Button>>,
    wheel: Cell<Point>,
}

pub struct WebView {
    page: Rc<Page>,
}

pub(super) struct Prepared(Rc<Page>);

impl Prepared {
    pub(super) fn raw(&self) -> &RawWebView {
        &self.0.raw
    }
}

impl WebView {
    pub(super) fn prepare(
        controller: ICoreWebView2CompositionController,
        window: &mut Surface,
        events: super::page_agent::Events,
    ) -> Result<Prepared, String> {
        let raw = controller
            .cast::<ICoreWebView2Controller>()
            .and_then(RawWebView::new)
            .map_err(|error| error.to_string())?;
        let mut parent = HWND::default();
        let scale = window.scale_factor();
        unsafe {
            raw.controller.ParentWindow(&mut parent).map_err(describe)?;
            let settings = raw
                .controller
                .cast::<ICoreWebView2Controller3>()
                .map_err(describe)?;
            settings
                .SetShouldDetectMonitorScaleChanges(false)
                .map_err(describe)?;
            settings
                .SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)
                .map_err(describe)?;
            settings
                .SetRasterizationScale(f64::from(scale))
                .map_err(describe)?;
        }
        let page = Rc::new(Page {
            raw,
            composition: controller,
            events,
            parent,
            bounds: Cell::default(),
            scale: Cell::new(scale),
            ahead: Cell::default(),
            presentation: Cell::default(),
            notify: RefCell::default(),
            placed: Cell::default(),
            focused: Cell::new(false),
            pressed: Cell::default(),
            wheel: Cell::default(),
        });
        page.observe().map_err(describe)?;
        Ok(Prepared(page))
    }

    pub(super) fn new(prepared: Prepared) -> Self {
        Self { page: prepared.0 }
    }

    pub fn raw(&self) -> &RawWebView {
        &self.page.raw
    }

    pub fn visible(&self) -> bool {
        self.page.presentation.get().visible
    }

    pub(super) fn present(&self, opacity: f32, interactive: bool) {
        if !interactive {
            self.page.focus_parent();
        }
        self.page.update(|state| {
            state.opacity = opacity;
            state.interactive = interactive;
        });
    }

    pub fn bounds(&self) -> Rect {
        self.page.bounds.get()
    }

    pub fn set_visible(&mut self, visible: bool) -> Result<(), String> {
        if self.visible() == visible {
            return Ok(());
        }
        let page = &self.page;
        page.update(|state| state.visible = visible);
        if !visible {
            page.focus_parent();
        }
        unsafe { page.raw.controller.SetIsVisible(visible) }.map_err(|error| error.to_string())
    }

    pub(super) fn stage(&self, size: Size) {
        let page = &self.page;
        let scale = page.scale.get();
        let bounds = RECT {
            left: 0,
            top: 0,
            right: (size.width * scale).round() as i32,
            bottom: (size.height * scale).round() as i32,
        };
        if let Err(error) = page.place(bounds) {
            log::debug!("preview: failed to size a hidden page: {error}");
        }
    }

    pub(super) fn lead(&self, ahead: Size) {
        self.page.ahead.set(ahead);
    }

    pub fn back(&mut self) -> Result<(), String> {
        unsafe { self.page.raw.webview.GoBack() }.map_err(|error| error.to_string())
    }

    pub fn forward(&mut self) -> Result<(), String> {
        unsafe { self.page.raw.webview.GoForward() }.map_err(|error| error.to_string())
    }
}

impl Drop for WebView {
    fn drop(&mut self) {
        self.page.focus_parent();
    }
}

fn describe(error: windows_core::Error) -> String {
    error.to_string()
}

pub(super) fn parent_window(cx: &mut ClientUi) -> async_channel::Receiver<Result<HWND, String>> {
    use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    let (send, receive) = async_channel::bounded(1);
    cx.native(move |host| {
        let handle = match host.window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => Ok(HWND(handle.hwnd.get() as *mut _)),
            Err(error) => Err(error.to_string()),
            _ => Err("the preview window is not a Win32 window".into()),
        };
        let _ = send.try_send(handle);
    });
    receive
}

struct Layer(Rc<Page>);

impl Drop for Layer {
    fn drop(&mut self) {
        self.0.focus_parent();
        let _ = unsafe {
            self.0
                .composition
                .SetRootVisualTarget(None::<&windows_core::IUnknown>)
        };
    }
}

impl LayerClient for Layer {
    fn window_moved(&mut self) {
        let _ = unsafe { self.0.raw.controller.NotifyParentWindowPositionChanged() };
    }

    fn place(&mut self, placement: Option<LayerPlacement>) -> Result<(), String> {
        if let Err(error) = self.resize(placement) {
            self.0.failed(error);
        }
        Ok(())
    }
}

impl Layer {
    fn resize(&self, placement: Option<LayerPlacement>) -> Result<(), String> {
        let page = &self.0;
        let Some(placement) = placement else {
            page.focus_parent();
            return Ok(());
        };
        let scale = placement.scale;
        if page.scale.get() != scale {
            let settings = page
                .raw
                .controller
                .cast::<ICoreWebView2Controller3>()
                .map_err(describe)?;
            unsafe { settings.SetRasterizationScale(f64::from(scale)) }.map_err(describe)?;
            page.scale.set(scale);
        }
        page.bounds.set(placement.bounds);
        let ahead = page.ahead.get();
        let r = placement.pixels();
        let bounds = RECT {
            left: r.x,
            top: r.y,
            right: r.x + r.width as i32 + (ahead.width * scale).round() as i32,
            bottom: r.y + r.height as i32 + (ahead.height * scale).round() as i32,
        };
        page.place(bounds).map_err(describe)
    }
}

impl Page {
    fn update(&self, change: impl FnOnce(&mut Presentation)) {
        let mut next = self.presentation.get();
        change(&mut next);
        if self.presentation.replace(next) != next
            && let Some(sink) = &*self.notify.borrow()
        {
            let _ = sink.send(next);
        }
    }

    fn place(&self, bounds: RECT) -> windows_core::Result<()> {
        if self.placed.get() != Some(bounds) {
            unsafe { self.raw.controller.SetBounds(bounds)? };
            self.placed.set(Some(bounds));
        }
        Ok(())
    }

    fn failed(&self, error: String) {
        let _ = self
            .events
            .try_send(super::events::Event::Unavailable(format!(
                "WebView2 composition failed: {error}"
            )));
    }

    fn observe(self: &Rc<Self>) -> windows_core::Result<()> {
        let mut token = 0i64;
        let page = Rc::downgrade(self);
        let handler = CursorChangedEventHandler::create(Box::new(move |composition, _| {
            if let (Some(page), Some(composition)) = (page.upgrade(), composition) {
                let mut id = 0u32;
                unsafe { composition.SystemCursorId(&mut id)? };
                page.update(|state| state.cursor = cursor_style(id));
            }
            Ok(())
        }));
        unsafe { self.composition.add_CursorChanged(&handler, &mut token)? };
        for focused in [true, false] {
            let page = Rc::downgrade(self);
            let handler = FocusChangedEventHandler::create(Box::new(move |_, _| {
                if let Some(page) = page.upgrade() {
                    page.focused.set(focused);
                }
                Ok(())
            }));
            unsafe {
                if focused {
                    self.raw.controller.add_GotFocus(&handler, &mut token)?;
                } else {
                    self.raw.controller.add_LostFocus(&handler, &mut token)?;
                }
            }
        }
        Ok(())
    }

    fn focus_parent(&self) {
        if self.focused.replace(false) {
            let _ = unsafe { SetFocus(Some(self.parent)) };
        }
    }

    fn client_point(&self, position: Point) -> POINT {
        let scale = self.scale.get();
        POINT {
            x: (position.x * scale).round() as i32,
            y: (position.y * scale).round() as i32,
        }
    }

    fn send(
        &self,
        kind: COREWEBVIEW2_MOUSE_EVENT_KIND,
        keys: COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS,
        data: i32,
        point: POINT,
    ) {
        if let Err(error) = unsafe {
            self.composition
                .SendMouseInput(kind, keys, data as u32, point)
        } {
            log::debug!("preview: failed to forward pointer input: {error}");
        }
    }

    fn input(&self, cx: &mut Cx, event: &Event) -> bool {
        let Some(info) = cx.event_info() else {
            return false;
        };
        match *event {
            Event::PointerMove(position) => {
                self.send(
                    COREWEBVIEW2_MOUSE_EVENT_KIND_MOVE,
                    virtual_keys(&info.modifiers, self.pressed.get()),
                    0,
                    self.client_point(position),
                );
            }
            Event::PointerDown {
                position,
                button,
                modifiers,
            } => {
                let Some((kind, data)) = button_kind(button, Press::Down(info.clicks)) else {
                    return false;
                };
                cx.capture_pointer();
                self.pressed.set(Some(button));
                if !self.focused.get()
                    && let Err(error) = unsafe {
                        self.raw
                            .controller
                            .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
                    }
                {
                    log::debug!("preview: failed to focus a page: {error}");
                }
                self.send(
                    kind,
                    virtual_keys(&modifiers, Some(button)),
                    data,
                    self.client_point(position),
                );
            }
            Event::PointerUp {
                position,
                button,
                modifiers,
            } => {
                let Some((kind, data)) = button_kind(button, Press::Up) else {
                    return false;
                };
                self.pressed.set(None);
                self.send(
                    kind,
                    virtual_keys(&modifiers, None),
                    data,
                    self.client_point(position),
                );
            }
            Event::PointerCancel | Event::Hover(false) => {
                if matches!(event, Event::PointerCancel)
                    && let Some(button) = self.pressed.take()
                    && let Some((kind, data)) = button_kind(button, Press::Up)
                {
                    self.send(
                        kind,
                        COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE,
                        data,
                        POINT { x: -1, y: -1 },
                    );
                }
                self.send(
                    COREWEBVIEW2_MOUSE_EVENT_KIND_LEAVE,
                    COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE,
                    0,
                    POINT::default(),
                );
            }
            Event::Scroll { position, delta } => {
                let point = self.client_point(position);
                let keys = virtual_keys(&info.modifiers, self.pressed.get());
                let units = if info.scroll_source == ScrollSource::Wheel {
                    120. / fuju::native::WHEEL_LINE_SIZE
                } else {
                    120. / 100.
                };
                let carried = self.wheel.get();
                let x = carried.x + delta.x * units;
                let y = carried.y + delta.y * units;
                self.wheel.set(Point::new(x.fract(), y.fract()));
                if y.abs() >= 1. {
                    self.send(COREWEBVIEW2_MOUSE_EVENT_KIND_WHEEL, keys, -y as i32, point);
                }
                if x.abs() >= 1. {
                    if info.modifiers.shift {
                        self.send(COREWEBVIEW2_MOUSE_EVENT_KIND_WHEEL, keys, -x as i32, point);
                    } else {
                        self.send(
                            COREWEBVIEW2_MOUSE_EVENT_KIND_HORIZONTAL_WHEEL,
                            keys,
                            x as i32,
                            point,
                        );
                    }
                }
            }
            _ => return false,
        }
        true
    }
}

enum Press {
    Down(u8),
    Up,
}

fn button_kind(button: Button, press: Press) -> Option<(COREWEBVIEW2_MOUSE_EVENT_KIND, i32)> {
    let double = matches!(press, Press::Down(2));
    let down = matches!(press, Press::Down(_));
    let kinds = match button {
        Button::Primary => [
            COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOWN,
            COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_DOUBLE_CLICK,
            COREWEBVIEW2_MOUSE_EVENT_KIND_LEFT_BUTTON_UP,
        ],
        Button::Secondary => [
            COREWEBVIEW2_MOUSE_EVENT_KIND_RIGHT_BUTTON_DOWN,
            COREWEBVIEW2_MOUSE_EVENT_KIND_RIGHT_BUTTON_DOUBLE_CLICK,
            COREWEBVIEW2_MOUSE_EVENT_KIND_RIGHT_BUTTON_UP,
        ],
        Button::Middle => [
            COREWEBVIEW2_MOUSE_EVENT_KIND_MIDDLE_BUTTON_DOWN,
            COREWEBVIEW2_MOUSE_EVENT_KIND_MIDDLE_BUTTON_DOUBLE_CLICK,
            COREWEBVIEW2_MOUSE_EVENT_KIND_MIDDLE_BUTTON_UP,
        ],
        Button::Other(4 | 5) => [
            COREWEBVIEW2_MOUSE_EVENT_KIND_X_BUTTON_DOWN,
            COREWEBVIEW2_MOUSE_EVENT_KIND_X_BUTTON_DOUBLE_CLICK,
            COREWEBVIEW2_MOUSE_EVENT_KIND_X_BUTTON_UP,
        ],
        _ => return None,
    };
    let kind = match (down, double) {
        (true, false) => kinds[0],
        (true, true) => kinds[1],
        (false, _) => kinds[2],
    };
    let data = match button {
        Button::Other(4) => 1,
        Button::Other(5) => 2,
        _ => 0,
    };
    Some((kind, data))
}

fn virtual_keys(
    modifiers: &Modifiers,
    button: Option<Button>,
) -> COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS {
    let mut keys = COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE;
    if modifiers.shift {
        keys |= COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_SHIFT;
    }
    if modifiers.ctrl {
        keys |= COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_CONTROL;
    }
    keys |= match button {
        Some(Button::Primary) => COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_LEFT_BUTTON,
        Some(Button::Secondary) => COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_RIGHT_BUTTON,
        Some(Button::Middle) => COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_MIDDLE_BUTTON,
        Some(Button::Other(4)) => COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_X_BUTTON1,
        Some(Button::Other(5)) => COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_X_BUTTON2,
        _ => COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS_NONE,
    };
    keys
}

fn cursor_style(id: u32) -> Cursor {
    let is = |cursor: PCWSTR| cursor.0 as usize == id as usize;
    if is(IDC_IBEAM) {
        Cursor::Text
    } else if is(IDC_CROSS) {
        Cursor::Crosshair
    } else if is(IDC_HAND) {
        Cursor::Pointer
    } else if is(IDC_SIZEWE) {
        Cursor::ResizeHorizontal
    } else if is(IDC_SIZENS) {
        Cursor::ResizeVertical
    } else if is(IDC_SIZENWSE) {
        Cursor::ResizeNwSe
    } else if is(IDC_SIZENESW) {
        Cursor::ResizeNeSw
    } else if is(IDC_NO) {
        Cursor::NotAllowed
    } else {
        Cursor::Default
    }
}

impl Component for WebView {
    fn view(&mut self, _window: &mut Surface, _cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let page = self.page.clone();
        Widget::retained(None, move |branch, key, _, _| {
            branch.bind(key, (), move |ui, _| {
                let state = ui.state(page.presentation.get());
                *page.notify.borrow_mut() = Some(ui.inbox(move |cx, next| {
                    state.set(cx, next);
                }));
                let outside = page.clone();
                let input = page.clone();
                ui.stack(|_| {})
                    .fill()
                    .cursor(fuju::bind(move |rx| state.get(rx).cursor))
                    .visible(fuju::bind(move |rx| state.get(rx).visible))
                    .opacity(fuju::bind(move |rx| state.get(rx).opacity))
                    .enabled(fuju::bind(move |rx| state.get(rx).interactive))
                    .on_pointer_down_outside(move |_, _, _| {
                        outside.focus_parent();
                        false
                    })
                    .on_event(move |cx, event| input.input(cx, event))
                    .native_layer(move |target| {
                        if let Err(error) =
                            unsafe { page.composition.SetRootVisualTarget(target.visual) }
                        {
                            page.failed(describe(error));
                        }
                        Ok(Layer(page.clone()))
                    });
            });
        })
    }
}

#[test]
fn a_page_keeps_its_click_coordinates_when_remounted_in_a_different_pane() {
    use super::{events::Event as PageEvent, page_agent};
    use crate::session::{Model, Page as SurfacePage};
    use fuju::native::{
        self, NativeEvent, WindowSpec,
        winit::{event_loop::EventLoop, platform::windows::EventLoopBuilderExtWindows as _},
    };
    use std::time::Duration;

    let profile = tempfile::tempdir().unwrap();
    crate::set_client_data_dir(profile.path().to_owned());
    let event_loop = EventLoop::<native::HostEvent>::with_user_event()
        .with_any_thread(true)
        .build()
        .unwrap();
    let (painted, frames) = async_channel::unbounded();
    let (done, result) = async_channel::bounded(1);
    let spec = WindowSpec::new("Preview", |ui| {
        let page = SurfacePage::native(ui, |_| {});
        let parent = page.update(|_, cx| {
            crate::test_client::init(cx);
            parent_window(cx)
        });
        let pane = ui.state(None::<(i32, Model<WebView>)>);
        let mounted = page.clone();
        ui.compose(move |rx| pane.cloned(rx), move |branch, current| {
            if let Some((left, browser)) = current {
                branch.once(left, |ui| {
                    ui.stack(|ui| browser.mount(ui, &mounted))
                        .size(290., 190.)
                        .position(Point::new(left as f32, 50.))
                        .test_id("preview-frame");
                });
            }
        });
        ui.task(async move {
            let run = async {
                let controller = create(Rc::new(Environment::new(None)?), parent, false).await?;
                let nonce = page_agent::nonce();
                page_agent::prepare(core_webview(&controller).map_err(describe)?, nonce.clone()).await?;
                let (events, inbox) = async_channel::unbounded();
                let prepared = page.update(|window, _| WebView::prepare(controller, window, events.clone()))?;
                let raw = prepared.raw();
                page_agent::install(raw, events, &nonce);
                let html = r#"<button style="position:absolute;left:21px;top:18px;width:26px;height:25px" onclick="window.open('about:blank#hit')">X</button>"#;
                unsafe { raw.webview().NavigateToString(&HSTRING::from(html)) }.map_err(describe)?;
                let browser = page.update(|_, cx| cx.model(|_| WebView::new(prepared)));
                let wait = async |wanted| {
                    loop {
                        match inbox.recv().await.map_err(|e| e.to_string())? {
                            PageEvent::Unavailable(error) => return Err(error),
                            PageEvent::Failed(error) => return Err(error.describe()),
                            event if event == wanted => return Ok(()),
                            _ => {}
                        }
                    }
                };
                wait(PageEvent::Finished).await?;
                for (left, opacity) in [(80, 0.5), (450, 1.)] {
                    page.update(|_, cx| {
                        browser.update(cx, |view, _| {
                            view.present(opacity, true);
                            view.set_visible(true)
                        })?;
                        let next = browser.clone();
                        cx.request(move |_, cx| pane.update(cx, |v| *v = Some((left, next))));
                        Ok::<_, String>(())
                    })?;
                    while frames.recv().await.map_err(|e| e.to_string())? != left {}
                    let pos = Point::new(left as f32 + 32., 80.);
                    page.update(|_, cx| cx.native(move |host| {
                        let button = Button::Primary;
                        let modifiers = Modifiers::default();
                        for event in [
                            Event::PointerMove(pos),
                            Event::PointerDown { position: pos, button, modifiers },
                            Event::PointerUp { position: pos, button, modifiers },
                        ] {
                            host.app.pointer_event(fuju::PointerKind::Mouse, 1, event);
                        }
                    }));
                    wait(PageEvent::NewWindow("about:blank#hit".into())).await?;
                }
                Ok::<_, String>(())
            };
            let timeout = async {
                smol::Timer::after(Duration::from_secs(25)).await;
                Err("WebView2 never reported the expected click".into())
            };
            let _ = done.try_send(futures_lite::future::or(run, timeout).await);
            page.update(|_, cx| cx.native(|host| host.quit()));
        });
    }).on_event(move |host, event| {
        if matches!(event, NativeEvent::Presented)
            && let Some(frame) = host.app.find("preview-frame").and_then(|id| host.app.bounds(id)) {
            let _ = painted.try_send(frame.x.round() as i32);
        }
        false
    });
    native::launch(event_loop, vec![spec]).unwrap();
    result.try_recv().unwrap().unwrap();
}
