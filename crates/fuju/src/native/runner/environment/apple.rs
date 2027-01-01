use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::c_void;

// Matches FjEnvironment in environment.m. The caller supplies zeroed storage.
#[repr(C)]
struct Environment {
    safe: [f32; 4],
    keyboard: f32,
    contrast: bool,
    reduced: bool,
    language: [u8; 128],
}
unsafe extern "C" {
    fn fj_environment(view: *mut c_void, out: *mut Environment);
    fn fj_watch_environment(
        context: *mut c_void,
        changed: unsafe extern "C" fn(*mut c_void),
        release: unsafe extern "C" fn(*mut c_void),
    ) -> *mut c_void;
    fn fj_unwatch_environment(observer: *mut c_void);
}

pub(in crate::native) struct Observer(*mut c_void);

impl Observer {
    pub(in crate::native) fn new(id: WindowId, proxy: EventLoopProxy<HostEvent>) -> Self {
        unsafe extern "C" fn changed(context: *mut c_void) {
            // The ObjC observer holds the box until after this call.
            unsafe { &*context.cast::<Notifier>() }.changed();
        }
        unsafe extern "C" fn release(context: *mut c_void) {
            // Called once by the observer's dealloc.
            unsafe { drop(Box::from_raw(context.cast::<Notifier>())) };
        }
        let context = Box::into_raw(Box::new(Notifier { proxy, id })).cast();
        Self(unsafe { fj_watch_environment(context, changed, release) })
    }
}
impl Drop for Observer {
    fn drop(&mut self) {
        // This is the retained object returned by fj_watch_environment.
        unsafe { fj_unwatch_environment(self.0) };
    }
}

pub(super) fn refresh(app: &mut App, window: &Window) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let view = match handle.as_raw() {
        RawWindowHandle::UiKit(h) => h.ui_view.as_ptr(),
        RawWindowHandle::AppKit(h) => h.ns_view.as_ptr(),
        _ => return,
    };
    // Only floats, booleans and bytes. The view is borrowed on its UI thread.
    let mut env: Environment = unsafe { std::mem::zeroed() };
    unsafe { fj_environment(view, &mut env) };
    let [left, top, right, bottom] = env.safe;
    app.update_window(|info| {
        info.preferences.high_contrast = env.contrast;
        info.preferences.reduce_motion = env.reduced;
        info.safe_area = Edges::new(left, top, right, bottom);
        #[cfg(target_os = "ios")]
        {
            info.keyboard.bottom = env.keyboard;
        }
    });
    let language = env.language.split(|&b| b == 0).next().unwrap_or_default();
    if !language.is_empty()
        && let Ok(language) = std::str::from_utf8(language)
    {
        app.set_language(language);
    }
}

#[cfg(target_os = "ios")]
pub(in crate::native) fn attach_scene(window: &Window, visible: bool) -> Result<(), String> {
    unsafe extern "C" {
        fn fj_attach_scene(view: *mut c_void, visible: bool) -> bool;
    }
    let handle = window.window_handle().map_err(|e| e.to_string())?;
    let RawWindowHandle::UiKit(h) = handle.as_raw() else {
        return Err("Expected a UIKit view".into());
    };
    // The event loop retains the UIWindow and runs here on the main thread.
    if unsafe { fj_attach_scene(h.ui_view.as_ptr(), visible) } {
        Ok(())
    } else {
        Err("No foreground application scene for the iOS window".into())
    }
}
