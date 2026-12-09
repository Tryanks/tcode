use super::vsync::{self, Vsync};
use crate::text_input::TextInputState;
use android_activity::AndroidApp;
use gpui::TextInputConfiguration;
use jni::{
    Env, JavaVM, jni_sig, jni_str,
    objects::{JObject, JString, JValue},
    signature::MethodSignature,
    strings::JNIStr,
};
use ndk::native_window::NativeWindow;
use parking_lot::Mutex;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, Ordering},
};

#[derive(Debug)]
pub(crate) enum HostEvent {
    Frame,
    RefreshRate(f32),
    ThermalStatus(i32),
    PowerSaveMode(bool),
    CommitText(String),
    SetComposingText(String),
    FinishComposing,
    DeleteBackward,
    InputState {
        revision: u64,
        serial: u64,
        state: TextInputState,
    },
    Key {
        key_code: i32,
        down: bool,
        unicode_code_point: i32,
        meta_state: i32,
    },
    Insets {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        ime_bottom: i32,
    },
    Back,
    ScrollCapture(ScrollCaptureRequest),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollCaptureRequest {
    Search { request: u64 },
    Start,
    Image { request: u64, top: i32 },
    End,
}

pub(super) static APP: Mutex<Option<AndroidApp>> = Mutex::new(None);
static EVENTS: Mutex<VecDeque<HostEvent>> = Mutex::new(VecDeque::new());
static FRAMES_WANTED: AtomicBool = AtomicBool::new(false);

pub(crate) fn initialize(app: &AndroidApp) {
    *APP.lock() = Some(app.clone());
    vsync::initialize();
}

fn enqueue(event: HostEvent) {
    EVENTS.lock().push_back(event);
    if let Some(app) = APP.lock().as_ref() {
        app.create_waker().wake();
    }
}

pub(crate) fn drain() -> Vec<HostEvent> {
    EVENTS.lock().drain(..).collect()
}

pub(super) fn vsync() {
    if FRAMES_WANTED.load(Ordering::Acquire) {
        EVENTS.lock().push_back(HostEvent::Frame);
    }
}

macro_rules! host_events {
    ($($name:ident($($arg:ident: $ty:ty),*) => $event:expr;)*) => {
        $(pub fn $name($($arg: $ty),*) {
            enqueue($event);
        })*
    };
}

host_events! {
    refresh_rate(rate: f32) => HostEvent::RefreshRate(rate);
    thermal_status(status: i32) => HostEvent::ThermalStatus(status);
    power_save_mode(enabled: bool) => HostEvent::PowerSaveMode(enabled);
    commit_text(text: String) => HostEvent::CommitText(text);
    set_composing_text(text: String) => HostEvent::SetComposingText(text);
    finish_composing_text() => HostEvent::FinishComposing;
    delete_backward() => HostEvent::DeleteBackward;
    input_state(revision: u64, serial: u64, state: TextInputState) =>
        HostEvent::InputState { revision, serial, state };
    key_event(key_code: i32, down: bool, unicode_code_point: i32, meta_state: i32) =>
        HostEvent::Key { key_code, down, unicode_code_point, meta_state };
    on_insets(left: i32, top: i32, right: i32, bottom: i32, ime_bottom: i32) =>
        HostEvent::Insets { left, top, right, bottom, ime_bottom };
    on_back() => HostEvent::Back;
    scroll_capture(request: ScrollCaptureRequest) => HostEvent::ScrollCapture(request);
}

pub(crate) fn request_frame() {
    FRAMES_WANTED.store(true, Ordering::Release);
    vsync::with(Vsync::start);
}

pub(crate) fn pause_frames() {
    if FRAMES_WANTED.swap(false, Ordering::AcqRel) {
        vsync::with(Vsync::stop);
    }
}

pub(crate) fn attach_surface(surface: &NativeWindow) {
    vsync::with(|vsync| vsync.attach(surface.clone()));
}

pub(crate) fn detach_surface() {
    vsync::with(Vsync::detach);
}

pub(crate) fn set_frame_rate(rate: f32) {
    vsync::with(|vsync| vsync.set_rate(rate));
}

enum OwnedArgument {
    Bool(bool),
    Int(i32),
    Long(u64),
    Text(Option<String>),
}

impl OwnedArgument {
    fn as_jvalue<'a>(&self, text: &'a JObject<'a>) -> JValue<'a> {
        match self {
            Self::Bool(value) => JValue::Bool(*value),
            Self::Int(value) => JValue::Int(*value),
            Self::Long(value) => JValue::Long(*value as i64),
            Self::Text(_) => JValue::Object(text),
        }
    }
}

fn app() -> anyhow::Result<AndroidApp> {
    APP.lock()
        .clone()
        .ok_or_else(|| anyhow::anyhow!("Android host not initialized"))
}

pub(super) fn attach<T, E: From<jni::errors::Error>>(
    app: &AndroidApp,
    callback: impl FnOnce(&mut Env<'_>, &JObject<'_>) -> Result<T, E>,
) -> Result<T, E> {
    // SAFETY: Android owns this VM for the duration of the process.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| {
        // SAFETY: `activity_as_ptr` is the live NativeActivity instance; do not delete its reference.
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        callback(env, &activity)
    })
}

