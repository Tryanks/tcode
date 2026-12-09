use super::IosWindow;
use crate::text_input::{self, NOT_FOUND, TextRange};
use anyhow::{Result, anyhow};
use gpui::{
    AppLifecyclePhase, Autocapitalize, Edges, Modifiers, PlatformInputHandler, TextInputAction,
    TextInputConfiguration, TouchEvent, TouchId, TouchPhase, WindowAppearance, WindowInsets, point,
    px,
};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::NonNull,
    slice,
};

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct GpuiIosTouch {
    pub identifier: u64,
    pub x: f64,
    pub y: f64,
    pub predicted_x: f64,
    pub predicted_y: f64,
    pub force: f32,
    pub has_prediction: u8,
    pub has_force: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PasteControl {
    pub bounds: gpui::Bounds<gpui::Pixels>,
    pub foreground: gpui::Hsla,
    pub background: gpui::Hsla,
    pub corner_radius: gpui::Pixels,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct HostMetrics {
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) scale: f32,
    pub(crate) refresh_rate: f64,
    pub(crate) safe_top: f32,
    pub(crate) safe_right: f32,
    pub(crate) safe_bottom: f32,
    pub(crate) safe_left: f32,
    pub(crate) keyboard_height: f32,
    pub(crate) appearance: WindowAppearance,
    pub(crate) active: bool,
}

impl Default for HostMetrics {
    fn default() -> Self {
        Self {
            width: 0.0,
            height: 0.0,
            scale: 1.0,
            refresh_rate: 0.0,
            safe_top: 0.0,
            safe_right: 0.0,
            safe_bottom: 0.0,
            safe_left: 0.0,
            keyboard_height: 0.0,
            appearance: WindowAppearance::Light,
            active: true,
        }
    }
}

impl HostMetrics {
    pub(crate) fn insets(self) -> WindowInsets {
        WindowInsets {
            safe_area: Edges {
                top: px(self.safe_top),
                right: px(self.safe_right),
                bottom: px(self.safe_bottom),
                left: px(self.safe_left),
            },
            ime: Edges {
                bottom: px(self.keyboard_height),
                ..Default::default()
            },
            corner_radii: Default::default(),
        }
    }

    fn resize(&mut self, width: f32, height: f32, scale: f32) {
        (self.width, self.height, self.scale) = (width, height, scale);
    }
}

#[derive(Default)]
struct HostState {
    view: Option<NonNull<c_void>>,
    window: Option<NonNull<IosWindow>>,
    metrics: HostMetrics,
}

thread_local! {
    static HOST: RefCell<HostState> = RefCell::new(HostState::default());
    static INITIALIZED: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "C" {
    fn gpui_ios_host_log(level: u32, bytes: *const u8, length: usize);
    fn gpui_ios_host_schedule_frame();
    fn gpui_ios_host_first_frame_rendered();
    fn gpui_ios_host_show_keyboard();
    fn gpui_ios_host_hide_keyboard();
    fn gpui_ios_host_haptic_long_press();
    fn gpui_ios_host_haptic_threshold();
    fn gpui_ios_host_haptic_selection();
    fn gpui_ios_host_text_input_changed();
    fn gpui_ios_host_configure_text_input(
        autocorrect: u8,
        autocapitalize: u32,
        suggestions: u8,
        input_action: u32,
    );
    fn gpui_ios_host_open_url(bytes: *const u8, length: usize);
    fn gpui_ios_host_set_paste_input(owner: u64);
    fn gpui_ios_host_set_paste_control(
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        foreground_red: f64,
        foreground_green: f64,
        foreground_blue: f64,
        foreground_alpha: f64,
        background_red: f64,
        background_green: f64,
        background_blue: f64,
        background_alpha: f64,
        corner_radius: f64,
    );
    fn gpui_ios_host_clipboard_text_length() -> usize;
    fn gpui_ios_host_read_clipboard(bytes: *mut u8, capacity: usize) -> usize;
    fn gpui_ios_host_write_clipboard(bytes: *const u8, length: usize);
}

struct IosLogger;

impl log::Log for IosLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Info
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let message = format!(
            "[{}][{}] {}",
            record.level(),
            record.target(),
            record.args()
        );
        // SAFETY: the Swift executable copies this UTF-8 buffer synchronously.
        unsafe { gpui_ios_host_log(record.level() as u32, message.as_ptr(), message.len()) }
    }

    fn flush(&self) {}
}

