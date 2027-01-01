use super::*;
use ::windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Globalization::GetUserDefaultLocaleName,
        UI::{
            Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                GetCaretBlinkTime, GetSystemMetrics, SM_CARETBLINKINGENABLED,
                SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SYSTEM_METRICS_INDEX,
                SystemParametersInfoW, WM_NCDESTROY, WM_SETTINGCHANGE,
            },
        },
    },
    core::BOOL,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub(in crate::native) fn observe(window: &Window, proxy: EventLoopProxy<HostEvent>) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let context = Box::into_raw(Box::new(Notifier {
        id: window.id(),
        proxy,
    }));
    let hwnd = HWND(handle.hwnd.get() as _);
    // The callback takes ownership on success and runs on the window thread.
    if !unsafe { SetWindowSubclass(hwnd, Some(changed), context as usize, context as usize) }
        .as_bool()
    {
        unsafe { drop(Box::from_raw(context)) };
    }
}

unsafe extern "system" fn changed(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    let context = data as *mut Notifier;
    match msg {
        WM_SETTINGCHANGE => unsafe { &*context }.changed(),
        WM_NCDESTROY => unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(changed), id);
            drop(Box::from_raw(context));
        },
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

pub(super) fn refresh(app: &mut App) {
    // Both calls read process-independent user settings and take no pointers.
    let interval = unsafe {
        if GetSystemMetrics(SYSTEM_METRICS_INDEX(SM_CARETBLINKINGENABLED as i32)) == 0 {
            Duration::ZERO
        } else {
            match GetCaretBlinkTime() {
                u32::MAX => Duration::ZERO,
                0 => CARET_INTERVAL,
                ms => Duration::from_millis(ms.min(10_000).into()),
            }
        }
    };
    app.system_caret_blink(interval);
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let mut animate = BOOL(1);
    let mut language = [0u16; 85];
    // All pointers are valid stack outputs with the type required for this setting.
    let n = unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some(std::ptr::from_mut(&mut contrast).cast()),
            Default::default(),
        );
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(std::ptr::from_mut(&mut animate).cast()),
            Default::default(),
        );
        GetUserDefaultLocaleName(&mut language)
    };
    if n > 1 {
        app.set_language(String::from_utf16_lossy(&language[..(n as usize - 1)]));
    }
    app.update_window(|info| {
        info.preferences.reduce_motion = !animate.as_bool();
        info.preferences.high_contrast = contrast.dwFlags.contains(HCF_HIGHCONTRASTON);
    });
}
