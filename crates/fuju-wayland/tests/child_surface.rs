#![cfg(target_os = "linux")]

#[path = "../../platform/wayland-nest/tests/common/mod.rs"]
mod common;

use std::ffi::CStr;
use std::mem::MaybeUninit;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use tcode_wayland_preview::*;
use wayland_nest::ViewId;
use webkit2gtk::WebViewExt as _;

const GREEN: [u8; 3] = [0, 128, 0];
const BLACK: [u8; 3] = [0, 0, 0];

fn until(label: &str, mut check: impl FnMut() -> bool) {
    let limit = Instant::now() + Duration::from_secs(15);
    while !check() {
        while gtk::events_pending() {
            gtk::main_iteration_do(false);
        }
        assert!(Instant::now() < limit, "timed out waiting for {label}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn notice(id: u64) -> Option<NativeEvent> {
    let mut output = MaybeUninit::<NativeEvent>::uninit();
    // SAFETY: poll initializes exactly one event when it returns a nonzero kind.
    let received = unsafe { tcode_wl_poll(id, output.as_mut_ptr()) } != 0;
    received.then(|| unsafe { output.assume_init() })
}

fn press(id: u64, key: u32) {
    tcode_wl_key(id, key, 1);
    tcode_wl_key(id, key, 0);
}

// On assertion failure release all foreign surface references before Session
// destroys its outer display.
struct ViewGuard(u64);

impl Drop for ViewGuard {
    fn drop(&mut self) {
        tcode_wl_close(self.0);
        tcode_wl_leave();
    }
}

#[test]
fn a_real_webkit_child_is_clipped_interactive_and_detachable() {
    let session = common::Session::start();
    session.map_parent();
    // SAFETY: Session owns this wl_surface and its display until after leave.
    let detected = unsafe { tcode_wl_open(session.surface().as_ptr()) };
    let id = if unsafe { libloading::Library::new("libwayland-client.so.0") }.is_ok_and(|client| {
        unsafe { client.get::<unsafe extern "C" fn()>(b"wl_proxy_get_display\0") }.is_ok()
    }) {
        assert_ne!(
            detected, 0,
            "find the owning display from a real wl_surface"
        );
        detected
    } else {
        assert_eq!(
            detected, 0,
            "older libwayland must decline automatic discovery"
        );
        // SAFETY: the test toolkit owns both handles on one mapped window.
        unsafe { tcode_wl_open_on_display(session.surface().as_ptr(), session.display().as_ptr()) }
    };
    assert_ne!(id, 0, "open the native child on the parent's display");
    let guard = ViewGuard(id);
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title(&ViewId(id).title());
    window.set_decorated(false);
    let webview = webkit2gtk::WebView::new();
    window.add(&webview);
    webview.load_html(r#"<style>body {margin:0;background:green} input{position:absolute;left:15px;top:15px}</style><input onfocus="document.title='focused'" oninput="document.title=this.value">"#, None);
    window.show_all();

    let shown = |x, y| futures_lite::future::block_on(session.shown(x, y));
    tcode_wl_place(id, 100, 80, 240, 180, 120, 1, 0, 0, 240, 180);
    session.commit_parent();
    until("positioned child", || shown(105, 85) == GREEN);
    assert_eq!(shown(98, 85), BLACK);
    session.click(130, 105);
    until("outer press reaches focus owner", || {
        notice(id).is_some_and(|event| event.kind == 1)
    });
    tcode_wl_focus(id, 1);
    until("DOM input focus after the physical click", || {
        webview.title().as_deref() == Some("focused")
    });
    until("input method ready on the focused child", || {
        notice(id).is_some_and(|event| event.kind == 2)
    });
    let mut shift = 0;
    // SAFETY: valid terminated UTF-8 and writable integer.
    let code = unsafe { tcode_wl_keycode(c"x".as_ptr(), &mut shift) };
    assert!(code > 0);
    assert_eq!(shift, 0);
    press(id, code as u32);
    until("typed evdev key", || {
        webview.title().as_deref() == Some("x")
    });
    // SAFETY: valid terminated UTF-8.
    unsafe { tcode_wl_commit(id, c"日本".as_ptr()) };
    until("committed text", || {
        webview.title().as_deref() == Some("x日本")
    });

    tcode_wl_key(id, wayland_nest::modifier::CONTROL, 1);
    press(id, 30); // Ctrl+A
    press(id, 46); // Ctrl+C
    tcode_wl_key(id, wayland_nest::modifier::CONTROL, 0);
    until("copy from the focused page", || {
        notice(id).is_some_and(|event| {
            event.kind == 4 && !event.text.is_null()
            // SAFETY: this is the current event's UTF-8 host allocation.
            && unsafe { CStr::from_ptr(event.text) } == c"x日本"
        })
    });
    tcode_wl_offer_clipboard();
    tcode_wl_key(id, wayland_nest::modifier::CONTROL, 1);
    press(id, 47); // Ctrl+V
    tcode_wl_key(id, wayland_nest::modifier::CONTROL, 0);
    until("nested paste request", || {
        let Some(event) = notice(id).filter(|event| event.kind == 5) else {
            return false;
        };
        // SAFETY: the request originated from this focused child; UTF-8 is terminated.
        unsafe { tcode_wl_paste(event.request, c"clipboard ✓".as_ptr()) };
        true
    });
    until("pasted host text", || {
        webview.title().as_deref() == Some("clipboard ✓")
    });

    tcode_wl_place(id, 200, 100, 240, 180, 150, 1, 10, 20, 80, 70);
    session.commit_parent();
    until("moved and clipped child", || shown(285, 185) == GREEN);
    assert_eq!(shown(205, 185), BLACK);
    assert_eq!(shown(295, 185), BLACK);
    assert_eq!(shown(105, 85), BLACK);
    tcode_wl_place(id, 200, 100, 240, 180, 150, 0, 10, 20, 80, 70);
    session.commit_parent();
    until("hidden child", || shown(285, 185) == BLACK);
    tcode_wl_place(id, 100, 100, 200, 160, 120, 1, 0, 0, 200, 160);
    session.commit_parent();
    until("restored child", || shown(285, 185) == GREEN);
    window.close();
    tcode_wl_close(id);
    session.commit_parent();
    until("detached child", || shown(285, 185) == BLACK);
    drop(guard);
    tcode_wl_leave();
}
