use std::{any::Any, future::Future, pin::Pin, rc::Rc, sync::Arc};

use tcode_protocol::{DictationUpdate, SpeechModelKind, SpeechModelStatus};

#[derive(Debug, Clone, PartialEq)]
pub enum SpeechEvent {
    Ready,
    Level(f32),
    Hypothesis(String),
    Phrase(String),
    Finished,
    Recorded(Vec<u8>),
    PermissionDenied,
    Unsupported,
    Error(SpeechError),
}

impl From<DictationUpdate> for SpeechEvent {
    fn from(update: DictationUpdate) -> Self {
        match update {
            DictationUpdate::Hypothesis(text) => Self::Hypothesis(text),
            DictationUpdate::Phrase(text) => Self::Phrase(text),
            DictationUpdate::Finished => Self::Finished,
            DictationUpdate::Failed(error) => Self::Error(SpeechError::Recognizer(error)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpeechError {
    PermissionDenied,
    NoInputDevice,
    Unsupported,
    Input(String),
    Recognizer(String),
}

impl std::fmt::Display for SpeechError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PermissionDenied => f.write_str("microphone access was denied"),
            Self::NoInputDevice => f.write_str("no audio input device is available"),
            Self::Unsupported => f.write_str("speech input is not supported"),
            Self::Input(error) => write!(f, "audio input failed: {error}"),
            Self::Recognizer(error) => write!(f, "speech recognition failed: {error}"),
        }
    }
}
impl std::error::Error for SpeechError {}
impl From<String> for SpeechError {
    fn from(error: String) -> Self {
        Self::Recognizer(error)
    }
}
impl From<&str> for SpeechError {
    fn from(error: &str) -> Self {
        Self::Recognizer(error.into())
    }
}

pub trait SpeechSession {
    fn finish(&mut self);