fn with_activity(
    method: &'static JNIStr,
    signature: MethodSignature<'static, 'static>,
    args: Vec<OwnedArgument>,
) {
    let Some(app) = APP.lock().clone() else {
        return;
    };
    let callback_app = app.clone();
    app.run_on_java_main_thread(Box::new(move || {
        let result = attach(&callback_app, |env, activity| -> jni::errors::Result<()> {
            let strings = args
                .iter()
                .map(|arg| match arg {
                    OwnedArgument::Text(Some(text)) => env.new_string(text).map(JObject::from),
                    _ => Ok(JObject::null()),
                })
                .collect::<jni::errors::Result<Vec<_>>>()?;
            let args = args
                .iter()
                .zip(&strings)
                .map(|(arg, text)| arg.as_jvalue(text))
                .collect::<Vec<_>>();
            env.call_method(activity, method, &signature, &args)
                .inspect_err(|_| env.exception_clear())?;
            Ok(())
        });
        if let Err(error) = result {
            log::error!("JNI {method} failed: {error}");
        }
    }));
}

macro_rules! activity_calls {
    ($($vis:vis $name:ident => $method:tt;)*) => {
        $($vis fn $name() {
            with_activity(jni_str!($method), jni_sig!("()V"), Vec::new());
        })*
    };
}

activity_calls! {
    pub(crate) show_keyboard => "gpuiShowKeyboard";
    pub(crate) hide_keyboard => "gpuiHideKeyboard";
    pub haptic_long_press => "gpuiHapticLongPress";
    pub haptic_threshold => "gpuiHapticThreshold";
    pub haptic_selection => "gpuiHapticSelection";
    pub(crate) finish_activity => "gpuiFinish";
}

pub(crate) fn configure_input(configuration: TextInputConfiguration) {
    with_activity(
        jni_str!("gpuiConfigureInput"),
        jni_sig!("(ZIZIZ)V"),
        vec![
            OwnedArgument::Bool(configuration.autocorrect),
            OwnedArgument::Int(configuration.autocapitalize as i32),
            OwnedArgument::Bool(configuration.suggestions),
            OwnedArgument::Int(configuration.input_action as i32),
            OwnedArgument::Bool(configuration.input_action == gpui::TextInputAction::Enter),
        ],
    );
}

pub(crate) fn open_url(url: &str) {
    with_activity(
        jni_str!("gpuiOpenUrl"),
        jni_sig!("(Ljava/lang/String;)V"),
        vec![OwnedArgument::Text(Some(url.to_owned()))],
    );
}

