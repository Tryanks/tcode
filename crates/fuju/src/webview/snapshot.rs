//! Asynchronous engine commands. No UI callback runs on an engine's stack.
use super::{Listeners, WebEvent};
use std::sync::Arc;
use wry::WebView;

#[cfg(target_os = "ios")]
use wry::WebViewExtIOS;
#[cfg(target_os = "macos")]
use wry::WebViewExtMacOS;
#[cfg(target_os = "windows")]
use wry::WebViewExtWindows;
#[cfg(target_os = "linux")]
use {webkit2gtk::WebViewExt, wry::WebViewExtUnix};

fn finish(events: &Listeners, request: u64, result: Result<Arc<[u8]>, String>) {
    // Native completion handlers cannot unwind across their foreign ABI.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        events.emit(WebEvent::Captured { request, result });
    }));
}

pub(super) fn stop(engine: &WebView) -> Result<(), String> {
    #[cfg(target_vendor = "apple")]
    // The native child is still attached on its main thread.
    unsafe {
        engine.webview().stopLoading();
    }
    #[cfg(target_os = "windows")]
    unsafe { engine.webview().Stop() }.map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    engine.webview().stop_loading();
    Ok(())
}

#[cfg(target_vendor = "apple")]
pub(super) fn capture(engine: &WebView, request: u64, events: Listeners) -> Result<(), String> {
    use std::ffi::c_void;
    unsafe extern "C" {
        fn fj_web_snapshot(
            view: *const c_void,
            context: *mut c_void,
            complete: unsafe extern "C" fn(*mut c_void, *const u8, usize),
        );
    }
    unsafe extern "C" fn complete(context: *mut c_void, data: *const u8, len: usize) {
        // The native capture object releases the box exactly once, even
        // on cancellation. The byte slice is valid during this callback.
        let (request, events) = *unsafe { Box::from_raw(context.cast::<(u64, Listeners)>()) };
        let result = if data.is_null() || len == 0 {
            Err("WebKit did not return a snapshot".into())
        } else {
            Ok(Arc::from(unsafe { std::slice::from_raw_parts(data, len) }))
        };
        finish(&events, request, result);
    }
    let context = Box::into_raw(Box::new((request, events))).cast();
    let view = engine.webview();
    unsafe { fj_web_snapshot(std::ptr::from_ref(&*view).cast(), context, complete) };
    Ok(())
}

#[cfg(target_os = "windows")]
pub(super) fn capture(engine: &WebView, request: u64, events: Listeners) -> Result<(), String> {
    use webview2_com::{
        CapturePreviewCompletedHandler,
        Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
    };
    use windows::Win32::System::Com::{
        IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
        StructuredStorage::CreateStreamOnHGlobal,
    };
    fn bytes(data: &IStream) -> Result<Arc<[u8]>, String> {
        let mut stat = STATSTG::default();
        // Only WebView2 writes here. The callback runs after it finishes.
        unsafe { data.Stat(&mut stat, STATFLAG_NONAME) }.map_err(|e| e.to_string())?;
        if !(1..=256 * 1024 * 1024).contains(&stat.cbSize) {
            return Err("Invalid screenshot length".into());
        }
        let mut bytes = vec![0; stat.cbSize as usize];
        let mut read = 0;
        unsafe {
            data.Seek(0, STREAM_SEEK_SET, None)
                .map_err(|e| e.to_string())?;
            data.Read(
                bytes.as_mut_ptr().cast(),
                bytes.len() as u32,
                Some(&mut read),
            )
            .ok()
            .map_err(|e| e.to_string())?;
        }
        if read as usize != bytes.len() {
            return Err("Incomplete WebView2 snapshot".into());
        }
        Ok(bytes.into())
    }
    let target =
        unsafe { CreateStreamOnHGlobal(Default::default(), true) }.map_err(|e| e.to_string())?;
    let data = target.clone();
    let callback =
        CapturePreviewCompletedHandler::create(Box::new(move |status: windows_core::Result<()>| {
            finish(
                &events,
                request,
                status.map_err(|e| e.to_string()).and_then(|_| bytes(&data)),
            );
            Ok(())
        }));
    unsafe {
        engine.webview().CapturePreview(
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
            &target,
            &callback,
        )
    }
    .map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
pub(super) fn capture(engine: &WebView, request: u64, events: Listeners) -> Result<(), String> {
    engine.webview().snapshot(
        webkit2gtk::SnapshotRegion::Visible,
        webkit2gtk::SnapshotOptions::empty(),
        None::<&gtk::gio::Cancellable>,
        move |result| {
            let result = result.map_err(|e| e.to_string()).and_then(|snapshot| {
                let mut bytes = Vec::new();
                snapshot
                    .write_to_png(&mut bytes)
                    .map_err(|e| e.to_string())?;
                Ok(bytes.into())
            });
            finish(&events, request, result);
        },
    );
    Ok(())
}
