// Copyright 2024 - 2026 Longbridge <https://longbridge.com>
// Licensed under Apache-2.0; see LICENSE-APACHE.
// Modified for Tcode client sessions and native capture.

//! Windows offline dictation backed by Win32 SAPI 5.4 (`SpInprocRecognizer`).
//!
//! WinRT `Windows.Media.SpeechRecognition` dictation depends on Microsoft's
//! legacy online speech endpoint, which has been deprecated (HTTP 503) and can
//! cause `StopAsync()` to hang indefinitely. SAPI 5.4 runs fully offline using
//! the desktop speech recognizer installed with Windows.

use async_channel::Sender;
use std::{
    ffi::c_void,
    future::Future,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, E_ACCESSDENIED, HANDLE, RPC_E_CHANGED_MODE, WAIT_FAILED, WAIT_TIMEOUT,
        },
        Globalization::{LOCALE_ALLOW_NEUTRAL_NAMES, LocaleNameToLCID},
        Media::Speech::{
            ISpEventSource, ISpObjectToken, ISpObjectTokenCategory, ISpPhrase, ISpRecoContext,
            ISpRecoGrammar, ISpRecognizer, SPCAT_AUDIOIN, SPCAT_RECOGNIZERS, SPEI_END_SR_STREAM,
            SPEI_FALSE_RECOGNITION, SPEI_HYPOTHESIS, SPEI_RECOGNITION, SPEI_RESERVED1,
            SPEI_RESERVED2, SPET_LPARAM_IS_OBJECT, SPET_LPARAM_IS_POINTER, SPET_LPARAM_IS_STRING,
            SPET_LPARAM_IS_TOKEN, SPEVENT, SPEVENTENUM, SPEVENTLPARAMTYPE, SPLO_STATIC,
            SPPR_ALL_ELEMENTS, SPRS_ACTIVE, SPRS_INACTIVE, SPRST_ACTIVE, SPRST_INACTIVE,
            SPRST_INACTIVE_WITH_PURGE, SpInprocRecognizer, SpObjectToken, SpObjectTokenCategory,
        },
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED,
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
            },
            Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects},
        },
    },
    core::{HRESULT, HSTRING, IUnknown, Interface, PCWSTR, PWSTR, w},
};

use super::{SpeechError, SpeechEvent, SpeechRecognizer, SpeechSession};
type SpeechSink = Sender<SpeechEvent>;

const SPERR_DEVICE_BUSY: HRESULT = HRESULT(0x80045006_u32 as i32);
const SPERR_NO_DRIVER: HRESULT = HRESULT(0x80045009_u32 as i32);
const SPERR_NOT_FOUND: HRESULT = HRESULT(0x8004503A_u32 as i32);
const FINISH_TIMEOUT: Duration = Duration::from_secs(2);

const STATE_RUNNING: u8 = 0;
const STATE_FINISH: u8 = 1;
const STATE_CANCEL: u8 = 2;

const fn spfei(event: SPEVENTENUM) -> u64 {
    let flag_check = (1u64 << SPEI_RESERVED1.0 as u32) | (1u64 << SPEI_RESERVED2.0 as u32);
    (1u64 << event.0 as u32) | flag_check
}

pub struct SystemRecognizer {
    token_id: Option<String>,
    separator: &'static str,
}

impl SystemRecognizer {
    pub fn new(locale: &str) -> Self {
        let token_id = find_recognizer_token(locale)
            .inspect_err(|error| log::warn!("speech: no SAPI 5.4 recognizer for {locale}: {error:#}"))
            .ok()
            .flatten();
        let separator = phrase_separator(locale);
        Self {
            token_id,
            separator,
        }
    }
}

impl SpeechRecognizer for SystemRecognizer {
    fn is_available(&self, _: &str) -> bool {
        self.token_id.is_some()
    }

    fn start(&self, _: &str, sink: SpeechSink) -> Result<Box<dyn SpeechSession>, SpeechError> {
        let Some(token_id) = self.token_id.clone() else {
            return Err(SpeechError::Unsupported);
        };
        let levels = microphone_levels(sink.clone())?;
        let session = start_session(token_id, self.separator, AudioSource::DefaultMic, sink, Some(levels))?;
        Ok(Box::new(session))
    }
}

enum AudioSource {
    DefaultMic,
    #[cfg(test)]
    WavFile(std::path::PathBuf),
}