    fn poll(&mut self, _: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        std::task::Poll::Pending
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    System,
    InsecurePage,
}

pub trait SpeechRecognizer {
    fn availability(&self, locale: &str) -> Result<(), Unavailable>;
    fn permission_refresh(&self) -> Option<fn()> {
        None
    }
    fn start(
        &self,
        locale: &str,
        events: async_channel::Sender<SpeechEvent>,
    ) -> Result<Box<dyn SpeechSession>, SpeechError>;
}

pub trait VoiceRecorder {
    fn availability(&self) -> Result<(), Unavailable>;
    fn start(
        &self,
        max_bytes: u64,
        events: async_channel::Sender<SpeechEvent>,
    ) -> Result<Box<dyn SpeechSession>, SpeechError>;
}

pub const SAMPLE_RATE: u32 = 16_000;
pub const LEVEL_PERIOD: std::time::Duration = std::time::Duration::from_millis(80);
const LEVELS_KEPT: usize = 256;
const WAV_HEADER_BYTES: u64 = 44;
const PCM_BYTES_PER_SECOND: u64 = SAMPLE_RATE as u64 * 2;

pub fn recording_seconds(max_bytes: u64) -> u64 {
    max_bytes.saturating_sub(WAV_HEADER_BYTES) / PCM_BYTES_PER_SECOND
}

#[cfg(feature = "microphone")]
fn wav(pcm: &[u8]) -> Vec<u8> {
    let length = pcm.len() as u32;
    let mut wav = Vec::with_capacity(WAV_HEADER_BYTES as usize + pcm.len());
    wav.extend(b"RIFF");
    wav.extend((length + 36).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(SAMPLE_RATE.to_le_bytes());
    wav.extend((PCM_BYTES_PER_SECOND as u32).to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(length.to_le_bytes());
    wav.extend(pcm);
    wav
}

pub trait Transcriber: Send + Sync {
    fn start(
        &self,
        updates: async_channel::Sender<DictationUpdate>,
    ) -> Result<Box<dyn Transcription>, SpeechError>;
}

pub trait Transcription: Send {
    fn hear(&mut self, samples: &[f32]);
    fn finish(&mut self);
}

pub trait SpeechModel: Send + Sync {
    fn status(&self) -> Option<SpeechModelStatus>;
    fn changes(&self) -> async_channel::Receiver<()>;
    fn download(&self);
    fn cancel_download(&self);
    fn delete(&self);
    fn choose(&self, model: SpeechModelKind, language: &str);
}

pub const LANGUAGES: &[(&str, &str)] = &[
    ("en", "English"),
    ("zh-Hans", "简体中文"),
    ("zh-Hant", "繁體中文"),
    ("yue", "粵語"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("af", "Afrikaans"),
    ("am", "አማርኛ"),
    ("ar", "العربية"),
    ("as", "অসমীয়া"),
    ("az", "Azərbaycanca"),
    ("ba", "Башҡортса"),
    ("be", "Беларуская"),
    ("bg", "Български"),
    ("bn", "বাংলা"),
    ("bs", "Bosanski"),
    ("cs", "Čeština"),
    ("da", "Dansk"),
    ("de", "Deutsch"),
    ("el", "Ελληνικά"),
    ("es", "Español"),
    ("et", "Eesti"),
    ("fa", "فارسی"),
    ("fi", "Suomi"),
    ("fr", "Français"),
    ("gu", "ગુજરાતી"),
    ("he", "עברית"),
    ("hi", "हिन्दी"),
    ("hr", "Hrvatski"),
    ("hu", "Magyar"),
    ("hy", "Հայերեն"),
    ("id", "Bahasa Indonesia"),
    ("is", "Íslenska"),
    ("it", "Italiano"),
    ("ka", "ქართული"),
    ("kk", "Қазақ тілі"),
    ("km", "ខ្មែរ"),
    ("kn", "ಕನ್ನಡ"),
    ("ku-Kurmanji", "Kurmancî"),
    ("ku-Sorani", "کوردیی ناوەندی"),
    ("ky", "Кыргызча"),
    ("lo", "ລາວ"),
    ("lt", "Lietuvių"),
    ("lv", "Latviešu"),
    ("mk", "Македонски"),
    ("ml", "മലയാളം"),
    ("mn", "Монгол"),
    ("mr", "मराठी"),
    ("ms", "Bahasa Melayu"),
    ("my", "မြန်မာ"),
    ("nl", "Nederlands"),
    ("no-Bokmål", "Norsk bokmål"),
    ("no-Nynorsk", "Norsk nynorsk"),
    ("or", "ଓଡ଼ିଆ"),
    ("pa", "ਪੰਜਾਬੀ"),
    ("pl", "Polski"),
    ("pt", "Português"),
    ("ro", "Română"),
    ("ru", "Русский"),
    ("si", "සිංහල"),
    ("sk", "Slovenčina"),
    ("sl", "Slovenščina"),
    ("sq", "Shqip"),
    ("sr", "Српски"),
    ("sr_latn", "Srpski"),
    ("sv", "Svenska"),
    ("ta", "தமிழ்"),
    ("te", "తెలుగు"),
    ("tg", "Тоҷикӣ"),
    ("th", "ไทย"),
    ("tk", "Türkmençe"),
    ("tr", "Türkçe"),
    ("tt", "Татарча"),
    ("uk", "Українська"),
    ("ur", "اردو"),
    ("uz-Latn", "Oʻzbekcha"),
    ("uz-Cyrl", "Ўзбекча"),
    ("vi", "Tiếng Việt"),
];

pub fn to_pcm(samples: &[f32]) -> Vec<u8> {
    samples
        .iter()
        .flat_map(|sample| ((sample.clamp(-1., 1.) * 32767.) as i16).to_le_bytes())
        .collect()
}

pub fn from_pcm(pcm: &[u8]) -> Vec<f32> {
    pcm.as_chunks()
        .0
        .iter()
        .map(|&sample| f32::from(i16::from_le_bytes(sample)) / 32768.)
        .collect()
}

pub type Opening = Pin<Box<dyn Future<Output = Result<Capture, SpeechError>>>>;

pub struct Capture {
    pub sample_rate: u32,
    pub audio: async_channel::Receiver<Result<Vec<f32>, SpeechError>>,
    pub stream: Box<dyn Any>,
}

pub trait Microphone {
    fn availability(&self) -> Result<(), Unavailable> {
        Ok(())
    }

    fn open(&self) -> Opening;
}

#[derive(Clone)]
pub struct ModelSpeech {
    pub recognizer: Rc<dyn SpeechRecognizer>,
    pub model: Arc<dyn SpeechModel>,
}

pub(crate) mod host;
pub use host::HostSpeech;
#[cfg(any(feature = "microphone", all(feature = "voice", target_os = "macos")))]
mod level;
#[cfg(all(feature = "voice", target_os = "macos"))]
mod macos;
#[cfg(feature = "microphone")]
mod microphone;
#[cfg(feature = "microphone")]
mod resample;
#[cfg(all(feature = "voice", target_os = "macos"))]
pub use macos::{SystemRecognizer, request_microphone};
#[cfg(feature = "microphone")]
pub use microphone::{MicrophoneRecognizer, MicrophoneRecorder};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SpeechStatus {
    #[default]
    Idle,
    Connecting,
    Recording,
    Stopping,
}

impl SpeechStatus {
    pub fn is_active(self) -> bool {
        self != Self::Idle
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DictationEvent {
    Started,
    Revised(Revision),
    Final,
    Recorded { wav: Vec<u8>, stopped_by_user: bool },
    Cancelled,
    Error(SpeechError),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Revision {
    pub settled: String,
    pub hypothesis: String,
}

#[derive(Default)]
pub struct Levels {
    recent: std::collections::VecDeque<f32>,
    heard: u64,
}

impl Levels {
    fn push(&mut self, level: f32) {
        if self.recent.len() == LEVELS_KEPT {
            self.recent.pop_front();
        }
        self.recent.push_back(level);
        self.heard += 1;
    }

    pub fn heard(&self) -> u64 {
        self.heard
    }

    pub fn recent(&self) -> impl ExactSizeIterator<Item = f32> + '_ {
        self.recent.iter().copied()
    }
}

#[derive(Default)]
pub struct Dictation {
    next_session: u64,
    session: Option<u64>,
    status: SpeechStatus,
    levels: Levels,
}

impl Dictation {
    pub fn start(&mut self) -> u64 {
        self.next_session += 1;
        self.session = Some(self.next_session);
        self.status = SpeechStatus::Connecting;
        self.levels = Levels::default();
        self.next_session
    }

    pub fn status(&self) -> SpeechStatus {
        self.status
    }
    pub fn level(&self) -> f32 {
        self.session
            .and(self.levels.recent.back().copied())
            .unwrap_or(0.)
    }
    pub fn levels(&self) -> &Levels {
        &self.levels
    }
    pub fn is_session(&self, id: u64) -> bool {
        self.session == Some(id)
    }

    pub fn stop(&mut self) -> bool {
        if matches!(
            self.status,
            SpeechStatus::Connecting | SpeechStatus::Recording
        ) {
            self.status = SpeechStatus::Stopping;
            true
        } else {
            false
        }
    }

    pub fn cancel(&mut self) -> Option<DictationEvent> {
        self.session?;
        self.end();
        Some(DictationEvent::Cancelled)
    }

    pub fn apply(
        &mut self,
        id: u64,
        events: impl IntoIterator<Item = SpeechEvent>,
    ) -> Vec<DictationEvent> {
        let mut revision = None::<Revision>;
        let mut applied = Vec::new();
        for event in events {
            if !self.is_session(id) {
                break;
            }
            let end = match event {
                SpeechEvent::Ready => {
                    if self.status == SpeechStatus::Connecting {
                        self.status = SpeechStatus::Recording;
                    }
                    continue;
                }
                SpeechEvent::Level(level) => {
                    self.levels.push(level);
                    continue;
                }
                SpeechEvent::Hypothesis(text) => {
                    revision.get_or_insert_default().hypothesis = text;
                    continue;
                }
                SpeechEvent::Phrase(text) => {
                    let revision = revision.get_or_insert_default();
                    revision.settled.push_str(&text);
                    revision.hypothesis.clear();
                    continue;
                }
                SpeechEvent::Finished => DictationEvent::Final,
                SpeechEvent::Recorded(wav) => DictationEvent::Recorded {
                    wav,
                    stopped_by_user: self.status == SpeechStatus::Stopping,
                },
                SpeechEvent::PermissionDenied => {
                    DictationEvent::Error(SpeechError::PermissionDenied)
                }
                SpeechEvent::Unsupported => DictationEvent::Error(SpeechError::Unsupported),
                SpeechEvent::Error(error) => DictationEvent::Error(error),
            };
            self.end();
            applied.extend(revision.take().map(DictationEvent::Revised));
            applied.push(end);
        }
        applied.extend(revision.map(DictationEvent::Revised));
        applied
    }

    fn end(&mut self) {
        self.session = None;
        self.status = SpeechStatus::Idle;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn revised(settled: &str, hypothesis: &str) -> DictationEvent {
        DictationEvent::Revised(Revision {
            settled: settled.into(),
            hypothesis: hypothesis.into(),
        })
    }

    #[test]
    fn revisions_coalesce_queued_results_and_terminal_events_are_session_local() {
        let mut state = Dictation::default();
        let id = state.start();
        assert_eq!(state.apply(id, [SpeechEvent::Ready]), []);
        assert_eq!(state.status(), SpeechStatus::Recording);
        for (event, revision) in [
            (
                SpeechEvent::Hypothesis("hello word".into()),
                revised("", "hello word"),
            ),
            (
                SpeechEvent::Phrase("Hello world.".into()),
                revised("Hello world.", ""),
            ),
        ] {
            assert_eq!(state.apply(id, [event]), [revision]);
        }
        assert_eq!(
            state.apply(
                id,
                [
                    SpeechEvent::Hypothesis(" How".into()),
                    SpeechEvent::Phrase(" How are you?".into()),
                    SpeechEvent::Level(0.5),
                    SpeechEvent::Hypothesis(" I am".into()),
                    SpeechEvent::Hypothesis(" I'm fine".into()),
                ]
            ),
            [revised(" How are you?", " I'm fine")]
        );
        assert!(state.stop());
        state.apply(id, [SpeechEvent::Ready]);
        assert_eq!(state.status(), SpeechStatus::Stopping);
        assert_eq!(
            state.apply(
                id,
                [
                    SpeechEvent::Phrase(" I'm fine.".into()),
                    SpeechEvent::Finished,
                    SpeechEvent::Hypothesis("late".into()),
                ]
            ),
            [revised(" I'm fine.", ""), DictationEvent::Final]
        );
        assert_eq!(state.status(), SpeechStatus::Idle);
        assert_eq!(
            state.apply(id, [SpeechEvent::Hypothesis("late".into())]),
            []
        );

        let cancelled = state.start();
        state.apply(cancelled, [SpeechEvent::Hypothesis("discard".into())]);
        assert_eq!(state.cancel(), Some(DictationEvent::Cancelled));
        for terminal in [
            SpeechEvent::PermissionDenied,
            SpeechEvent::Unsupported,
            SpeechEvent::Error("offline".into()),
        ] {
            let current = state.start();
            assert_eq!(
                state.apply(cancelled, [SpeechEvent::Phrase("late".into())]),
                []
            );
            assert!(matches!(
                state.apply(current, [terminal]).as_slice(),
                [DictationEvent::Error(_)]
            ));
            assert_eq!(state.status(), SpeechStatus::Idle);
            assert_eq!(state.apply(current, [SpeechEvent::Finished]), []);
        }
    }

    #[test]
    fn every_level_of_a_batch_is_kept_in_order_and_a_new_session_starts_without_them() {
        let mut state = Dictation::default();
        let id = state.start();
        state.apply(id, [SpeechEvent::Ready, SpeechEvent::Level(0.5)]);
        state.apply(id, [SpeechEvent::Level(0.25), SpeechEvent::Level(0.75)]);
        assert_eq!(
            state.levels().recent().collect::<Vec<_>>(),
            [0.5, 0.25, 0.75]
        );
        assert_eq!(state.levels().heard(), 3);

        state.apply(id, (0..LEVELS_KEPT).map(|_| SpeechEvent::Level(1.)));
        assert_eq!(state.levels().heard(), 3 + LEVELS_KEPT as u64);
        assert_eq!(
            state.levels().recent().collect::<Vec<_>>(),
            [1.; LEVELS_KEPT]
        );

        state.cancel();
        state.start();
        assert_eq!(state.levels().heard(), 0);
        assert_eq!(state.levels().recent().len(), 0);
    }
}
