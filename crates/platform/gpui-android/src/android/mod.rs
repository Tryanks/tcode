macro_rules! emit {
    ($callbacks:expr, $slot:ident($($arg:expr),*)) => {{
        let callback = $callbacks.borrow_mut().$slot.take();
        if let Some(mut callback) = callback {
            let result = callback($($arg),*);
            $callbacks.borrow_mut().$slot = Some(callback);
            Some(result)
        } else {
            None
        }
    }};
}

mod dispatcher;
mod display;
mod host;
mod platform;
mod text;
mod vsync;
pub mod webview;
mod window;

use android_activity::AndroidApp;
use std::{cell::RefCell, rc::Rc};

pub(crate) use platform::AndroidPlatform;

pub use host::{
    ScrollCaptureRequest, haptic_long_press, haptic_selection, haptic_threshold,
    scroll_capture_bounds, scroll_capture_rendered,
};
#[doc(hidden)]
pub use host::{
    commit_text as jni_commit_text, delete_backward as jni_delete_backward,
    finish_composing_text as jni_finish_composing_text, input_state as jni_input_state,
    key_event as jni_key_event, on_back as jni_on_back, on_insets as jni_on_insets,
    power_save_mode as jni_power_save_mode, refresh_rate as jni_refresh_rate,
    scroll_capture as jni_scroll_capture, set_composing_text as jni_set_composing_text,
    thermal_status as jni_thermal_status,
};

thread_local! {
    static PLATFORM: RefCell<Option<Rc<AndroidPlatform>>> = const { RefCell::new(None) };
}

fn with_platform(f: impl FnOnce(&AndroidPlatform)) {
    PLATFORM.with(|slot| {
        f(slot
            .borrow()
            .as_ref()
            .expect("gpui-android::init_platform() must be called first"))
    });
}

pub fn set_scroll_capture_callback(callback: impl FnMut(ScrollCaptureRequest) + 'static) {
    with_platform(|platform| platform.set_scroll_capture_callback(Box::new(callback)));
}

pub fn after_next_frame(callback: impl FnOnce() + 'static) {
    with_platform(|platform| platform.after_next_frame(Box::new(callback)));
}

pub fn set_back_callback(callback: impl FnMut() + 'static) {
    with_platform(|platform| platform.set_process_back_callback(Box::new(callback)));
}

pub fn init_platform(app: &AndroidApp) {
    host::initialize(app);
    PLATFORM.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_some() {
            log::warn!("replacing a previous gpui-android platform instance");
        }
        *slot = Some(Rc::new(AndroidPlatform::new(app.clone())));
    });
}

pub fn platform() -> Rc<dyn gpui::Platform> {
    PLATFORM.with(|slot| {
        slot.borrow()
            .as_ref()
            .cloned()
            .expect("gpui-android::init_platform() must be called before platform()")
    })
}