struct Control {
    state: AtomicU8,
    event: HANDLE,
}

// SAFETY: Win32 event HANDLEs are safe to share and signal across threads;
// `Control` owns the handle and closes it only once in `Drop`.
unsafe impl Send for Control {}
unsafe impl Sync for Control {}

impl Control {
    fn new() -> Result<Self, SpeechError> {
        // SAFETY: creating an unnamed auto-reset Win32 event with default security attributes.
        let event = unsafe { CreateEventW(None, false, false, None) }.map_err(speech_error)?;
        Ok(Self {
            state: AtomicU8::new(STATE_RUNNING),
            event,
        })
    }

    fn state(&self) -> u8 {
        self.state.load(Ordering::Acquire)
    }

    fn signal(&self, next: u8) {
        let mut current = self.state.load(Ordering::Relaxed);
        loop {
            // Cancel takes precedence over Finish; never downgrade Cancel to Finish.
            if current == STATE_CANCEL || current == next {
                break;
            }
            match self.state.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(observed) => current = observed,
            }
        }
        // SAFETY: `self.event` is a valid Win32 event handle owned by `self`.
        unsafe {
            _ = SetEvent(self.event);
        }
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        // SAFETY: `self.event` is owned exclusively by `Control` and dropped once.
        unsafe {
            _ = CloseHandle(self.event);
        }
    }
}

struct Session {
    control: Arc<Control>,
    levels: Option<cpal::Stream>,
    done: Pin<Box<dyn Future<Output = ()>>>,
}

impl SpeechSession for Session {
    fn finish(&mut self) {
        self.levels = None;
        self.control.signal(STATE_FINISH);
    }

    fn poll(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        self.done.as_mut().poll(cx)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.levels = None;
        self.control.signal(STATE_CANCEL);
    }
}

fn start_session(
    token_id: String,
    separator: &'static str,
    source: AudioSource,
    sink: SpeechSink,
    levels: Option<cpal::Stream>,
) -> Result<Session, SpeechError> {
    let control = Arc::new(Control::new()?);
    let worker_control = Arc::clone(&control);
    let (done_tx, done_rx) = async_channel::bounded::<()>(1);

    std::thread::Builder::new()
        .name("tcode-speech-sapi".into())
        .spawn(move || {
            let _done_guard = done_tx;
            if let Err(error) =
                run_sapi_session(&token_id, separator, source, &worker_control, &sink)
            {
                if worker_control.state() != STATE_CANCEL {
                    _ = sink.try_send(SpeechEvent::Error(error));
                }
            }
        })
        .map_err(|error| SpeechError::Recognizer(format!("failed to start speech thread: {error}")))?;

    let done = Box::pin(async move {
        _ = done_rx.recv().await;
    });

    Ok(Session {
        control,
        levels,
        done,
    })
}

struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    fn init(mode: COINIT) -> windows::core::Result<Self> {
        // SAFETY: standard COM thread initialization.
        let hr = unsafe { CoInitializeEx(None, mode) };
        if hr.is_ok() {
            Ok(Self {
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self {
                should_uninit: false,
            })
        } else {
            Err(hr.into())
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: paired with a successful `CoInitializeEx` on the same thread.
            unsafe { CoUninitialize() };
        }
    }
}

/// Owned wrapper around a `SPEVENT` that releases any COM object or CoTaskMem
/// buffer stored in `lParam` when dropped (equivalent to SAPI's `SpClearEvent`).
struct SpEventGuard(SPEVENT);

impl SpEventGuard {
    fn event_id(&self) -> SPEVENTENUM {
        SPEVENTENUM(self.0._bitfield & 0xFFFF)
    }

    fn lparam_type(&self) -> SPEVENTLPARAMTYPE {
        SPEVENTLPARAMTYPE((self.0._bitfield >> 16) & 0xFFFF)
    }

    fn reco_result_text(&self) -> Option<String> {
        if self.lparam_type() != SPET_LPARAM_IS_OBJECT || self.0.lParam.0 == 0 {
            return None;
        }
        // SAFETY: `lParam` holds a valid `ISpRecoResult` (which inherits `ISpPhrase`)
        // for the lifetime of `self`. Borrow without taking ownership so `Drop`
        // performs the single `Release`.
        unsafe {
            let raw = self.0.lParam.0 as *mut c_void;
            let phrase = ISpPhrase::from_raw_borrowed(&raw)?;
            let mut text_ptr = PWSTR::null();
            phrase
                .GetText(
                    0,
                    SPPR_ALL_ELEMENTS.0 as u32,
                    true,
                    &mut text_ptr,
                    None,
                )
                .ok()?;
            take_co_task_pwstr(text_ptr)
        }
    }
}