pub(crate) fn host_metrics() -> HostMetrics {
    HOST.with(|host| host.borrow().metrics)
}

fn update_host(f: impl FnOnce(&mut HostState)) -> HostMetrics {
    HOST.with(|host| {
        let mut host = host.borrow_mut();
        f(&mut host);
        host.metrics
    })
}

pub(crate) fn host_view() -> Result<NonNull<c_void>> {
    HOST.with(|host| {
        host.borrow()
            .view
            .ok_or_else(|| anyhow!("gpui_ios_attach_view must run before opening a GPUI window"))
    })
}

pub(crate) fn register_window(window: &IosWindow) {
    HOST.with(|host| host.borrow_mut().window = Some(NonNull::from(window)));
}

pub(crate) fn unregister_window(window: &IosWindow) {
    HOST.with(|host| {
        let mut host = host.borrow_mut();
        if host.window == Some(NonNull::from(window)) {
            host.window = None;
        }
    });
}

fn with_window<R>(f: impl FnOnce(&IosWindow) -> R) -> Option<R> {
    let window = HOST.with(|host| host.borrow().window)?;
    // SAFETY: `register_window` stores the address of the boxed platform
    // window, and `Drop` unregisters it before that allocation is freed.
    Some(f(unsafe { window.as_ref() }))
}

fn with_input<R>(f: impl FnOnce(&mut PlatformInputHandler) -> Option<R>) -> Option<R> {
    with_window(|window| window.with_input_handler(f).flatten()).flatten()
}

pub(crate) fn host_first_frame_rendered() {
    // SAFETY: The UIKit host exports this callback and drawing runs on its main thread.
    unsafe { gpui_ios_host_first_frame_rendered() }
}

pub(crate) fn host_schedule_frame() {
    // SAFETY: the Swift executable provides this symbol and accepts no state.
    unsafe { gpui_ios_host_schedule_frame() }
}

pub(crate) fn host_show_keyboard() {
    // SAFETY: UIKit work is performed by Swift on this same main-thread call.
    unsafe { gpui_ios_host_show_keyboard() }
}

pub(crate) fn host_hide_keyboard() {
    // SAFETY: UIKit work is performed by Swift on this same main-thread call.
    unsafe { gpui_ios_host_hide_keyboard() }
}

pub fn haptic_long_press() {
    // SAFETY: UIKit work is performed by Swift on this same main-thread call.
    unsafe { gpui_ios_host_haptic_long_press() }
}

pub fn haptic_threshold() {
    // SAFETY: UIKit work is performed by Swift on this same main-thread call.
    unsafe { gpui_ios_host_haptic_threshold() }
}

pub fn haptic_selection() {
    // SAFETY: UIKit work is performed by Swift on this same main-thread call.
    unsafe { gpui_ios_host_haptic_selection() }
}

pub(crate) fn host_text_input_changed() {
    // SAFETY: Swift schedules notification outside the current GPUI update.
    unsafe { gpui_ios_host_text_input_changed() }
}

pub(crate) fn host_configure_text_input(configuration: &TextInputConfiguration) {
    let autocapitalize = match configuration.autocapitalize {
        Autocapitalize::None => 0,
        Autocapitalize::Words => 1,
        Autocapitalize::Sentences => 2,
        Autocapitalize::Characters => 3,
    };
    let action = match configuration.input_action {
        TextInputAction::Unspecified => 0,
        TextInputAction::Enter => 1,
        TextInputAction::Done => 2,
        TextInputAction::Go => 3,
        TextInputAction::Next => 4,
        TextInputAction::Previous => 5,
        TextInputAction::Search => 6,
        TextInputAction::Send => 7,
    };
    // SAFETY: all arguments are plain C values documented by the bridging header.
    unsafe {
        gpui_ios_host_configure_text_input(
            u8::from(configuration.autocorrect),
            autocapitalize,
            u8::from(configuration.suggestions),
            action,
        );
    }
}

pub(crate) fn host_open_url(url: &str) {
    // SAFETY: the buffer remains alive for the duration of the Swift call.
    unsafe { gpui_ios_host_open_url(url.as_ptr(), url.len()) }
}

