//! Linux C ABI for a Fuju window that owns a Wayland surface. All calls are made
//! on the window/GTK thread. The caller keeps that window alive through close.
#![cfg(target_os = "linux")]

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{CStr, CString, c_char, c_void};
use std::os::fd::BorrowedFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::ptr::{NonNull, null};
use wayland_nest::{Caret, Crop, Event, Nest, Paste, ViewId};

struct Bridge {
    display: NonNull<c_void>,
    nest: Nest,
    next: u64,
    views: HashMap<ViewId, VecDeque<Notice>>,
    focus: Option<ViewId>,
    keys: HashSet<u32>,
    pastes: HashMap<u64, (ViewId, Paste)>,
    copied: Option<CString>,
}

enum Notice {
    Pressed,
    Caret(Option<Caret>),
    Copied(String),
    Paste(u64),
}

thread_local! { static BRIDGE: RefCell<Option<Bridge>> = const { RefCell::new(None) }; }

#[repr(C)]
pub struct NativeEvent {
    pub kind: i32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub text: *const c_char,
    pub request: u64,
}

fn with_bridge<T: Default>(f: impl FnOnce(&mut Bridge) -> T) -> T {
    BRIDGE.with_borrow_mut(|state| state.as_mut().map(f).unwrap_or_default())
}

impl Bridge {
    fn blur(&mut self) {
        if let Some(notices) = self.focus.and_then(|view| self.views.get_mut(&view)) {
            notices.retain(|notice| !matches!(notice, Notice::Copied(_) | Notice::Paste(_)));
        }
        self.pastes.clear();
        for key in self.keys.drain() {
            self.nest.key(key, false);
        }
        self.nest.compose_text(String::new(), None);
        self.nest.focus(None);
        self.focus = None;
    }

    fn drain(&mut self) {
        let events = self.nest.events();
        while let Ok(event) = events.try_recv() {
            let (id, notice) = match event {
                Event::PointerPressed(id) => (id, Notice::Pressed),
                Event::TextInput { view, caret } => (view, Notice::Caret(caret)),
                Event::Copied { view, text } => {
                    let Some(id) = view.filter(|view| self.focus == Some(*view)) else {
                        continue;
                    };
                    (id, Notice::Copied(text))
                }
                Event::Paste {
                    view,
                    request: paste,
                } => {
                    let Some(id) = view.filter(|view| self.focus == Some(*view)) else {
                        continue;
                    };
                    self.next += 1;
                    self.pastes.insert(self.next, (id, paste));
                    (id, Notice::Paste(self.next))
                }
            };
            if let Some(events) = self.views.get_mut(&id) {
                events.push_back(notice);
            }
        }
    }
}

/// GDK's display name can reflect the outer WAYLAND_DISPLAY. Verify the peer
/// socket of its actual Wayland connection before mapping any GTK toplevel.
fn gtk_owns_socket(socket: &str) -> Option<bool> {
    let expected = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(socket);
    // SAFETY: start_gtk has initialized GTK on this thread and checked the
    // display's GdkWaylandDisplay type. Both libraries outlive these calls.
    let fd = unsafe {
        let gdk = libloading::Library::new("libgdk-3.so.0").ok()?;
        let wayland = libloading::Library::new("libwayland-client.so.0").ok()?;
        let default = gdk
            .get::<unsafe extern "C" fn() -> *mut c_void>(b"gdk_display_get_default\0")
            .ok()?;
        let display = gdk
            .get::<unsafe extern "C" fn(*mut c_void) -> *mut c_void>(
                b"gdk_wayland_display_get_wl_display\0",
            )
            .ok()?;
        let get_fd = wayland
            .get::<unsafe extern "C" fn(*mut c_void) -> i32>(b"wl_display_get_fd\0")
            .ok()?;
        let display = NonNull::new(display(default()))?;
        get_fd(display.as_ptr())
    };
    if fd < 0 {
        return None;
    }
    // SAFETY: GTK owns this live descriptor. The stream drops only our duplicate.
    let duplicate = unsafe { BorrowedFd::borrow_raw(fd) }
        .try_clone_to_owned()
        .ok()?;
    let peer = UnixStream::from(duplicate).peer_addr().ok()?;
    Some(peer.as_pathname() == Some(expected.as_path()))
}