impl Drop for SpEventGuard {
    fn drop(&mut self) {
        let ptr = self.0.lParam.0 as *mut c_void;
        if ptr.is_null() {
            return;
        }
        // SAFETY: release `lParam` according to SAPI `SPEVENTLPARAMTYPE` ownership rules.
        unsafe {
            match self.lparam_type() {
                SPET_LPARAM_IS_OBJECT | SPET_LPARAM_IS_TOKEN => {
                    let _ = IUnknown::from_raw(ptr);
                }
                SPET_LPARAM_IS_POINTER | SPET_LPARAM_IS_STRING => {
                    CoTaskMemFree(Some(ptr));
                }
                _ => {}
            }
        }
    }
}

unsafe fn take_co_task_pwstr(ptr: PWSTR) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let text = unsafe { ptr.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(ptr.0.cast())) };
    text
}

fn run_sapi_session(
    token_id: &str,
    separator: &'static str,
    source: AudioSource,
    control: &Control,
    sink: &SpeechSink,
) -> Result<(), SpeechError> {
    let _com = ComGuard::init(COINIT_MULTITHREADED).map_err(speech_error)?;

    // SAFETY: COM is initialized on this worker thread and all SAPI objects live
    // strictly on this thread until dropped before `ComGuard` drops.
    unsafe {
        let recognizer: ISpRecognizer =
            CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_INPROC_SERVER)
                .map_err(speech_error)?;

        let reco_token: ISpObjectToken =
            CoCreateInstance(&SpObjectToken, None, CLSCTX_INPROC_SERVER).map_err(speech_error)?;
        reco_token
            .SetId(PCWSTR::null(), &HSTRING::from(token_id), false)
            .map_err(speech_error)?;
        recognizer.SetRecognizer(&reco_token).map_err(speech_error)?;

        let input: IUnknown = match source {
            AudioSource::DefaultMic => default_audio_input_token()?.cast().map_err(speech_error)?,
            #[cfg(test)]
            AudioSource::WavFile(path) => wav_input_stream(&path)?.cast().map_err(speech_error)?,
        };
        recognizer.SetInput(&input, true).map_err(speech_error)?;

        let context: ISpRecoContext = recognizer.CreateRecoContext().map_err(speech_error)?;
        let interest = spfei(SPEI_HYPOTHESIS)
            | spfei(SPEI_RECOGNITION)
            | spfei(SPEI_FALSE_RECOGNITION)
            | spfei(SPEI_END_SR_STREAM);
        context
            .SetInterest(interest, interest)
            .map_err(speech_error)?;
        context.SetNotifyWin32Event().map_err(speech_error)?;
        let sapi_event = context.GetNotifyEventHandle();

        let grammar: ISpRecoGrammar = context.CreateGrammar(1).map_err(speech_error)?;
        grammar
            .LoadDictation(PCWSTR::null(), SPLO_STATIC)
            .map_err(speech_error)?;
        grammar
            .SetDictationState(SPRS_ACTIVE)
            .map_err(speech_error)?;
        recognizer
            .SetRecoState(SPRST_ACTIVE)
            .map_err(speech_error)?;

        _ = sink.try_send(SpeechEvent::Ready);

        let handles = [sapi_event, control.event];
        let mut separator_due = false;
        let mut finishing = false;
        let mut finish_deadline: Option<Instant> = None;

        loop {
            if sink.is_closed() {
                stop_recognizer(&grammar, &recognizer, true);
                return Ok(());
            }

            let wait_ms = match finish_deadline {
                Some(deadline) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    remaining.as_millis().min(u32::MAX as u128) as u32
                }
                None => INFINITE,
            };

            let wait = WaitForMultipleObjects(&handles, false, wait_ms);
            if wait == WAIT_FAILED {
                stop_recognizer(&grammar, &recognizer, true);
                return Err(speech_error(windows::core::Error::from_thread()));
            }

            // Always drain queued SAPI events first so final hypotheses/phrases
            // delivered right around Finish or stream EOF are never lost.
            if drain_events(&context, separator, &mut separator_due, sink)? {
                stop_recognizer(&grammar, &recognizer, false);
                if control.state() != STATE_CANCEL {
                    _ = sink.try_send(SpeechEvent::Finished);
                }
                return Ok(());
            }

            match control.state() {
                STATE_CANCEL => {
                    stop_recognizer(&grammar, &recognizer, true);
                    return Ok(());
                }
                STATE_FINISH if !finishing => {
                    finishing = true;
                    finish_deadline = Some(Instant::now() + FINISH_TIMEOUT);
                    // Graceful stop: let SAPI flush any buffered utterance and emit
                    // SPEI_RECOGNITION + SPEI_END_SR_STREAM.
                    stop_recognizer(&grammar, &recognizer, false);
                }
                _ => {}
            }

            if finishing
                && (wait == WAIT_TIMEOUT
                    || finish_deadline.is_some_and(|deadline| Instant::now() >= deadline))
            {
                stop_recognizer(&grammar, &recognizer, true);
                _ = drain_events(&context, separator, &mut separator_due, sink);
                if control.state() != STATE_CANCEL {
                    _ = sink.try_send(SpeechEvent::Finished);
                }
                return Ok(());
            }
        }
    }
}

