use serde_json::json;
use std::io;
use tcode_client::speech::SpeechError;

fn error(reason: SpeechError) -> io::Result<()> {
    let code = match reason {
        SpeechError::PermissionDenied => "permission_denied",
        SpeechError::NoInputDevice => "no_input_device",
        SpeechError::Unsupported => "unsupported",
        SpeechError::Input(_) => "input",
        SpeechError::Recognizer(_) => "recognizer",
    };
    crate::print_json(&json!({"type":"error","code":code,"message":reason.to_string()}))
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn dictate(_: &str) -> io::Result<()> {
    error(SpeechError::Unsupported)
}

#[cfg(any(target_os = "macos", windows))]
pub fn dictate(locale: &str) -> io::Result<()> {
    use std::{
        task::{Context, Waker},
        time::{Duration, Instant},
    };
    use tcode_client::speech::{SpeechEvent, SpeechRecognizer, SystemRecognizer};
    #[cfg(windows)]
    let _runtime = match platform::Runtime::start() {
        Ok(runtime) => runtime,
        Err(reason) => return error(reason),
    };
    let recognizer = SystemRecognizer::new(locale);
    let (sender, events) = async_channel::unbounded();
    let mut session = match recognizer.start(locale, sender) {
        Ok(session) => session,
        Err(reason) => return error(reason),
    };
    let (sender, controls) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("dictation-control".into())
        .spawn(move || {
            let mut line = String::new();
            loop {
                line.clear();
                let Ok(size) = io::stdin().read_line(&mut line) else {
                    break;
                };
                let cancel = line.trim() == "cancel";
                if sender.send(cancel).is_err() || size == 0 || cancel {
                    break;
                }
            }
        })?;
    let mut deadline = None;
    let mut context = Context::from_waker(Waker::noop());
    loop {
        while let Ok(cancel) = controls.try_recv() {
            if cancel {
                return crate::print_json(&json!({"type":"finished"}));
            }
            if deadline.is_none() {
                session.finish();
                deadline = Some(Instant::now() + Duration::from_secs(10));
            }
        }
        let _ = session.poll(&mut context);
        while let Ok(event) = events.try_recv() {
            let message = match event {
                SpeechEvent::Ready => json!({"type":"ready"}),
                SpeechEvent::Level(level) => json!({"type":"level","value":level}),
                SpeechEvent::Hypothesis(text) => json!({"type":"hypothesis","text":text}),
                SpeechEvent::Phrase(text) => json!({"type":"phrase","text":text}),
                SpeechEvent::Finished => return crate::print_json(&json!({"type":"finished"})),
                SpeechEvent::PermissionDenied => return error(SpeechError::PermissionDenied),
                SpeechEvent::Unsupported => return error(SpeechError::Unsupported),
                SpeechEvent::Error(reason) => return error(reason),
            };
            crate::print_json(&message)?;
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return error(SpeechError::Recognizer(
                "Timed out finishing dictation".into(),
            ));
        }
        platform::tick();
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::{
        ffi::c_void,
        time::{Duration, Instant},
    };

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: *const c_void;
        fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after_source: u8) -> i32;
    }

    pub(super) fn tick() {
        let interval = Duration::from_millis(16);
        let start = Instant::now();
        // SAFETY: the system mode is static; the recording process pumps its main thread's run loop.
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, interval.as_secs_f64(), 0) };
        std::thread::sleep(interval.saturating_sub(start.elapsed()));
    }
}

#[cfg(windows)]
mod platform {
    #[link(name = "runtimeobject")]
    unsafe extern "system" {
        fn RoInitialize(kind: u32) -> i32;
        fn RoUninitialize();
    }

    pub(super) struct Runtime;

    impl Runtime {
        pub(super) fn start() -> Result<Self, super::SpeechError> {
            // SAFETY: this dedicated helper initializes WinRT on its main thread before using speech.
            let status = unsafe { RoInitialize(1) };
            if status < 0 {
                Err(super::SpeechError::Recognizer(format!(
                    "WinRT initialization failed ({status:#x})"
                )))
            } else {
                Ok(Self)
            }
        }
    }
    impl Drop for Runtime {
        fn drop(&mut self) {
            // SAFETY: one uninitialization on the same thread balances successful initialization.
            unsafe { RoUninitialize() };
        }
    }

    pub(super) fn tick() {
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
}