/// # Safety
/// `parent` is a live Fuju wl_surface, not an X11 window. It must outlive close on the UI thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcode_wl_open(parent: *mut c_void) -> u64 {
    let Some(parent) = NonNull::new(parent) else {
        return 0;
    };
    // Wayland before wl_proxy_get_display cannot safely recover the connection
    // from the exported surface. Leave the platform's fallback available there.
    let display = unsafe {
        let Ok(lib) = libloading::Library::new("libwayland-client.so.0") else {
            return 0;
        };
        let Ok(get) =
            lib.get::<unsafe extern "C" fn(*mut c_void) -> *mut c_void>(b"wl_proxy_get_display\0")
        else {
            return 0;
        };
        NonNull::new(get(parent.as_ptr()))
    };
    let Some(display) = display else { return 0 };
    // SAFETY: libwayland returned the parent surface's own display.
    unsafe { tcode_wl_open_on_display(parent.as_ptr(), display.as_ptr()) }
}

/// Opens a child when the host toolkit exposes both Wayland handles, including
/// on libwayland versions predating wl_proxy_get_display.
///
/// # Safety
/// `parent` must be a live wl_surface on `display`, and the UI thread must
/// keep both alive until the child is closed and the bridge leaves its host.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcode_wl_open_on_display(
    parent: *mut c_void,
    display: *mut c_void,
) -> u64 {
    let (Some(parent), Some(display)) = (NonNull::new(parent), NonNull::new(display)) else {
        return 0;
    };
    BRIDGE.with_borrow_mut(|slot| {
        if slot.is_none() {
            // SAFETY: the Fuju display remains live through tcode_wl_leave.
            let Ok(nest) = (unsafe { Nest::start(display) }) else {
                return 0;
            };
            if let Err(error) = nest.start_gtk() {
                eprintln!("Wayland preview: {error}");
                nest.leave_host();
                return 0;
            }
            if gtk_owns_socket(nest.socket_name()) != Some(true) {
                eprintln!("Wayland preview: GTK did not select the private compositor");
                nest.leave_host();
                return 0;
            }
            *slot = Some(Bridge {
                display,
                nest,
                next: 0,
                views: HashMap::new(),
                focus: None,
                keys: HashSet::new(),
                pastes: HashMap::new(),
                copied: None,
            });
        }
        let bridge = slot.as_mut().unwrap();
        if bridge.display != display {
            return 0;
        }
        bridge.next += 1;
        let id = ViewId(bridge.next);
        // SAFETY: the caller guarantees the parent survives until synchronous detach.
        if let Err(error) = unsafe { bridge.nest.attach_child(id, parent) } {
            eprintln!("Wayland preview: {error}");
            return 0;
        }
        bridge.views.insert(id, VecDeque::new());
        id.0
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_wl_place(
    id: u64,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    scale120: i32,
    visible: i32,
    crop_x: i32,
    crop_y: i32,
    crop_width: i32,
    crop_height: i32,
) {
    let id = ViewId(id);
    with_bridge(|b| {
        if !b.views.contains_key(&id) {
            return;
        }
        let scale = scale120.clamp(30, 960) as f32 / 120.;
        let width = width.max(0);
        let height = height.max(0);
        let crop_x = crop_x.clamp(0, width);
        let crop_y = crop_y.clamp(0, height);
        let crop = Crop {
            x: crop_x,
            y: crop_y,
            width: crop_width.clamp(0, width - crop_x),
            height: crop_height.clamp(0, height - crop_y),
        };
        let crop = if visible != 0 {
            crop
        } else {
            Crop {
                width: 0,
                height: 0,
                ..crop
            }
        };
        if (crop.width == 0 || crop.height == 0) && b.focus == Some(id) {
            b.blur();
        }
        b.nest.place_child(id, (x, y), (width, height), crop, scale);
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_wl_focus(id: u64, focused: i32) {
    let id = ViewId(id);
    with_bridge(|b| {
        if !b.views.contains_key(&id) {
            return;
        }
        if focused != 0 && b.focus != Some(id) {
            b.blur();
            b.nest.focus(Some(id));
            b.focus = Some(id);
        } else if focused == 0 && b.focus == Some(id) {
            b.blur();
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_wl_key(id: u64, key: u32, down: i32) {
    with_bridge(|b| {
        if b.focus != Some(ViewId(id)) || key > 0x2ff {
            return;
        }
        if down != 0 && b.keys.insert(key) {
            b.nest.key(key, true);
        }
        if down == 0 && b.keys.remove(&key) {
            b.nest.key(key, false);
        }
    });
}

/// # Safety
/// `text` is null or a NUL-terminated UTF-8 allocation, `shift` points to a writable integer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcode_wl_keycode(text: *const c_char, shift: *mut i32) -> i32 {
    if text.is_null() || shift.is_null() {
        return 0;
    }
    let Ok(label) = (unsafe { CStr::from_ptr(text) }).to_str() else {
        return 0;
    };
    let Some((code, shifted)) = wayland_nest::evdev_key(label) else {
        return 0;
    };
    unsafe {
        shift.write(i32::from(shifted));
    }
    code as i32
}

/// # Safety
/// `text` is null or a NUL-terminated UTF-8 allocation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcode_wl_commit(id: u64, text: *const c_char) {
    if text.is_null() {
        return;
    }
    let value = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    with_bridge(|b| {
        if b.focus == Some(ViewId(id)) {
            b.nest.commit_text(value.into_owned());
        }
    });
}

/// # Safety
/// `text` is null or a NUL-terminated UTF-8 allocation. Positions are UTF-8 bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcode_wl_preedit(id: u64, text: *const c_char, start: i32, end: i32) {
    if text.is_null() {
        return;
    }
    let value = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    let cursor = (start >= 0
        && end >= start
        && value.is_char_boundary(start as usize)
        && value.is_char_boundary(end as usize))
    .then_some(start as usize..end as usize);
    with_bridge(|b| {
        if b.focus == Some(ViewId(id)) {
            b.nest.compose_text(value.into_owned(), cursor);
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_wl_offer_clipboard() {
    with_bridge(|b| {
        if b.focus.is_some() {
            b.nest.offer_clipboard();
        }
    });
}

/// # Safety
/// Any non-null `output` must point to one writable NativeEvent. Its UTF-8 string is valid only until the next poll/leave.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcode_wl_poll(id: u64, output: *mut NativeEvent) -> i32 {
    if output.is_null() {
        return 0;
    }
    with_bridge(|b| {
        b.drain();
        let Some(notice) = b.views.get_mut(&ViewId(id)).and_then(VecDeque::pop_front) else {
            return 0;
        };
        let mut result = NativeEvent {
            kind: 0,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            text: null(),
            request: 0,
        };
        result.kind = match notice {
            Notice::Pressed => 1,
            Notice::Caret(Some(c)) => {
                (result.x, result.y, result.width, result.height) = (c.x, c.y, c.width, c.height);
                2
            }
            Notice::Caret(None) => 3,
            Notice::Copied(text) => {
                b.copied = CString::new(text).ok();
                result.text = b.copied.as_ref().map_or(null(), |s| s.as_ptr());
                4
            }
            Notice::Paste(request) => {
                result.request = request;
                5
            }
        };
        let kind = result.kind;
        unsafe {
            output.write(result);
        }
        kind
    })
}

/// # Safety
/// `text` is null (no text) or a NUL-terminated UTF-8 allocation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcode_wl_paste(request: u64, text: *const c_char) {
    with_bridge(|b| {
        if let Some((id, paste)) = b.pastes.remove(&request) {
            let text = if b.focus == Some(id) && !text.is_null() {
                Some(
                    unsafe { CStr::from_ptr(text) }
                        .to_string_lossy()
                        .into_owned(),
                )
            } else {
                None
            };
            paste.answer(text);
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_wl_close(id: u64) {
    let id = ViewId(id);
    with_bridge(|b| {
        if b.views.remove(&id).is_some() {
            if b.focus == Some(id) {
                b.blur();
            }
            b.pastes.retain(|_, (owner, _)| *owner != id);
            b.nest.detach(id);
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_wl_leave() {
    BRIDGE.with_borrow_mut(|slot| {
        if let Some(mut b) = slot.take() {
            b.blur();
            for (id, _) in b.views.drain() {
                b.nest.detach(id);
            }
            b.nest.leave_host();
        }
    });
}