pub fn set_paste_input(owner: u64) {
    // SAFETY: UIKit only records this scalar identity.
    unsafe { gpui_ios_host_set_paste_input(owner) };
}

pub fn set_paste_control(control: Option<PasteControl>) {
    let PasteControl {
        bounds,
        foreground,
        background,
        corner_radius,
    } = control.unwrap_or_default();
    let (foreground, background) = (foreground.to_rgb(), background.to_rgb());
    unsafe {
        gpui_ios_host_set_paste_control(
            bounds.origin.x.into(),
            bounds.origin.y.into(),
            bounds.size.width.into(),
            bounds.size.height.into(),
            foreground.r.into(),
            foreground.g.into(),
            foreground.b.into(),
            foreground.a.into(),
            background.r.into(),
            background.g.into(),
            background.b.into(),
            background.a.into(),
            corner_radius.into(),
        )
    };
}

pub(crate) fn host_read_clipboard() -> Option<String> {
    // SAFETY: the first host call returns the byte capacity needed by the second.
    let length = unsafe { gpui_ios_host_clipboard_text_length() };
    if length == 0 {
        return None;
    }
    let mut bytes = vec![0_u8; length];
    // SAFETY: `bytes` is writable for exactly `length` bytes.
    let written = unsafe { gpui_ios_host_read_clipboard(bytes.as_mut_ptr(), bytes.len()) };
    bytes.truncate(written.min(bytes.len()));
    String::from_utf8(bytes).ok()
}

pub(crate) fn host_write_clipboard(text: &str) {
    // SAFETY: the buffer remains alive for the duration of the Swift call.
    unsafe { gpui_ios_host_write_clipboard(text.as_ptr(), text.len()) }
}

fn utf8(bytes: *const u8, length: usize) -> Option<String> {
    if length == 0 {
        return Some(String::new());
    }
    if bytes.is_null() {
        return None;
    }
    // SAFETY: the ABI requires `bytes` to address `length` readable bytes for
    // the duration of this call. The returned value never escapes the call.
    let bytes = unsafe { slice::from_raw_parts(bytes, length) };
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

fn appearance(dark: u8) -> WindowAppearance {
    if dark != 0 {
        WindowAppearance::Dark
    } else {
        WindowAppearance::Light
    }
}

fn dispatch_touches(touches: *const GpuiIosTouch, count: usize, phase: TouchPhase) {
    if count == 0 || touches.is_null() {
        return;
    }
    // SAFETY: Swift passes a contiguous temporary array valid until this
    // synchronous function returns.
    let touches = unsafe { slice::from_raw_parts(touches, count) };
    with_window(|window| {
        window.touch_activity(count, phase);
        window.dispatch_touches(touches.iter().map(|touch| {
            let position = point(px(touch.x as f32), px(touch.y as f32));
            window.set_mouse_position(position);
            TouchEvent {
                id: TouchId(touch.identifier),
                phase,
                position,
                predicted_position: (touch.has_prediction != 0)
                    .then(|| point(px(touch.predicted_x as f32), px(touch.predicted_y as f32))),
                force: (touch.has_force != 0).then(|| touch.force.clamp(0.0, 1.0)),
            }
        }));
    });
}

fn resized(metrics: HostMetrics) {
    with_window(|window| window.resize_from_host(metrics.width, metrics.height, metrics.scale));
    super::with_platform(super::IosPlatform::notify_displays_changed);
}

fn lifecycle(phase: AppLifecyclePhase, active: Option<bool>) {
    if let Some(active) = active {
        update_host(|host| host.metrics.active = active);
        with_window(|window| window.update_active(active));
    }
    match phase {
        AppLifecyclePhase::Background => with_window(|window| window.update_background(true)),
        AppLifecyclePhase::Foreground => with_window(|window| window.update_background(false)),
        _ => None,
    };
    super::with_platform(|platform| platform.notify_lifecycle(phase));
}

macro_rules! exports {
    ($($name:ident($($arg:ident: $ty:ty),*) => $body:expr;)*) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name($($arg: $ty),*) {
            $body;
        }
    )*};
}

