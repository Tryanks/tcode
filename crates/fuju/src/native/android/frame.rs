use ndk_sys::{AChoreographer_getInstance, AChoreographer_postFrameCallback64};
use std::{cell::Cell, ffi::c_void, ptr};

#[derive(Clone, Copy, PartialEq)]
enum Frame {
    Idle,
    Pending,
    Ready,
}

thread_local! {
    static FRAME: Cell<Frame> = const { Cell::new(Frame::Idle) };
}

unsafe extern "C" fn vsync(_: i64, _: *mut c_void) {
    let _ = FRAME.try_with(|state| state.set(Frame::Ready));
}

pub(in crate::native) fn request() -> Result<(), String> {
    if FRAME.get() != Frame::Idle {
        return Ok(());
    }
    // SAFETY: The NativeActivity loop owns a prepared ALooper. Choreographer
    // calls back on that thread. No resource from a surface crosses the callback.
    unsafe {
        let source = AChoreographer_getInstance();
        if source.is_null() {
            return Err("Android display clock unavailable".into());
        }
        FRAME.set(Frame::Pending);
        AChoreographer_postFrameCallback64(source, Some(vsync), ptr::null_mut());
    }
    Ok(())
}

pub(in crate::native) fn take() -> bool {
    if FRAME.get() == Frame::Ready {
        FRAME.set(Frame::Idle);
        return true;
    }
    false
}

use ndk::native_window::{FrameRateCompatibility, NativeWindow};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(in crate::native) struct Refresh {
    until: Option<Instant>,
    current: f32,
}

impl Refresh {
    pub(in crate::native) fn input(&mut self) {
        self.until = Some(Instant::now() + Duration::from_millis(100));
    }

    pub(in crate::native) fn sync(
        &mut self,
        surface: &NativeWindow,
        maximum: f32,
    ) -> Option<Duration> {
        let wait = self
            .until
            .and_then(|at| at.checked_duration_since(Instant::now()));
        let rate = if wait.is_some() { maximum } else { 0. };
        if rate != self.current
            && surface
                .set_frame_rate(rate, FrameRateCompatibility::Default)
                .is_ok()
        {
            self.current = rate;
        }
        wait
    }

    pub(in crate::native) fn pause(&mut self, surface: &NativeWindow) {
        self.until = None;
        self.sync(surface, 0.);
    }
}
