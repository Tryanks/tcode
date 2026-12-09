#[cfg(any(target_os = "android", test))]
mod text_input;

#[cfg(target_os = "android")]
pub use text_input::TextInputState;

#[cfg(target_os = "android")]
mod android;

#[cfg(target_os = "android")]
pub use android::{
    ScrollCaptureRequest, after_next_frame, haptic_long_press, haptic_selection, haptic_threshold,
    init_platform, jni_commit_text, jni_delete_backward, jni_finish_composing_text,
    jni_input_state, jni_key_event, jni_on_back, jni_on_insets, jni_power_save_mode,
    jni_refresh_rate, jni_scroll_capture, jni_set_composing_text, jni_thermal_status, platform,
    scroll_capture_bounds, scroll_capture_rendered, set_back_callback, set_scroll_capture_callback,
    webview,
};

#[cfg(not(target_os = "android"))]
pub fn platform() -> std::rc::Rc<dyn gpui::Platform> {
    panic!("gpui-android::platform() is only available on Android")
}

#[cfg(target_os = "android")]
static FIRST_FRAME_RENDERED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "android")]
pub fn first_frame_rendered() -> bool {
    FIRST_FRAME_RENDERED.load(std::sync::atomic::Ordering::Acquire)
}