unsafe fn stop_recognizer(grammar: &ISpRecoGrammar, recognizer: &ISpRecognizer, purge: bool) {
    unsafe {
        _ = grammar.SetDictationState(SPRS_INACTIVE);
        let state = if purge {
            SPRST_INACTIVE_WITH_PURGE
        } else {
            SPRST_INACTIVE
        };
        _ = recognizer.SetRecoState(state);
    }
}

/// Drains all currently queued SAPI events. Returns `Ok(true)` if
/// `SPEI_END_SR_STREAM` was observed.
unsafe fn drain_events(
    context: &ISpRecoContext,
    separator: &str,
    separator_due: &mut bool,
    sink: &SpeechSink,
) -> Result<bool, SpeechError> {
    let source: ISpEventSource = context.cast().map_err(speech_error)?;
    let mut ended = false;
    loop {
        let mut raw = [SPEVENT::default(); 16];
        let mut fetched = 0u32;
        unsafe {
            source
                .GetEvents(raw.len() as u32, raw.as_mut_ptr(), &mut fetched)
                .map_err(speech_error)?;
        }
        if fetched == 0 {
            break;
        }
        for event in raw.into_iter().take(fetched as usize).map(SpEventGuard) {
            match event.event_id() {
                SPEI_HYPOTHESIS => {
                    if let Some(text) = event.reco_result_text().filter(|t| !t.is_empty()) {
                        let text = joined(*separator_due, separator, &text);
                        _ = sink.try_send(SpeechEvent::Hypothesis(text));
                    }
                }
                SPEI_RECOGNITION => {
                    if let Some(text) = event.reco_result_text().filter(|t| !t.is_empty()) {
                        let text = joined(*separator_due, separator, &text);
                        *separator_due = true;
                        _ = sink.try_send(SpeechEvent::Phrase(text));
                    }
                }
                SPEI_END_SR_STREAM => {
                    ended = true;
                }
                _ => {}
            }
        }
        if (fetched as usize) < raw.len() {
            break;
        }
    }
    Ok(ended)
}

unsafe fn default_audio_input_token() -> Result<ISpObjectToken, SpeechError> {
    unsafe {
        let category: ISpObjectTokenCategory =
            CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_INPROC_SERVER)
                .map_err(speech_error)?;
        category
            .SetId(SPCAT_AUDIOIN, false)
            .map_err(speech_error)?;
        let default_id_ptr = category.GetDefaultTokenId().map_err(|err| {
            if err.code() == SPERR_NOT_FOUND {
                SpeechError::NoInputDevice
            } else {
                speech_error(err)
            }
        })?;
        let default_id = take_co_task_pwstr(default_id_ptr).ok_or(SpeechError::NoInputDevice)?;
        let token: ISpObjectToken =
            CoCreateInstance(&SpObjectToken, None, CLSCTX_INPROC_SERVER).map_err(speech_error)?;
        token
            .SetId(PCWSTR::null(), &HSTRING::from(default_id), false)
            .map_err(speech_error)?;
        Ok(token)
    }
}

