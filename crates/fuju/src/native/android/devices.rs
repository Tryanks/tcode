use crate::{native::Clipboard, *};
use android_activity::{
    AndroidApp, InputStatus,
    input::{
        Axis, InputEvent, KeyAction, KeyEvent, KeyMapChar, Keycode, MetaState, MotionAction,
        MotionEvent, ToolType,
    },
};

#[derive(Default)]
pub(in crate::native) struct Devices {
    buttons: u32,
    accent: Option<char>,
    modifiers: Modifiers,
}

fn modifiers(meta: MetaState) -> Modifiers {
    Modifiers {
        ctrl: meta.ctrl_on(),
        shift: meta.shift_on(),
        alt: meta.alt_on(),
        meta: meta.meta_on(),
    }
}

impl Devices {
    pub(in crate::native) fn drain(
        &mut self,
        activity: &AndroidApp,
        app: &mut App,
        clipboard: &mut Clipboard,
    ) -> Result<(), String> {
        let mut events = activity
            .input_events_iter()
            .map_err(|error| error.to_string())?;
        while events.next(|event| {
            let handled = match event {
                InputEvent::MotionEvent(motion) => self.motion(app, motion),
                InputEvent::KeyEvent(key) => self.key(activity, app, clipboard, key),
                _ => false,
            };
            if handled {
                InputStatus::Handled
            } else {
                InputStatus::Unhandled
            }
        }) {}
        Ok(())
    }
    fn motion(&mut self, app: &mut App, motion: &MotionEvent<'_>) -> bool {
        use MotionAction::*;
        let action = motion.action();
        let scale = app.scale();
        let modifiers = modifiers(motion.meta_state());
        let mut handled = false;
        for p in motion.pointers() {
            let position = Point::new(p.x() / scale, p.y() / scale);
            let kind = match p.tool_type() {
                ToolType::Mouse => PointerKind::Mouse,
                ToolType::Stylus | ToolType::Eraser => PointerKind::Pen,
                _ => PointerKind::Touch,
            };
            match action {
                Scroll => {
                    let delta = Point::new(
                        -p.axis_value(Axis::Hscroll) * 32.,
                        -p.axis_value(Axis::Vscroll) * 32.,
                    );
                    return app.wheel(position, delta, modifiers, WheelInput::Notch);
                }
                HoverMove | HoverEnter => {
                    return app.pointer_event(kind, 0, Event::PointerMove(position));
                }
                HoverExit => return app.pointer_event(kind, 0, Event::PointerLeave),
                _ => {}
            }
            if kind == PointerKind::Mouse {
                match action {
                    Move => {
                        app.event(Event::PointerMove(position));
                    }
                    Cancel => {
                        self.buttons = 0;
                        app.event(Event::PointerCancel);
                    }
                    ButtonPress | ButtonRelease | Down | Up => {
                        let buttons = motion.button_state().0;
                        let changed = buttons ^ self.buttons;
                        self.buttons = buttons;
                        for (i, button) in [
                            Button::Primary,
                            Button::Secondary,
                            Button::Middle,
                            Button::Other(4),
                            Button::Other(5),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let bit = 1 << i;
                            if changed & bit != 0 {
                                app.event(if buttons & bit != 0 {
                                    Event::PointerDown {
                                        position,
                                        button,
                                        modifiers,
                                    }
                                } else {
                                    Event::PointerUp {
                                        position,
                                        button,
                                        modifiers,
                                    }
                                });
                            }
                        }
                    }
                    _ => return false,
                }
                return true;
            }
            let phase = match action {
                Down | PointerDown if p.pointer_index() == motion.pointer_index() => Touch::Start,
                Up | PointerUp if p.pointer_index() == motion.pointer_index() => Touch::End,
                Move => Touch::Move,
                Cancel => Touch::Cancel,
                _ => continue,
            };
            app.contact(
                p.pointer_id() as u64,
                kind,
                phase,
                position,
                std::time::Instant::now(),
            );
            handled = true;
        }
        handled
    }

