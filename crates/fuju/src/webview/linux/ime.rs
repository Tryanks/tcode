//! A composited view does not own the desktop input-method connection.
//! WebKit supplies its focus and cursor, the parent window supplies the edits.
use crate::{Addr, Rect};
use gtk::glib::{self, prelude::*, subclass::prelude::*, translate::ToGlibPtr};
use std::cell::{Cell, OnceCell, RefCell};
use webkit2gtk::{InputMethodContext, ffi};

glib::wrapper! {
    pub struct Context(ObjectSubclass<State>) @extends InputMethodContext;
}

#[derive(Default)]
pub struct State {
    active: Cell<bool>,
    caret: Cell<Rect>,
    cursor: Cell<u32>,
    text: RefCell<String>,
    changed: OnceCell<Addr<Option<Rect>>>,
}

#[glib::object_subclass]
impl ObjectSubclass for State {
    const NAME: &'static str = "FujuWebInputContext";
    type Type = Context;
    type ParentType = InputMethodContext;
}
impl ObjectImpl for State {}

impl Context {
    pub fn new(changed: Addr<Option<Rect>>) -> Self {
        let context: Self = glib::Object::new();
        let _ = context.imp().changed.set(changed);
        context.imp().caret.set(Rect::new(0., 0., 1., 16.));
        context
    }

    pub fn commit(&self, text: &str) {
        if !text.contains('\0') {
            self.emit_by_name::<()>("committed", &[&text]);
        }
        self.preedit("", None);
    }
    pub fn preedit(&self, text: &str, cursor: Option<usize>) {
        if text.contains('\0') {
            return;
        }
        let state = self.imp();
        let started = state.text.borrow().is_empty();
        if started && text.is_empty() {
            return;
        }
        let cursor = cursor.and_then(|n| text.get(..n)).unwrap_or(text);
        state.cursor.set(cursor.encode_utf16().count() as u32);
        *state.text.borrow_mut() = text.to_owned();
        if started {
            self.emit_by_name::<()>("preedit-started", &[]);
        }
        self.emit_by_name::<()>("preedit-changed", &[]);
        if text.is_empty() {
            self.emit_by_name::<()>("preedit-finished", &[]);
        }
    }
}

// SAFETY: GObject owns a State instance for every FujuWebInputContext.
// The vtable receives a borrowed pointer to that instance on the GTK thread.
unsafe impl IsSubclassable<State> for InputMethodContext {
    fn class_init(class: &mut glib::Class<Self>) {
        Self::parent_class_init::<State>(class);
        let class = class.as_mut();
        class.notify_focus_in = Some(focused);
        class.notify_focus_out = Some(blurred);
        class.notify_cursor_area = Some(area);
        class.get_preedit = Some(preedit);
        class.reset = Some(reset);
    }
}

type Instance = *mut ffi::WebKitInputMethodContext;
unsafe fn enter(instance: Instance, f: impl FnOnce(&State)) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: only our subclass's installed callbacks call enter.
        let this = unsafe { &*instance.cast::<<State as ObjectSubclass>::Instance>() };
        f(this.imp());
    }));
}
impl State {
    fn publish(&self) {
        if let Some(out) = self.changed.get() {
            let _ = out.send(self.active.get().then(|| self.caret.get()));
        }
    }
}
unsafe extern "C" fn focused(obj: Instance) {
    unsafe {
        enter(obj, |s| {
            s.active.set(true);
            s.publish()
        })
    }
}
unsafe extern "C" fn blurred(obj: Instance) {
    unsafe {
        enter(obj, |s| {
            s.active.set(false);
            s.publish()
        })
    }
}
unsafe extern "C" fn reset(obj: Instance) {
    unsafe { enter(obj, |s| s.obj().preedit("", None)) }
}
unsafe extern "C" fn area(obj: Instance, x: i32, y: i32, width: i32, height: i32) {
    unsafe {
        enter(obj, |s| {
            let rect = Rect::new(
                x as f32,
                y as f32,
                width.max(1) as f32,
                height.max(1) as f32,
            );
            if s.caret.replace(rect) != rect && s.active.get() {
                s.publish()
            }
        })
    }
}
unsafe extern "C" fn preedit(
    obj: Instance,
    text: *mut *mut std::ffi::c_char,
    underlines: *mut *mut glib::ffi::GList,
    cursor: *mut u32,
) {
    // SAFETY: WebKit supplies writable optional out pointers. It takes
    // ownership of the GLib-allocated UTF-8 string. Use its default underline.
    unsafe {
        enter(obj, |s| {
            if !text.is_null() {
                *text = s.text.borrow().as_str().to_glib_full();
            }
            if !underlines.is_null() {
                *underlines = std::ptr::null_mut();
            }
            if !cursor.is_null() {
                *cursor = s.cursor.get();
            }
        })
    }
}
