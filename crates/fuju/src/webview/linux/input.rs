//! Input for an offscreen GTK widget. Copy values during dispatch and only
//! enter GTK once the node tree and its event handlers have been released.
use crate::{Button, Cx, Event, Modifiers, Size};
use gtk::{
    gdk,
    glib::translate::{IntoGlib, ToGlibPtr, from_glib_full},
    prelude::*,
};
use std::cell::Cell;
use webkit2gtk::{WebView, WebViewExt};

pub(super) struct Input {
    event: Event,
    modifiers: Modifiers,
    clicks: u8,
}
impl Input {
    pub fn new(event: &Event, cx: &mut Cx) -> Option<Self> {
        let info = cx.event_info()?;
        match event {
            Event::PointerDown { .. } => cx.capture_pointer(),
            Event::PointerUp { .. }
            | Event::PointerMove(_)
            | Event::PointerCancel
            | Event::Hover(false)
            | Event::Scroll { .. }
            | Event::Focus(_)
            | Event::Key { .. }
            | Event::Preedit { .. }
            | Event::Text(_)
            | Event::Paste(_)
            | Event::Copy
            | Event::Cut => (),
            _ => return None,
        }
        Some(Self {
            event: event.clone(),
            modifiers: info.modifiers,
            clicks: info.clicks,
        })
    }
    pub fn is_down(&self) -> bool {
        matches!(self.event, Event::PointerDown { .. })
    }
    pub fn is_keyboard(&self) -> bool {
        matches!(
            self.event,
            Event::Key { .. }
                | Event::Preedit { .. }
                | Event::Text(_)
                | Event::Paste(_)
                | Event::Copy
                | Event::Cut
        )
    }
    pub fn send(self, page: &WebView, size: Size, buttons: &Cell<u32>, ime: &super::ime::Context) {
        use gdk::EventType as Kind;
        let Some(window) = page.window() else { return };
        let display = window.display();
        let seat = display.default_seat();
        let time = (gtk::glib::monotonic_time() / 1000) as u32;
        let sx = f64::from(page.allocated_width()) / f64::from(size.width).max(1.);
        let sy = f64::from(page.allocated_height()) / f64::from(size.height).max(1.);
        let start = |kind: Kind, keyboard: bool| {
            // SAFETY: gdk_event_new transfers one owned event. It starts with
            // a null window. The corresponding event_free releases our ref.
            let mut ev: gdk::Event =
                unsafe { from_glib_full(gdk::ffi::gdk_event_new(kind.into_glib())) };
            ev.as_mut().window = window.to_glib_full();
            ev.as_mut().send_event = 1;
            if let Some(seat) = &seat {
                let device = if keyboard {
                    seat.keyboard()
                } else {
                    seat.pointer()
                };
                ev.set_device(device.as_ref());
            }
            ev
        };
        let state = mask(self.modifiers) | buttons.get();
        let event = match self.event {
            Event::PointerDown {
                position,
                button,
                modifiers,
            }
            | Event::PointerUp {
                position,
                button,
                modifiers,
            } => {
                let down = matches!(self.event, Event::PointerDown { .. });
                let b = match button {
                    Button::Primary => 1,
                    Button::Secondary => 3,
                    Button::Middle => 2,
                    Button::Other(n) => u32::from(n),
                };
                let press = |kind| {
                    let mut ev = start(kind, false);
                    let ptr = ev.downcast_mut::<gdk::EventButton>().unwrap().as_mut();
                    ptr.time = time;
                    ptr.state = mask(modifiers) | buttons.get();
                    ptr.x = f64::from(position.x) * sx;
                    ptr.y = f64::from(position.y) * sy;
                    ptr.button = b;
                    ev
                };
                let mut ev = press(if down {
                    Kind::ButtonPress
                } else {
                    Kind::ButtonRelease
                });
                if down && self.clicks >= 2 {
                    page.event(&ev);
                    ev = press(if self.clicks == 2 {
                        Kind::DoubleButtonPress
                    } else {
                        Kind::TripleButtonPress
                    });
                }
                if (1..=5).contains(&b) {
                    let flag = 1 << (b + 7);
                    buttons.set(if down {
                        buttons.get() | flag
                    } else {
                        buttons.get() & !flag
                    });
                }
                ev
            }
            Event::PointerMove(p) => {
                let mut ev = start(Kind::MotionNotify, false);
                let ptr = ev.downcast_mut::<gdk::EventMotion>().unwrap().as_mut();
                ptr.time = time;
                ptr.x = f64::from(p.x) * sx;
                ptr.y = f64::from(p.y) * sy;
                ptr.state = state;
                ev
            }
            Event::Hover(false) | Event::PointerCancel => {
                if self.event == Event::PointerCancel {
                    buttons.set(0);
                }
                let mut ev = start(Kind::LeaveNotify, false);
                let ptr = ev.downcast_mut::<gdk::EventCrossing>().unwrap().as_mut();
                ptr.time = time;
                ptr.state = state;
                ev
            }
            Event::Scroll { position, delta } => {
                let mut ev = start(Kind::Scroll, false);
                let ptr = ev.downcast_mut::<gdk::EventScroll>().unwrap().as_mut();
                ptr.time = time;
                ptr.x = f64::from(position.x) * sx;
                ptr.y = f64::from(position.y) * sy;
                ptr.direction = gdk::ffi::GDK_SCROLL_SMOOTH;
                ptr.delta_x = f64::from(delta.x) * sx / 40.;
                ptr.delta_y = f64::from(delta.y) * sy / 40.;
                ptr.state = state;
                ev
            }
            Event::Focus(focus) => {
                if focus {
                    page.grab_focus()
                } else {
                    buttons.set(0);
                }
                let mut ev = start(Kind::FocusChange, true);
                ev.downcast_mut::<gdk::EventFocus>().unwrap().as_mut().in_ = focus.into();
                ev
            }
            Event::Key {
                key,
                modifiers,
                down,
                ..
            } => {
                let mut ev = start(
                    if down {
                        Kind::KeyPress
                    } else {
                        Kind::KeyRelease
                    },
                    true,
                );
                let ptr = ev.downcast_mut::<gdk::EventKey>().unwrap().as_mut();
                ptr.time = time;
                ptr.state = mask(modifiers) | buttons.get();
                ptr.keyval = keyval(&key);
                if let Some(map) = gdk::Keymap::for_display(&display)
                    && let Some(k) = map.entries_for_keyval(ptr.keyval).first()
                {
                    ptr.hardware_keycode = k.keycode() as u16;
                    ptr.group = k.group() as u8;
                }
                ev
            }
            Event::Preedit { text, selection } => {
                return ime.preedit(&text, selection.map(|s| s.end));
            }
            Event::Text(text) => return ime.commit(&text),
            Event::Paste(text) => {
                if !text.contains('\0') {
                    page.execute_editing_command_with_argument("InsertText", &text);
                }
                return;
            }
            Event::Copy => return page.execute_editing_command("Copy"),
            Event::Cut => return page.execute_editing_command("Cut"),
            _ => return,
        };
        page.event(&event);
    }
}
fn mask(m: Modifiers) -> u32 {
    use gdk::ModifierType as Flags;
    let mut state = Flags::empty();
    if m.shift {
        state |= Flags::SHIFT_MASK;
    }
    if m.ctrl {
        state |= Flags::CONTROL_MASK;
    }
    if m.alt {
        state |= Flags::MOD1_MASK;
    }
    if m.meta {
        state |= Flags::SUPER_MASK;
    }
    state.bits()
}
fn keyval(name: &str) -> u32 {
    use gdk::keys::Key;
    if let Some(c) = name.chars().next()
        && name.len() == c.len_utf8()
    {
        return *Key::from_unicode(c);
    }
    if name.contains('\0') {
        return 0;
    }
    *Key::from_name(match name {
        "Enter" => "Return",
        "Backspace" => "BackSpace",
        "Space" => "space",
        "PageUp" => "Page_Up",
        "PageDown" => "Page_Down",
        "Shift" => "Shift_L",
        "Control" => "Control_L",
        "Alt" => "Alt_L",
        "Super" => "Super_L",
        "CapsLock" => "Caps_Lock",
        _ => name.strip_prefix("Arrow").unwrap_or(name),
    })
}
