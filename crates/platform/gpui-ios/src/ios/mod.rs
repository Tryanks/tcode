mod dispatcher;
mod display;
pub mod ffi;
mod platform;
mod text_system;
mod window;

pub(crate) use dispatcher::IosDispatcher;
pub(crate) use display::IosDisplay;
pub(crate) use platform::IosPlatform;
pub(crate) use text_system::IosTextSystem;
pub(crate) use window::IosWindow;

use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
};

thread_local! {
    static PLATFORM: OnceCell<Rc<IosPlatform>> = const { OnceCell::new() };
}

pub(crate) fn platform() -> Rc<dyn gpui::Platform> {
    assert_main_thread();
    PLATFORM.with(|slot| slot.get_or_init(|| Rc::new(IosPlatform::new())).clone())
}

pub(crate) fn with_platform(f: impl FnOnce(&IosPlatform)) {
    PLATFORM.with(|slot| slot.get().map(|platform| f(platform)));
}

pub(crate) fn is_main_thread() -> bool {
    unsafe { libc::pthread_main_np() != 0 }
}

pub(crate) fn assert_main_thread() {
    assert!(
        is_main_thread(),
        "GPUI iOS must be entered on the main thread"
    );
}

pub(crate) type Slot<T> = RefCell<Option<Box<T>>>;

pub(crate) fn fire<T, R>(slot: &RefCell<Option<T>>, call: impl FnOnce(&mut T) -> R) -> Option<R> {
    let mut callback = slot.borrow_mut().take();
    let result = callback.as_mut().map(call);
    if slot.borrow().is_none() {
        *slot.borrow_mut() = callback;
    }
    result
}