#[cfg(test)]
unsafe fn wav_input_stream(
    path: &std::path::Path,
) -> Result<windows::Win32::Media::Speech::ISpStream, SpeechError> {
    use windows::Win32::Media::Speech::{ISpStream, SPFM_OPEN_READONLY, SpStream};
    unsafe {
        let stream: ISpStream =
            CoCreateInstance(&SpStream, None, CLSCTX_INPROC_SERVER).map_err(speech_error)?;
        let path_hstring = HSTRING::from(path.as_os_str());
        stream
            .BindToFile(&path_hstring, SPFM_OPEN_READONLY, None, None, 0)
            .map_err(speech_error)?;
        Ok(stream)
    }
}

fn locale_to_lcid(locale: &str) -> Option<u32> {
    let normalized = locale.trim().replace('_', "-");
    if normalized.is_empty() {
        return None;
    }
    let name = HSTRING::from(normalized);
    // SAFETY: `LocaleNameToLCID` reads a null-terminated UTF-16 string and returns 0 on failure.
    let lcid = unsafe { LocaleNameToLCID(&name, LOCALE_ALLOW_NEUTRAL_NAMES) };
    (lcid != 0).then_some(lcid)
}

fn parse_token_lcids(attr: &str) -> Vec<u32> {
    attr.split(';')
        .filter_map(|part| u32::from_str_radix(part.trim(), 16).ok())
        .collect()
}

fn match_lcid(requested: u32, token_lcids: &[u32]) -> Option<u8> {
    if token_lcids.contains(&requested) {
        return Some(2);
    }
    let requested_primary = requested & 0x03FF;
    if requested_primary != 0
        && token_lcids
            .iter()
            .any(|&lcid| (lcid & 0x03FF) == requested_primary)
    {
        return Some(1);
    }
    None
}

fn find_recognizer_token(locale: &str) -> windows::core::Result<Option<String>> {
    let Some(requested_lcid) = locale_to_lcid(locale) else {
        return Ok(None);
    };
    let _com = ComGuard::init(COINIT_APARTMENTTHREADED)?;
    // SAFETY: COM is initialized on the current thread; all tokens are released before return.
    unsafe {
        let category: ISpObjectTokenCategory =
            CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_INPROC_SERVER)?;
        category.SetId(SPCAT_RECOGNIZERS, false)?;
        let tokens = category.EnumTokens(PCWSTR::null(), PCWSTR::null())?;

        let mut count = 0u32;
        tokens.GetCount(&mut count)?;

        let mut fallback = None;
        for _ in 0..count {
            let mut token = None;
            let mut fetched = 0u32;
            tokens.Next(1, &mut token, Some(&mut fetched))?;
            if fetched == 0 {
                break;
            }
            let Some(token) = token else {
                continue;
            };
            let Ok(attrs) = token.OpenKey(w!("Attributes")) else {
                continue;
            };
            let Ok(lang_ptr) = attrs.GetStringValue(w!("Language")) else {
                continue;
            };
            let Some(lang_str) = take_co_task_pwstr(lang_ptr) else {
                continue;
            };
            let lcids = parse_token_lcids(&lang_str);
            let Some(score) = match_lcid(requested_lcid, &lcids) else {
                continue;
            };
            let Ok(id_ptr) = token.GetId() else {
                continue;
            };
            let Some(id) = take_co_task_pwstr(id_ptr) else {
                continue;
            };
            if score == 2 {
                return Ok(Some(id));
            }
            if fallback.is_none() {
                fallback = Some(id);
            }
        }
        Ok(fallback)
    }
}

fn joined(separator_due: bool, separator: &str, text: &str) -> String {
    if separator_due {
        format!("{separator}{text}")
    } else {
        text.to_string()
    }
}

fn phrase_separator(tag: &str) -> &'static str {
    let primary = tag.split(['-', '_']).next().unwrap_or_default();
    if ["zh", "yue", "ja", "th", "lo", "km", "my"]
        .iter()
        .any(|lang| primary.eq_ignore_ascii_case(lang))
    {
        ""
    } else {
        " "
    }
}

fn speech_error(error: windows::core::Error) -> SpeechError {
    match error.code() {
        E_ACCESSDENIED => SpeechError::PermissionDenied,
        SPERR_NO_DRIVER | SPERR_NOT_FOUND => SpeechError::NoInputDevice,
        SPERR_DEVICE_BUSY => "audio input device is busy".into(),
        _ => error.to_string().into(),
    }
}

