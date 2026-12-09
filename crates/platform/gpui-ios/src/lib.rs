use std::rc::Rc;

pub mod text_input;

#[cfg(any(target_os = "ios", test))]
mod key_input;

#[cfg(target_os = "ios")]
mod ios;

#[cfg(target_os = "ios")]
pub use ios::ffi::*;

#[cfg(target_os = "ios")]
pub fn platform() -> Rc<dyn gpui::Platform> {
    ios::platform()
}

#[cfg(not(target_os = "ios"))]
pub fn platform() -> Rc<dyn gpui::Platform> {
    panic!("gpui-ios::platform() is only available when target_os = \"ios\"")
}

#[cfg(target_os = "ios")]
pub fn with_native_paste(item: gpui::ClipboardItem, paste: impl FnOnce()) {
    ios::with_platform(|platform| platform.with_native_paste(item, paste));
}