    fn key(
        &mut self,
        activity: &AndroidApp,
        app: &mut App,
        clipboard: &mut Clipboard,
        event: &KeyEvent<'_>,
    ) -> bool {
        use Keycode::*;
        let down = match event.action() {
            KeyAction::Down => true,
            KeyAction::Up => false,
            _ => return false,
        };
        let code = event.key_code();
        if code == Back {
            return if down {
                app.can_go_back()
            } else {
                app.go_back()
            };
        }
        let mods = modifiers(event.meta_state());
        if mods != self.modifiers {
            self.modifiers = mods;
            app.event(Event::ModifiersChanged(mods));
        }
        let named = match code {
            Enter | NumpadEnter | DpadCenter => "Enter",
            Tab => "Tab",
            Del => "Backspace",
            ForwardDel => "Delete",
            Escape => "Escape",
            DpadLeft => "ArrowLeft",
            DpadRight => "ArrowRight",
            DpadUp => "ArrowUp",
            DpadDown => "ArrowDown",
            PageUp => "PageUp",
            PageDown => "PageDown",
            MoveHome => "Home",
            MoveEnd => "End",
            Insert => "Insert",
            ShiftLeft | ShiftRight => "Shift",
            AltLeft | AltRight => "Alt",
            CtrlLeft | CtrlRight => "Control",
            MetaLeft | MetaRight => "Meta",
            CapsLock => "CapsLock",
            VolumeUp | VolumeDown | VolumeMute | Power | Home => return false,
            _ => "",
        };
        if !named.is_empty() {
            let mut key = KeyInput::press(named, mods);
            key.down = down;
            key.repeat = event.repeat_count() > 0;
            key.code = match code {
                ShiftLeft | ShiftRight | AltLeft | AltRight | MetaLeft | MetaRight
                | NumpadEnter => format!("{code:?}"),
                CtrlLeft => "ControlLeft".into(),
                CtrlRight => "ControlRight".into(),
                _ => named.into(),
            };
            return clipboard.dispatch_key(app, key);
        }
        let Ok(map) = activity.device_key_character_map(event.device_id()) else {
            return false;
        };
        let unmodified = match map.get(code, MetaState(0)) {
            Ok(KeyMapChar::Unicode(ch)) => Some(ch.to_string()),
            _ => None,
        };
        let (key, text) = match map.get(code, event.meta_state()) {
            Ok(KeyMapChar::CombiningAccent(accent)) => {
                if down {
                    self.accent = Some(accent);
                }
                return true;
            }
            Ok(KeyMapChar::Unicode(ch)) if !ch.is_control() => {
                let mut value = ch.to_string();
                if down && let Some(accent) = self.accent.take() {
                    value = match map.get_dead_char(accent, ch) {
                        Ok(Some(combined)) => combined.to_string(),
                        _ => format!("{accent}{ch}"),
                    };
                }
                (value.clone(), Some(value))
            }
            _ => {
                if let Some(key) = &unmodified {
                    (key.clone(), None)
                } else if (u32::from(F1)..=u32::from(F12)).contains(&u32::from(code)) {
                    (format!("{code:?}"), None)
                } else {
                    return false;
                }
            }
        };
        let physical = match u32::from(code) {
            n if (u32::from(A)..=u32::from(Z)).contains(&n) => format!("Key{code:?}"),
            n if (u32::from(Keycode0)..=u32::from(Keycode9)).contains(&n) => {
                format!("Digit{}", n - u32::from(Keycode0))
            }
            _ => format!("{code:?}"),
        };
        clipboard.dispatch_key(
            app,
            KeyInput {
                key,
                text,
                down,
                code: physical,
                modifiers: mods,
                unmodified,
                ime_action: None,
                repeat: event.repeat_count() > 0,
            },
        )
    }
}