fn microphone_levels(sink: SpeechSink) -> Result<cpal::Stream, SpeechError> {
    use cpal::traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _};
    let device = cpal::default_host()
        .default_input_device()
        .ok_or(SpeechError::NoInputDevice)?;
    let supported = device.default_input_config().map_err(input_error)?;
    let sample_format = supported.sample_format();
    let config = supported.into();
    let stream = match sample_format {
        cpal::SampleFormat::F32 => level_stream::<f32>(&device, config, sink),
        cpal::SampleFormat::F64 => level_stream::<f64>(&device, config, sink),
        cpal::SampleFormat::U8 => level_stream::<u8>(&device, config, sink),
        cpal::SampleFormat::I16 => level_stream::<i16>(&device, config, sink),
        cpal::SampleFormat::I24 => level_stream::<cpal::I24>(&device, config, sink),
        cpal::SampleFormat::I32 => level_stream::<i32>(&device, config, sink),
        cpal::SampleFormat::I64 => level_stream::<i64>(&device, config, sink),
        other => Err(SpeechError::Input(format!(
            "unsupported sample format {other}"
        ))),
    }?;
    stream.play().map_err(input_error)?;
    Ok(stream)
}

fn input_error(error: impl std::fmt::Display) -> SpeechError {
    SpeechError::Input(error.to_string())
}

