use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::c_void;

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
            unsafe { &*context.cast::<Notifier>() }.changed();
        }
        unsafe extern "C" fn release(context: *mut c_void) {
            unsafe { drop(Box::from_raw(context.cast::<Notifier>())) };
        }
        let context = Box::into_raw(Box::new(Notifier { proxy, id })).cast();
        Self(unsafe { fj_watch_environment(context, changed, release) })
    }
}
impl Drop for Observer {
    fn drop(&mut self) {
        unsafe { fj_unwatch_environment(self.0) };
    }
}

#[cfg(target_os = "macos")]
pub(in crate::native::runner) fn wheel_input(window: &Window, phase: Touch) -> WheelInput {
    unsafe extern "C" {
        fn fj_scroll_momentum(view: *mut c_void) -> bool;
    }
    if let Ok(handle) = window.window_handle()
        && let RawWindowHandle::AppKit(view) = handle.as_raw()
        // SAFETY: The window lends its live view while handling this AppKit scroll event.
        && unsafe { fj_scroll_momentum(view.ns_view.as_ptr()) }
    {
        WheelInput::Momentum(phase)
    } else {
        WheelInput::Trackpad(phase)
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
impl Observer {
    pub(in crate::native) fn attach_scene(
        &self,
        window: &Window,
        visible: bool,
    ) -> Result<(), String> {
        unsafe extern "C" {
            fn fj_attach_scene(owner: *mut c_void, view: *mut c_void, visible: bool) -> bool;
        }
        let handle = window.window_handle().map_err(|e| e.to_string())?;
        let RawWindowHandle::UiKit(h) = handle.as_raw() else {
            return Err("Expected a UIKit view".into());
        };
        // SAFETY: The window and its observer are live on the UIKit thread. The view is held weakly.
        if unsafe { fj_attach_scene(self.0, h.ui_view.as_ptr(), visible) } {
            Ok(())
        } else {
            Err("No foreground application scene for the iOS window".into())
        }
    }

    pub(in crate::native) fn follow_keyboard(&self, app: &mut App) {
        unsafe extern "C" {
            fn fj_keyboard_in_motion(owner: *mut c_void) -> f32;
        }
        // SAFETY: The observer owns the layout guide's tracking view on the UIKit thread.
        let height = unsafe { fj_keyboard_in_motion(self.0) };
        if height >= 0. {
            app.update_window(|info| info.keyboard.bottom = height);
        }
    }

    pub(in crate::native) fn schedule_display(&self, requested: bool) -> bool {
        unsafe extern "C" {
            fn fj_schedule_display(owner: *mut c_void, requested: bool) -> bool;
        }
        // SAFETY: The observer owns the display link until Drop invalidates it on this thread.
        unsafe { fj_schedule_display(self.0, requested) }
    }
}
