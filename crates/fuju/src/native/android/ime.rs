use super::{with_activity, with_context};
use crate::native::{
    input::{InputMirror, Update},
    *,
};
use android_activity::AndroidApp;
use jni::{
    JNIEnv, NativeMethod,
    objects::{GlobalRef, JClass, JString, JValue},
};
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicI64, Ordering},
    },
};

static NEXT: AtomicI64 = AtomicI64::new(1);
static ROUTES: LazyLock<Mutex<HashMap<i64, Events>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(in crate::native) struct Keyboard {
    id: i64,
    peer: GlobalRef,
    pub(in crate::native) mirror: InputMirror,
    caret: Option<Rect>,
    handles_back: bool,
    fullscreen: bool,
}

impl Keyboard {
    pub fn new(activity: &AndroidApp, events: Events) -> Option<Self> {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let peer = with_activity(activity, "rs.fuju.FujuInput", |env, host, class| {
            env.register_native_methods(
                &class,
                &[NativeMethod {
                    name: "deliver".into(),
                    sig: "(JJILjava/lang/String;IIII)V".into(),
                    fn_ptr: deliver as *const () as *mut _,
                }],
            )?;
            let obj = env.new_object(
                &class,
                "(Landroid/app/Activity;J)V",
                &[JValue::Object(host), JValue::Long(id)],
            )?;
            env.new_global_ref(obj)
        })?;
        ROUTES.lock().unwrap().insert(id, events);
        Some(Self {
            id,
            peer,
            mirror: InputMirror::default(),
            caret: None,
            handles_back: false,
            fullscreen: false,
        })
    }

    pub fn sync(&mut self, app: &App) -> Result<(), String> {
        let fullscreen = app.window_info().fullscreen;
        if self.fullscreen != fullscreen {
            self.toggle("fullscreen", fullscreen)?;
            self.fullscreen = fullscreen;
        }
        let handles_back = app.can_go_back();
        if self.handles_back != handles_back {
            self.toggle("back", handles_back)?;
            self.handles_back = handles_back;
        }
        let last = self.mirror.current.as_ref().map(|(id, _)| *id);
        if self.mirror.refresh(app) {
            self.caret = None;
            self.reset(last)?;
        }
        let s = app.scale();
        let caret = self
            .mirror
            .current
            .as_ref()
            .and_then(|_| app.caret())
            .map(|r| Rect::new(r.x * s, r.y * s, r.width * s, r.height * s));
        if let Some(r) = caret
            && self.caret != caret
        {
            with_context(|env, _| {
                env.call_method(
                    &self.peer,
                    "caret",
                    "(FFF)V",
                    &[
                        JValue::Float(r.x),
                        JValue::Float(r.y),
                        JValue::Float(r.height),
                    ],
                )?;
                Ok(())
            })
            .ok_or("Failed to position the Android input method")?;
        }
        self.caret = caret;
        Ok(())
    }

    fn reset(&self, last: Option<NodeId>) -> Result<(), String> {
        let Some((id, state)) = &self.mirror.current else {
            return self.command("blur");
        };
        let (a, b) = state
            .selection
            .to_utf16(&state.text)
            .ok_or("Invalid text selection")?;
        let (c, d) = match &state.marked {
            Some(r) => {
                let units = state.utf16_range(r.clone()).ok_or("Invalid marked range")?;
                (units.start as i32, units.end as i32)
            }
            None => (-1, -1),
        };
        let purpose = input::purpose(state.options.purpose);
        with_context(|env, _| {
            let text = env.new_string(&state.text)?;
            env.call_method(
                &self.peer,
                "bind",
                "(JLjava/lang/String;IIIIIIZZZ)V",
                &[
                    JValue::Long(self.mirror.session),
                    JValue::Object(&text),
                    JValue::Int(a as i32),
                    JValue::Int(b as i32),
                    JValue::Int(c),
                    JValue::Int(d),
                    JValue::Int(purpose),
                    JValue::Int(state.options.effective_return_key(state.multiline) as i32),
                    JValue::Bool(state.options.allows_autocorrect().into()),
                    JValue::Bool(state.multiline.into()),
                    JValue::Bool((last != Some(*id)).into()),
                ],
            )?;
            Ok(())
        })
        .ok_or("Failed to publish text to the Android input method".into())
    }

    pub fn show(&self) -> Result<(), String> {
        self.command("show")
    }
    fn toggle(&self, method: &str, enabled: bool) -> Result<(), String> {
        with_context(|env, _| {
            env.call_method(&self.peer, method, "(Z)V", &[JValue::Bool(enabled.into())])?;
            Ok(())
        })
        .ok_or_else(|| format!("Failed to update Android {method}"))
    }
    fn command(&self, method: &str) -> Result<(), String> {
        with_context(|env, _| {
            env.call_method(&self.peer, method, "()V", &[])?;
            Ok(())
        })
        .ok_or_else(|| format!("Failed to {method} the Android input method"))
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        ROUTES.lock().unwrap().remove(&self.id);
        let _ = self.command("close");
    }
}

extern "system" fn deliver(
    mut env: JNIEnv,
    _: JClass,
    id: i64,
    session: i64,
    kind: i32,
    value: JString,
    a: i32,
    b: i32,
    c: i32,
    d: i32,
) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some(events) = ROUTES.lock().unwrap().get(&id).cloned() else {
            return;
        };
        let update = match kind {
            0 => {
                let edit = env.get_string(&value).ok().and_then(|s| {
                    let marked = if (c, d) == (-1, -1) {
                        None
                    } else {
                        Some(c as usize..d as usize)
                    };
                    TextEdit::buffer_from_utf16(s.into(), a as usize, b as usize, marked)
                });
                Update::Edit(session, edit)
            }
            1 => Update::Enter(session),
            2 => Update::Insets([a, b, c, d]),
            5 => Update::SafeArea([a, b, c, d]),
            3 => Update::Paste(
                session,
                if value.is_null() {
                    None
                } else {
                    env.get_string(&value).ok().map(Into::into)
                },
            ),
            6 => {
                events.post(Message::RefreshRate(f32::from_bits(a as u32)));
                return;
            }
            4 => {
                events.post(Message::Back);
                return;
            }
            _ => return,
        };
        events.post(Message::Input(update));
    }));
}