pub(crate) fn read_clipboard() -> Option<String> {
    let app = APP.lock().clone()?;
    attach(&app, |env, activity| {
        let object = env
            .call_method(
                activity,
                jni_str!("gpuiReadClipboard"),
                jni_sig!("()Ljava/lang/String;"),
                &[],
            )
            .inspect_err(|error| {
                log::error!("JNI gpuiReadClipboard failed: {error}");
                env.exception_clear();
            })?
            .l()?;
        if object.is_null() {
            return Ok(None);
        }
        JString::cast_local(env, object)?
            .try_to_string(env)
            .map(Some)
    })
    .ok()
    .flatten()
}

pub(crate) fn write_clipboard(text: String) {
    with_activity(
        jni_str!("gpuiWriteClipboard"),
        jni_sig!("(Ljava/lang/String;)V"),
        vec![OwnedArgument::Text(Some(text))],
    );
}

pub(crate) fn sync_input(revision: u64, serial: u64, state: Option<TextInputState>) {
    let selection = state.as_ref().map_or(0..0, |state| state.selection.clone());
    let marked = state.as_ref().and_then(|state| state.marked.clone());
    with_activity(
        jni_str!("gpuiSyncInput"),
        jni_sig!("(JJLjava/lang/String;IIII)V"),
        vec![
            OwnedArgument::Long(revision),
            OwnedArgument::Long(serial),
            OwnedArgument::Text(state.map(|state| state.text)),
            OwnedArgument::Int(selection.start as i32),
            OwnedArgument::Int(selection.end as i32),
            OwnedArgument::Int(marked.as_ref().map_or(-1, |range| range.start as i32)),
            OwnedArgument::Int(marked.as_ref().map_or(-1, |range| range.end as i32)),
        ],
    );
}

pub fn scroll_capture_bounds(request: u64, bounds: Option<[i32; 4]>) {
    let [left, top, right, bottom] = bounds.unwrap_or_default();
    with_activity(
        jni_str!("gpuiScrollCaptureBounds"),
        jni_sig!("(JIIII)V"),
        vec![
            OwnedArgument::Long(request),
            OwnedArgument::Int(left),
            OwnedArgument::Int(top),
            OwnedArgument::Int(right),
            OwnedArgument::Int(bottom),
        ],
    );
}

pub fn scroll_capture_rendered(request: u64, scrolled: Option<i32>) {
    with_activity(
        jni_str!("gpuiScrollCaptureRendered"),
        jni_sig!("(JZI)V"),
        vec![
            OwnedArgument::Long(request),
            OwnedArgument::Bool(scrolled.is_some()),
            OwnedArgument::Int(scrolled.unwrap_or_default()),
        ],
    );
}

pub(crate) fn long_press_timeout() -> anyhow::Result<std::time::Duration> {
    attach(&app()?, |env, _| -> anyhow::Result<std::time::Duration> {
        let timeout = env
            .call_static_method(
                jni_str!("android/view/ViewConfiguration"),
                jni_str!("getLongPressTimeout"),
                jni_sig!("()I"),
                &[],
            )
            .and_then(|value| value.i());
        if timeout.is_err() {
            env.exception_clear();
        }
        Ok(std::time::Duration::from_millis(u64::try_from(timeout?)?))
    })
}

pub(crate) fn rasterize_emoji(glyph: u32, size: f32) -> anyhow::Result<Option<Vec<i32>>> {
    attach(&app()?, |env, activity| {
        let result = (|| -> anyhow::Result<Option<Vec<i32>>> {
            let object = env
                .call_method(
                    activity,
                    jni_str!("gpuiRasterizeEmoji"),
                    jni_sig!("(IF)[I"),
                    &[JValue::Int(glyph.try_into()?), JValue::Float(size)],
                )?
                .l()?;
            if object.is_null() {
                return Ok(None);
            }
            let array = env.cast_local::<jni::objects::JIntArray>(object)?;
            let mut pixels = vec![0; array.len(env)?];
            array.get_region(env, 0, &mut pixels)?;
            Ok(Some(pixels))
        })();
        if result.is_err() {
            env.exception_clear();
        }
        result
    })
}
