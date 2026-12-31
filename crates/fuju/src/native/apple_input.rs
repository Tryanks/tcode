use super::{
    input::{InputMirror, Update},
    *,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    ffi::c_void,
    sync::atomic::{AtomicI64, Ordering},
};

static NEXT: AtomicI64 = AtomicI64::new(1);
#[cfg(target_os = "macos")]
mod mac;

/// A snapshot only lives for the duration of one call across this boundary.
/// The four indices count UTF-16 units. Text bytes use UTF-8 in both directions.
#[repr(C)]
struct Buffer {
    text: *const u8,
    len: usize,
    anchor: usize,
    cursor: usize,
    from: usize,
    to: usize,
}

type Notify = unsafe extern "C" fn(*const c_void, i64, *const Buffer);

unsafe extern "C" {
    fn fj_input_create(view: *mut c_void, owner: *const c_void, changed: Notify) -> *mut c_void;
    fn fj_input_bind(
        peer: *mut c_void,
        session: i64,
        value: *const Buffer,
        purpose: i32,
        action: i32,
        autocorrect: bool,
        show: bool,
    );
    fn fj_input_caret(peer: *mut c_void, x: f32, y: f32, width: f32, height: f32);
    #[cfg(target_os = "ios")]
    fn fj_input_install_paste(
        peer: *mut c_void,
        paste: unsafe extern "C" fn(*const c_void, i64, *const u8, usize),
    );
    fn fj_input_show(peer: *mut c_void);
    fn fj_input_drop(peer: *mut c_void);
}

struct Sender {
    id: i64,
    events: EventLoopProxy<HostEvent>,
    #[cfg(target_os = "macos")]
    geometry: std::cell::RefCell<Option<mac::Geometry>>,
}

pub(super) struct Keyboard {
    pub id: i64,
    pub mirror: InputMirror,
    peer: *mut c_void,
    // Retain the address passed to the native view until after fj_input_drop.
    _sender: Box<Sender>,
    caret: Option<Rect>,
}

impl Keyboard {
    pub fn new(window: &Window, events: EventLoopProxy<HostEvent>) -> Result<Self, String> {
        let handle = window.window_handle().map_err(|e| e.to_string())?;
        let view = match handle.as_raw() {
            #[cfg(target_os = "ios")]
            RawWindowHandle::UiKit(h) => h.ui_view.as_ptr(),
            #[cfg(target_os = "macos")]
            RawWindowHandle::AppKit(h) => h.ns_view.as_ptr(),
            _ => return Err("Expected an Apple view".into()),
        };
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let owner = Box::new(Sender {
            id,
            events,
            #[cfg(target_os = "macos")]
            geometry: Default::default(),
        });
        // The view is borrowed from the window and used only on its main thread.
        let peer = unsafe { fj_input_create(view, std::ptr::from_ref(&*owner).cast(), changed) };
        if peer.is_null() {
            return Err("Unable to create a native text input client".into());
        }
        #[cfg(target_os = "macos")]
        unsafe {
            mac::install(peer);
        }
        #[cfg(target_os = "ios")]
        unsafe {
            fj_input_install_paste(peer, paste);
        }
        Ok(Self {
            id,
            peer,
            _sender: owner,
            mirror: InputMirror::default(),
            caret: None,
        })
    }

    #[cfg(target_os = "ios")]
    pub(super) fn paste_target(&self) -> *mut c_void {
        self.peer
    }

    pub fn sync(&mut self, app: &App) -> Result<(), String> {
        let previous = self.mirror.current.as_ref().map(|(id, _)| *id);
        let changed = self.mirror.refresh(app);
        #[cfg(target_os = "macos")]
        self._sender
            .geometry
            .replace(mac::Geometry::snapshot(app, &self.mirror));
        if changed {
            self.caret = None;
            let Some((id, state)) = &self.mirror.current else {
                // A null value resigns only our own input client.
                unsafe { fj_input_bind(self.peer, 0, std::ptr::null(), 0, 0, false, false) };
                return Ok(());
            };
            let (anchor, cursor) = state
                .selection
                .to_utf16(&state.text)
                .ok_or("Invalid text selection")?;
            let (from, to) = match &state.marked {
                Some(r) => {
                    let units = state.utf16_range(r.clone()).ok_or("Invalid marked range")?;
                    (units.start, units.end)
                }
                None => (usize::MAX, usize::MAX),
            };
            let value = Buffer {
                text: state.text.as_ptr(),
                len: state.text.len(),
                anchor,
                cursor,
                from,
                to,
            };
            // The native view makes its own copy before the call returns.
            unsafe {
                fj_input_bind(
                    self.peer,
                    self.mirror.session,
                    &value,
                    input::purpose(state.options.purpose),
                    state.options.effective_return_key(state.multiline) as i32,
                    state.options.allows_autocorrect(),
                    previous != Some(*id),
                );
            }
        }
        if self.mirror.current.is_some()
            && let Some(rect) = app.caret()
            && (cfg!(target_os = "macos") || self.caret != Some(rect))
        {
            unsafe { fj_input_caret(self.peer, rect.x, rect.y, rect.width, rect.height) };
            self.caret = Some(rect);
        }
        Ok(())
    }

    pub fn show(&self) -> Result<(), String> {
        unsafe { fj_input_show(self.peer) };
        Ok(())
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        // Synchronously unregister the callback before releasing the sender.
        unsafe { fj_input_drop(self.peer) };
    }
}

unsafe extern "C" fn changed(sender: *const c_void, session: i64, input: *const Buffer) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // The main-thread client clears the pointer before it is detached.
        let sender = unsafe { &*sender.cast::<Sender>() };
        let change = if let Some(b) = unsafe { input.as_ref() } {
            let text = if b.len == 0 {
                Some("")
            } else {
                // The NSData backing the buffer remains live throughout this call.
                std::str::from_utf8(unsafe { std::slice::from_raw_parts(b.text, b.len) }).ok()
            };
            let mark = (b.from != usize::MAX).then_some(b.from..b.to);
            Update::Edit(
                session,
                text.and_then(|s| {
                    TextEdit::buffer_from_utf16(s.to_owned(), b.anchor, b.cursor, mark)
                }),
            )
        } else {
            Update::Enter(session)
        };
        let _ = sender
            .events
            .send_event(HostEvent(Message::TextInput(sender.id, change)));
    }));
}

#[cfg(target_os = "ios")]
unsafe extern "C" fn paste(owner: *const c_void, session: i64, data: *const u8, len: usize) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // UIKit calls on the main thread with the keyboard still installed.
        let sender = unsafe { &*owner.cast::<Sender>() };
        let text = (!data.is_null()).then(|| {
            String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(data, len) }).into_owned()
        });
        let _ = sender.events.send_event(HostEvent(Message::TextInput(
            sender.id,
            Update::Paste(session, text),
        )));
    }));
}
