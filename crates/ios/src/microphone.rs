use std::{
    cell::RefCell,
    collections::HashMap,
    slice,
    sync::atomic::{AtomicU64, Ordering},
};
use tcode_client::speech::{Capture, Microphone, Opening, SpeechError};

pub(crate) struct IosMicrophone;

struct Open {
    opened: async_channel::Sender<Result<u32, SpeechError>>,
    audio: async_channel::Sender<Result<Vec<f32>, SpeechError>>,
}

thread_local! {
    static OPEN: RefCell<HashMap<u64, Open>> = RefCell::new(HashMap::new());
}
static NEXT_CAPTURE: AtomicU64 = AtomicU64::new(1);

unsafe extern "C" {
    fn tcode_ios_host_microphone_start(id: u64);
    fn tcode_ios_host_microphone_stop(id: u64);
}

struct Stream(u64);

impl Drop for Stream {
    fn drop(&mut self) {
        OPEN.with(|open| open.borrow_mut().remove(&self.0));
        // SAFETY: Swift ignores captures that already ended.
        unsafe { tcode_ios_host_microphone_stop(self.0) };
    }
}

impl Microphone for IosMicrophone {
    fn open(&self) -> Opening {
        let id = NEXT_CAPTURE.fetch_add(1, Ordering::Relaxed);
        let (opened, answered) = async_channel::bounded(1);
        let (audio, heard) = async_channel::unbounded();
        OPEN.with(|open| open.borrow_mut().insert(id, Open { opened, audio }));
        let stream = Stream(id);
        // SAFETY: called on the UIKit main thread; Swift answers there too.
        unsafe { tcode_ios_host_microphone_start(id) };
        Box::pin(async move {
            let sample_rate = answered
                .recv()
                .await
                .map_err(|_| SpeechError::Input("the microphone did not open".into()))??;
            Ok(Capture {
                sample_rate,
                audio: heard,
                stream: Box::new(stream),
            })
        })
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_microphone_opened(id: u64, sample_rate: f64) {
    OPEN.with(|open| {
        if let Some(open) = open.borrow().get(&id) {
            let _ = open.opened.try_send(Ok(sample_rate as u32));
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_microphone_heard(id: u64, samples: *const f32, length: usize) {
    if samples.is_null() {
        return;
    }
    // SAFETY: Swift keeps its samples alive for this synchronous call.
    let samples = unsafe { slice::from_raw_parts(samples, length) }.to_vec();
    OPEN.with(|open| {
        if let Some(open) = open.borrow().get(&id) {
            let _ = open.audio.try_send(Ok(samples));
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_microphone_ended(id: u64, denied: u8, bytes: *const u8, length: usize) {
    let error = if denied != 0 {
        SpeechError::PermissionDenied
    } else if bytes.is_null() {
        SpeechError::NoInputDevice
    } else {
        // SAFETY: Swift keeps its UTF-8 buffer alive for this synchronous call.
        let message = unsafe { slice::from_raw_parts(bytes, length) };
        SpeechError::Input(String::from_utf8_lossy(message).into_owned())
    };
    if let Some(open) = OPEN.with(|open| open.borrow_mut().remove(&id)) {
        let _ = open.opened.try_send(Err(error));
    }
}