exports! {
    gpui_ios_touches_began(touches: *const GpuiIosTouch, count: usize) =>
        dispatch_touches(touches, count, TouchPhase::Started);
    gpui_ios_touches_moved(touches: *const GpuiIosTouch, count: usize) =>
        dispatch_touches(touches, count, TouchPhase::Moved);
    gpui_ios_touches_ended(touches: *const GpuiIosTouch, count: usize) =>
        dispatch_touches(touches, count, TouchPhase::Ended);
    gpui_ios_touches_cancelled(touches: *const GpuiIosTouch, count: usize) =>
        dispatch_touches(touches, count, TouchPhase::Cancelled);
    gpui_ios_lifecycle_active() => lifecycle(AppLifecyclePhase::Active, Some(true));
    gpui_ios_lifecycle_inactive() => lifecycle(AppLifecyclePhase::Inactive, Some(false));
    gpui_ios_lifecycle_background() => lifecycle(AppLifecyclePhase::Background, Some(false));
    gpui_ios_lifecycle_foreground() => lifecycle(AppLifecyclePhase::Foreground, None);
    gpui_ios_memory_warning() => super::with_platform(super::IosPlatform::notify_memory_warning);
    gpui_ios_delete_backward() => with_window(IosWindow::delete_backward);
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_init() {
    super::assert_main_thread();
    if log::set_logger(&IosLogger).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    if !INITIALIZED.replace(true) {
        let _ = super::platform();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_attach_view(
    view: *mut c_void,
    width: f32,
    height: f32,
    scale: f32,
    dark: u8,
) -> u8 {
    super::assert_main_thread();
    let Some(view) = NonNull::new(view) else {
        return 0;
    };
    update_host(|host| {
        host.view = Some(view);
        host.metrics.resize(width, height, scale);
        host.metrics.appearance = appearance(dark);
    });
    with_window(|window| {
        if window.needs_surface_replacement(view) {
            window.replace_surface_from_host(view, width, height, scale);
        } else {
            window.resize_from_host(width, height, scale);
        }
    });
    super::with_platform(super::IosPlatform::notify_displays_changed);
    1
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_detach_view(view: *mut c_void) {
    if let Some(view) = NonNull::new(view)
        && HOST.with(|host| {
            host.borrow_mut()
                .view
                .take_if(|current| *current == view)
                .is_some()
        })
    {
        with_window(|window| window.detach_surface_from_host(view));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_request_frame() -> u8 {
    u8::from(with_window(IosWindow::display_link_tick).unwrap_or(false))
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_display_changed(refresh_rate: f64) {
    let previous = HOST
        .with(|host| std::mem::replace(&mut host.borrow_mut().metrics.refresh_rate, refresh_rate));
    if previous != refresh_rate {
        with_window(IosWindow::display_changed);
        super::with_platform(super::IosPlatform::notify_displays_changed);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_resize(width: f32, height: f32, scale: f32) {
    resized(update_host(|host| {
        host.metrics.resize(width, height, scale)
    }));
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_scale_factor_changed(scale: f32) {
    resized(update_host(|host| host.metrics.scale = scale));
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_safe_area_changed(top: f32, right: f32, bottom: f32, left: f32) {
    let insets = update_host(|host| {
        let metrics = &mut host.metrics;
        (metrics.safe_top, metrics.safe_right) = (top, right);
        (metrics.safe_bottom, metrics.safe_left) = (bottom, left);
    })
    .insets();
    with_window(|window| window.update_insets(insets));
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_keyboard_frame_changed(height: f32) {
    let insets = update_host(|host| host.metrics.keyboard_height = height).insets();
    with_window(|window| window.update_insets(insets));
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_appearance_changed(dark: u8) {
    let appearance = appearance(dark);
    update_host(|host| host.metrics.appearance = appearance);
    with_window(|window| window.update_appearance(appearance));
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_thermal_state_changed(state: u8) {
    let state = match state {
        1 => gpui::ThermalState::Fair,
        2 => gpui::ThermalState::Serious,
        3 => gpui::ThermalState::Critical,
        _ => gpui::ThermalState::Nominal,
    };
    super::with_platform(|platform| platform.update_thermal_state(state));
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_low_power_mode_changed(enabled: u8) {
    let mode = if enabled != 0 {
        gpui::PowerMode::LowPower
    } else {
        gpui::PowerMode::Unknown
    };
    super::with_platform(|platform| platform.update_power_mode(mode));
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_text_range(kind: u32) -> TextRange {
    with_input(|handler| match kind {
        0 => handler
            .selected_text_range(true)
            .map(|selection| selection.range),
        1 => handler.marked_text_range(),
        _ => handler.text_length_utf16().map(|length| 0..length),
    })
    .into()
}

/// # Safety
///
/// `bytes` is null or addresses `capacity` writable bytes for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gpui_ios_read_text(
    range: TextRange,
    bytes: *mut u8,
    capacity: usize,
) -> usize {
    let Some(text) = range
        .range()
        .and_then(|range| with_input(|handler| text_input::read_text(handler, range)))
    else {
        return NOT_FOUND;
    };
    if !bytes.is_null() && capacity >= text.len() {
        // SAFETY: the caller supplies a writable buffer of `capacity` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(text.as_ptr(), bytes, text.len());
        }
    }
    text.len()
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_replace_text(
    range: TextRange,
    bytes: *const u8,
    length: usize,
    marked: u8,
    selection: TextRange,
) {
    let Some(text) = utf8(bytes, length) else {
        return;
    };
    with_window(|window| {
        window.input_activity();
        if marked != 0 {
            window.with_input_handler(|handler| {
                handler.replace_and_mark_text_in_range(range.range(), &text, selection.range())
            });
        } else {
            window.with_stored_input_handler(|handler| {
                handler.replace_text_in_range(range.range(), &text)
            });
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_select_text(range: TextRange) {
    let Some(range) = range.range() else {
        return;
    };
    with_window(|window| {
        window.input_activity();
        window.with_input_handler(|handler| handler.set_selected_text_range(range));
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_unmark_text() {
    with_window(|window| {
        window.input_activity();
        window.with_stored_input_handler(PlatformInputHandler::unmark_text);
    });
}

#[derive(Default)]
#[repr(C)]
pub struct TextRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_text_rect(range: TextRange) -> TextRect {
    range
        .range()
        .and_then(|range| with_input(|handler| handler.bounds_for_range(range)))
        .map_or_else(TextRect::default, |bounds| TextRect {
            x: bounds.origin.x.into(),
            y: bounds.origin.y.into(),
            width: bounds.size.width.into(),
            height: bounds.size.height.into(),
        })
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_character_at_point(x: f64, y: f64) -> usize {
    with_input(|handler| handler.character_index_for_point(point(px(x as f32), px(y as f32))))
        .unwrap_or(NOT_FOUND)
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_move_caret_toward(x: f64, y: f64) {
    with_window(|window| {
        window.input_activity();
        window.with_input_handler(|handler| {
            let selection = handler.selected_text_range(true)?;
            let head = if selection.reversed {
                selection.range.start
            } else {
                selection.range.end
            };
            let offset =
                text_input::caret_toward(handler, head, point(px(x as f32), px(y as f32)))?;
            handler.set_selected_text_range(offset..offset);
            Some(())
        });
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_key_event(
    key_bytes: *const u8,
    key_length: usize,
    character_bytes: *const u8,
    character_length: usize,
    modifier_bits: u32,
    down: u8,
    repeat: u8,
) -> u8 {
    let Some(key) = utf8(key_bytes, key_length) else {
        return 0;
    };
    let character = (character_length > 0)
        .then(|| utf8(character_bytes, character_length))
        .flatten();
    let modifiers = Modifiers {
        shift: modifier_bits & 1 != 0,
        control: modifier_bits & 2 != 0,
        alt: modifier_bits & 4 != 0,
        platform: modifier_bits & 8 != 0,
        function: modifier_bits & 16 != 0,
    };
    u8::from(
        with_window(|window| window.key_event(key, character, modifiers, down != 0, repeat != 0))
            .unwrap_or(false),
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_open_url_received(bytes: *const u8, length: usize) {
    if let Some(url) = utf8(bytes, length) {
        super::with_platform(|platform| platform.notify_open_urls(vec![url]));
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn gpui_ios_paste_text(bytes: *const u8, length: usize) {
    let Some(text) = utf8(bytes, length) else {
        return;
    };
    with_window(|window| {
        window.input_activity();
        window.with_input_handler(|handler| handler.paste(gpui::ClipboardItem::new_string(text)));
    });
}
