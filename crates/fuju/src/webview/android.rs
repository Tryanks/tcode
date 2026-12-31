//! Android system WebView. The Activity owns the Java UI thread while
//! Fuju runs on NativeActivity's app thread. Only queued commands and weak
//! event addresses cross this boundary.
use super::*;
use crate::native::android::{with_activity, with_context};
use jni::{
    JNIEnv, NativeMethod,
    objects::{GlobalRef, JByteArray, JClass, JString, JValue},
};
use std::sync::{
    LazyLock, Mutex,
    atomic::{AtomicI64, Ordering},
};
use winit::platform::android::activity::AndroidApp;

static NEXT: AtomicI64 = AtomicI64::new(1);
static ROUTES: LazyLock<Mutex<HashMap<i64, Listeners>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) struct Page {
    pub(super) peer: GlobalRef,
    id: i64,
    source: Source,
    bounds: Option<Bounds>,
}

impl Page {
    pub(super) fn open(
        activity: &AndroidApp,
        bounds: Bounds,
        req: &Request,
    ) -> Result<Self, String> {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let peer = with_activity(activity, "rs.fuju.FujuWebView", |env, host, class| {
            env.register_native_methods(
                &class,
                &[NativeMethod {
                    name: "deliver".into(),
                    sig: "(JLjava/lang/String;JLjava/lang/String;Ljava/lang/String;[B)V".into(),
                    fn_ptr: deliver as *const () as *mut _,
                }],
            )?;
            let script = env.new_string(&req.options.initialization_script)?;
            let agent = env.new_string(req.options.user_agent.as_deref().unwrap_or(""))?;
            let obj = env.new_object(
                &class,
                "(Landroid/app/Activity;JZLjava/lang/String;Ljava/lang/String;II)V",
                &[
                    JValue::Object(host),
                    JValue::Long(id),
                    JValue::Bool((!req.listeners.0.is_empty()).into()),
                    JValue::Object(&script),
                    JValue::Object(&agent),
                    JValue::Int(bounds.right.saturating_sub(bounds.left)),
                    JValue::Int(bounds.bottom.saturating_sub(bounds.top)),
                ],
            )?;
            env.new_global_ref(obj)
        })
        .ok_or("Include rs.fuju.FujuWebView and AndroidX WebKit in the app")?;
        let page = Self {
            id,
            peer,
            source: req.source.clone(),
            bounds: None,
        };
        ROUTES.lock().unwrap().insert(id, req.listeners.clone());
        page.load(&req.source)?;
        Ok(page)
    }
    fn post(&self, action: &str, request: u64, payload: &str) -> Result<(), String> {
        with_context(|env, _| {
            let name = env.new_string(action)?;
            let text = env.new_string(payload)?;
            env.call_method(
                &self.peer,
                "post",
                "(Ljava/lang/String;JLjava/lang/String;)V",
                &[
                    JValue::Object(&name),
                    JValue::Long(request as i64),
                    JValue::Object(&text),
                ],
            )?;
            Ok(())
        })
        .ok_or_else(|| format!("Failed to enqueue WebView command {action}"))
    }
    pub(super) fn pause(&mut self, paused: bool) -> Result<(), String> {
        if paused {
            self.show(None)?;
        }
        self.post(if paused { "pause" } else { "resume" }, 0, "")
    }
    fn load(&self, source: &Source) -> Result<(), String> {
        match source {
            Source::Url(url) => self.post("url", 0, url),
            Source::Html(html) => self.post("html", 0, html),
        }
    }
    pub(super) fn navigate(&mut self, source: &Source) -> Result<(), String> {
        if self.source != *source {
            self.load(source)?;
            self.source = source.clone();
        }
        Ok(())
    }
    pub(super) fn show(&mut self, bounds: Option<Bounds>) -> Result<(), String> {
        if bounds == self.bounds {
            return Ok(());
        }
        if let Some(b) = bounds {
            with_context(|env, _| {
                env.call_method(
                    &self.peer,
                    "place",
                    "(IIIIIIII)V",
                    &[
                        JValue::Int(b.left),
                        JValue::Int(b.top),
                        JValue::Int(b.right.saturating_sub(b.left)),
                        JValue::Int(b.bottom.saturating_sub(b.top)),
                        JValue::Int(b.viewport[0]),
                        JValue::Int(b.viewport[1]),
                        JValue::Int(b.viewport[2].saturating_sub(b.viewport[0])),
                        JValue::Int(b.viewport[3].saturating_sub(b.viewport[1])),
                    ],
                )?;
                Ok(())
            })
            .ok_or("Failed to place Android WebView")?;
        } else {
            self.post("hide", 0, "")?;
        }
        self.bounds = bounds;
        Ok(())
    }
    pub(super) fn command(&self, c: &Command, _: &Listeners) -> Result<(), String> {
        match c {
            Command::Back => self.post("back", 0, ""),
            Command::Forward => self.post("forward", 0, ""),
            Command::Reload => self.post("reload", 0, ""),
            Command::Stop => self.post("stop", 0, ""),
            Command::Focus(true) if self.bounds.is_some() => self.post("focus", 0, ""),
            Command::Focus(_) => self.post("blur", 0, ""),
            Command::Zoom(v) if v.is_finite() && *v > 0. => self.post("zoom", 0, &v.to_string()),
            Command::Zoom(_) => Err("Invalid page zoom".into()),
            Command::Run(s) => self.post("run", 0, s),
            Command::Message { target, text } => self.post("run", 0, &message(target, text)),
            Command::Evaluate(request, js) => self.post("evaluate", *request, &expression(js)),
            Command::Capture(request) => self.post("capture", *request, ""),
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        ROUTES.lock().unwrap().remove(&self.id);
        let _ = self.post("close", 0, "");
    }
}

extern "system" fn deliver(
    mut env: JNIEnv,
    _: JClass,
    id: i64,
    kind: JString,
    request: i64,
    url: JString,
    value: JString,
    data: JByteArray,
) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some(events) = ROUTES.lock().unwrap().get(&id).cloned() else {
            return;
        };
        let mut string = |v: &JString| -> String {
            if v.is_null() {
                String::new()
            } else {
                env.get_string(v).map(Into::into).unwrap_or_default()
            }
        };
        let kind = string(&kind);
        let value = string(&value);
        let request = request as u64;
        let event = match kind.as_str() {
            "started" => WebEvent::Started(value),
            "finished" => WebEvent::Finished(value),
            "title" => WebEvent::Title(value),
            "blocked" => WebEvent::Blocked(value),
            "message" => WebEvent::Message {
                url: string(&url),
                text: value,
            },
            "evaluated" => return evaluated(&events, request, &value),
            "evaluate-error" => WebEvent::Evaluated {
                request,
                result: Err(value),
            },
            "capture-error" => WebEvent::Captured {
                request,
                result: Err(value),
            },
            "captured" => WebEvent::Captured {
                request,
                result: env
                    .convert_byte_array(data)
                    .map(Into::into)
                    .map_err(|e| e.to_string()),
            },
            _ => WebEvent::Error(value),
        };
        events.emit(event);
    }));
}