fn level_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    sink: SpeechSink,
) -> Result<cpal::Stream, SpeechError>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    use cpal::{Sample as _, traits::DeviceTrait as _};
    let channels = config.channels.max(1) as usize;
    let mut meter = super::level::LevelMeter::new(config.sample_rate.into());
    let errors = sink.clone();
    device
        .build_input_stream(
            config,
            move |samples: &[T], _| {
                for frame in samples.chunks(channels) {
                    let mono = frame
                        .iter()
                        .map(|&sample| f32::from_sample(sample))
                        .sum::<f32>()
                        / frame.len() as f32;
                    if let Some(level) = meter.push(mono) {
                        _ = sink.try_send(SpeechEvent::Level(level));
                    }
                }
            },
            move |error| {
                _ = errors.try_send(SpeechEvent::Error(input_error(error)));
            },
            None,
        )
        .map_err(|error| match error.kind() {
            cpal::ErrorKind::DeviceNotAvailable => SpeechError::NoInputDevice,
            cpal::ErrorKind::PermissionDenied => SpeechError::PermissionDenied,
            _ => input_error(error),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_channel::unbounded;
    use windows::{
        Win32::Media::{
            Audio::{WAVE_FORMAT_PCM, WAVEFORMATEX},
            Speech::{ISpStream, ISpVoice, SPF_DEFAULT, SPFM_CREATE_ALWAYS, SpStream, SpVoice},
        },
        core::GUID,
    };

    const SPDFID_WAVE_FORMAT_EX: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);

    #[test]
    fn locale_matching_and_separators() {
        assert_eq!(phrase_separator("zh-CN"), "");
        assert_eq!(phrase_separator("zh_CN"), "");
        assert_eq!(phrase_separator("ja-JP"), "");
        assert_eq!(phrase_separator("en-US"), " ");

        assert_eq!(parse_token_lcids("804"), vec![0x804]);
        assert_eq!(parse_token_lcids("409; 809"), vec![0x409, 0x809]);
        assert_eq!(match_lcid(0x804, &[0x804]), Some(2));
        assert_eq!(match_lcid(0x404, &[0x804]), Some(1));
        assert_eq!(match_lcid(0x409, &[0x804]), None);
    }

    fn synthesize_test_wav(path: &std::path::Path, text: &str) -> windows::core::Result<()> {
        let _com = ComGuard::init(COINIT_MULTITHREADED)?;
        unsafe {
            let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_INPROC_SERVER)?;
            let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_INPROC_SERVER)?;
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 1,
                nSamplesPerSec: 16_000,
                nAvgBytesPerSec: 32_000,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            stream.BindToFile(
                &HSTRING::from(path.as_os_str()),
                SPFM_CREATE_ALWAYS,
                Some(&SPDFID_WAVE_FORMAT_EX),
                Some(&format),
                0,
            )?;
            let output: IUnknown = stream.cast()?;
            voice.SetOutput(&output, true)?;
            voice.Speak(&HSTRING::from(text), SPF_DEFAULT.0 as u32, None)?;
            stream.Close()?;
        }
        Ok(())
    }

    #[test]
    fn sapi_offline_wav_dictation_end_to_end() {
        let Some((locale, sample_text)) = [
            ("zh-CN", "你好世界，今天天气很好，测试语音识别功能。"),
            ("en-US", "Hello world, testing offline speech recognition."),
        ]
        .into_iter()
        .find(|(locale, _)| SystemRecognizer::new(locale).is_available(locale)) else {
            eprintln!("skipping: no zh-CN or en-US SAPI 5.4 desktop recognizer installed");
            return;
        };

        let wav_path = std::env::temp_dir().join(format!(
            "tcode_sapi_test_{}_{}.wav",
            std::process::id(),
            locale
        ));
        synthesize_test_wav(&wav_path, sample_text).expect("synthesize test WAV via SAPI SpVoice");

        let recognizer = SystemRecognizer::new(locale);
        let token_id = recognizer.token_id.expect("recognizer token");
        let (tx, rx) = unbounded();
        let mut session = start_session(
            token_id,
            recognizer.separator,
            AudioSource::WavFile(wav_path.clone()),
            tx,
            None,
        )
        .expect("start WAV dictation session");

        let started = Instant::now();
        let events = smol::block_on(async {
            let mut collected = Vec::new();
            std::future::poll_fn(|cx| session.poll(cx)).await;
            while let Ok(event) = rx.try_recv() {
                collected.push(event);
            }
            collected
        });
        let elapsed = started.elapsed();
        _ = std::fs::remove_file(&wav_path);

        let saw_ready = events.iter().any(|e| matches!(e, SpeechEvent::Ready));
        let saw_finished = events.iter().any(|e| matches!(e, SpeechEvent::Finished));
        let phrases: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                SpeechEvent::Phrase(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        let hypotheses: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                SpeechEvent::Hypothesis(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        eprintln!(
            "WAV dictation ({locale}) completed in {elapsed:?}: hypotheses={hypotheses:?}, phrases={phrases:?}"
        );

        assert!(saw_ready, "expected Ready event, got {events:?}");
        assert!(saw_finished, "expected Finished event, got {events:?}");
        assert!(
            !phrases.is_empty(),
            "expected at least one recognized phrase, got {events:?}"
        );
        assert!(
            elapsed < Duration::from_secs(15),
            "dictation took too long: {elapsed:?}"
        );
    }

    #[test]
    fn sapi_live_mic_and_cpal_start_and_finish_without_hanging() {
        let Some(locale) = ["zh-CN", "en-US"]
            .into_iter()
            .find(|locale| SystemRecognizer::new(locale).is_available(locale))
        else {
            eprintln!("skipping: no zh-CN or en-US SAPI 5.4 desktop recognizer installed");
            return;
        };

        let recognizer = SystemRecognizer::new(locale);
        let (tx, rx) = unbounded();
        let mut session = match recognizer.start(locale, tx) {
            Ok(session) => session,
            Err(SpeechError::NoInputDevice | SpeechError::PermissionDenied) => {
                eprintln!("skipping: no microphone available in this environment");
                return;
            }
            Err(error) => panic!("unexpected start error: {error}"),
        };

        let mut saw_ready = false;
        let mut level_count = 0usize;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && (!saw_ready || level_count == 0) {
            match rx.try_recv() {
                Ok(SpeechEvent::Ready) => saw_ready = true,
                Ok(SpeechEvent::Level(_)) => level_count += 1,
                Ok(SpeechEvent::Error(error)) => panic!("unexpected live mic error: {error}"),
                _ => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        assert!(saw_ready, "expected Ready event on live mic session");
        assert!(level_count > 0, "expected cpal Level events while SAPI mic is active");

        let finish_started = Instant::now();
        session.finish();
        smol::block_on(std::future::poll_fn(|cx| session.poll(cx)));
        let finish_elapsed = finish_started.elapsed();

        let mut saw_finished = false;
        while let Ok(event) = rx.try_recv() {
            match event {
                SpeechEvent::Finished => saw_finished = true,
                SpeechEvent::Error(error) => panic!("unexpected error during finish: {error}"),
                _ => {}
            }
        }
        eprintln!(
            "Live mic ({locale}) Ready + {level_count} level samples, finish completed in {finish_elapsed:?}"
        );
        assert!(saw_finished, "expected Finished event after finish()");
        assert!(
            finish_elapsed < Duration::from_secs(4),
            "finish() hung or exceeded bounded timeout: {finish_elapsed:?}"
        );
    }
}
