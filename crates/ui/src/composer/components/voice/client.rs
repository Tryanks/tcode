use crate::ui_prelude::*;
use gpui::{EventEmitter, Task};
use std::{cell::RefCell, rc::Rc, sync::Arc};
use tcode_client::HostLink;
use tcode_client::speech::{
    Dictation, SpeechError, SpeechEvent, SpeechModel, SpeechRecognizer, SpeechSession, Unavailable,
    VoiceRecorder,
};
pub(super) use tcode_client::speech::{DictationEvent, SpeechStatus};
use tcode_protocol::SpeechModelState;

use crate::ContextSpawnExt as _;
use crate::device::DevicePreferences;
use crate::motion::Instant;

struct Session {
    platform: Rc<RefCell<Box<dyn SpeechSession>>>,
    _events: Task<()>,
}

#[derive(Clone, Copy)]
pub(super) struct Take {
    pub(super) max_bytes: u64,
    started: Option<Instant>,
}

impl Take {
    pub(super) fn seconds(&self) -> u64 {
        self.started
            .map_or(0, |started| started.elapsed().as_secs())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Setup {
    locale: &'static str,
    model_dictation: bool,
}

fn speech_locale() -> &'static str {
    let locale = rust_i18n::locale();
    if locale.starts_with("zh") {
        "zh-CN"
    } else if locale.starts_with("ja") {
        "ja-JP"
    } else {
        "en-US"
    }
}

pub(super) enum Readiness {
    Usable,
    Absent {
        model: Arc<dyn SpeechModel>,
        size: u64,
    },
    Downloading,
    Unusable(&'static str),
}

pub(super) struct SpeechState {
    link: HostLink,
    setup: Option<Setup>,
    recognizer: Option<Rc<dyn SpeechRecognizer>>,
    model: Option<Arc<dyn SpeechModel>>,
    recorder: Option<Rc<dyn VoiceRecorder>>,
    take: Option<Take>,
    _model_changes: Option<Task<()>>,
    dictation: Dictation,
    session: Option<Session>,
}

impl EventEmitter<DictationEvent> for SpeechState {}

impl SpeechState {
    pub(super) fn new(link: HostLink) -> Self {
        Self {
            link,
            setup: None,
            recognizer: None,
            model: None,
            recorder: None,
            take: None,
            _model_changes: None,
            dictation: Dictation::default(),
            session: None,
        }
    }

    pub(super) fn follow_setup(&mut self, cx: &mut Context<Self>) {
        let setup = Setup {
            locale: speech_locale(),
            model_dictation: DevicePreferences::model_dictation(cx),
        };
        if self.setup == Some(setup) {
            return;
        }
        self.cancel(cx);
        self.setup = Some(setup);
        let (recognizer, model) = engine(setup, &self.link, cx);
        self.recognizer = recognizer;
        self._model_changes = model
            .as_ref()
            .map(|model| cx.spawn_recv(model.changes(), |_, (), cx| cx.notify()));
        self.model = model;
        self.recorder = cx
            .global::<crate::remote::ClientAttachment>()
            .host()
            .voice_recorder();
        cx.notify();
    }

    pub(super) fn records(&self) -> bool {
        self.recorder
            .as_ref()
            .is_some_and(|recorder| recorder.availability().is_ok())
    }

    pub(super) fn take(&self) -> Option<Take> {
        self.take
    }

    pub(super) fn readiness(&self) -> Option<Readiness> {
        let recognizer = self.recognizer.as_ref()?;
        let model = match &self.model {
            Some(model) => Some((model, model.status()?)),
            None => None,
        };
        let locale = self.setup.map_or("en-US", |setup| setup.locale);
        match recognizer.availability(locale) {
            Err(Unavailable::InsecurePage) => {
                return Some(Readiness::Unusable("composer.voice_needs_https"));
            }
            Err(Unavailable::System) => {
                return Some(Readiness::Unusable("composer.voice_unavailable"));
            }
            Ok(()) => {}
        }
        Some(match model {
            None => Readiness::Usable,
            Some((model, status)) => match status.state {
                SpeechModelState::Ready => Readiness::Usable,
                SpeechModelState::Absent => Readiness::Absent {
                    model: model.clone(),
                    size: status.size,
                },
                SpeechModelState::Downloading { .. } => Readiness::Downloading,
                SpeechModelState::Unsupported => Readiness::Unusable("composer.voice_unsupported"),
            },
        })
    }

    pub(super) fn refresh_permission(&self, cx: &mut Context<Self>) {
        let Some(refresh) = self
            .recognizer
            .as_ref()
            .and_then(|recognizer| recognizer.permission_refresh())
        else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .spawn(async move { refresh() })
                .await;
            _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
    pub(super) fn status(&self) -> SpeechStatus {
        self.dictation.status()
    }
    pub(super) fn level(&self) -> f32 {
        self.dictation.level()
    }

    pub(super) fn stop_or_give_up(&mut self, cx: &mut Context<Self>) {
        match self.status() {
            SpeechStatus::Stopping => self.cancel(cx),
            _ => self.stop(cx),
        }
    }

    pub(super) fn dictate(&mut self, cx: &mut Context<Self>) {
        let (Some(recognizer), Some(setup)) = (self.recognizer.clone(), self.setup) else {
            return;
        };
        self.take = None;
        self.start(|events| recognizer.start(setup.locale, events), cx);
    }

    pub(super) fn record(&mut self, max_bytes: u64, cx: &mut Context<Self>) {
        let Some(recorder) = self.recorder.clone() else {
            return;
        };
        self.take = Some(Take {
            max_bytes,
            started: None,
        });
        self.start(|events| recorder.start(max_bytes, events), cx);
    }

    fn start(
        &mut self,
        open: impl FnOnce(
            async_channel::Sender<SpeechEvent>,
        ) -> Result<Box<dyn SpeechSession>, SpeechError>,
        cx: &mut Context<Self>,
    ) {
        let id = self.dictation.start();
        let (sender, receiver) = async_channel::unbounded();
        let platform = match open(sender) {
            Ok(platform) => Rc::new(RefCell::new(platform)),
            Err(error) => {
                self.on_events(id, [SpeechEvent::Error(error)], cx);
                return;
            }
        };
        let events = cx.spawn({
            let platform = platform.clone();
            async move |this, cx| {
                futures_lite::future::or(
                    async {
                        while let Ok(event) = receiver.recv().await {
                            let mut events = vec![event];
                            while let Ok(event) = receiver.try_recv() {
                                events.push(event);
                            }
                            let active = this.update(cx, |this, cx| {
                                this.on_events(id, events, cx);
                                this.dictation.is_session(id)
                            });
                            if !matches!(active, Ok(true)) {
                                break;
                            }
                        }
                    },
                    async {
                        std::future::poll_fn(|cx| platform.borrow_mut().poll(cx)).await;
                        std::future::pending().await
                    },
                )
                .await;
            }
        });
        self.session = Some(Session {
            platform,
            _events: events,
        });
        cx.emit(DictationEvent::Started);
        cx.notify();
    }

    pub(super) fn stop(&mut self, cx: &mut Context<Self>) {
        if !self.dictation.stop() {
            return;
        }
        if let Some(session) = &self.session {
            session.platform.borrow_mut().finish();
        }
        cx.notify();
    }

    pub(super) fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(event) = self.dictation.cancel() {
            self.session = None;
            cx.emit(event);
            cx.notify();
        }
    }

    fn on_events(
        &mut self,
        id: u64,
        events: impl IntoIterator<Item = SpeechEvent>,
        cx: &mut Context<Self>,
    ) {
        for event in self.dictation.apply(id, events) {
            cx.emit(event);
        }
        if let Some(take) = &mut self.take
            && self.dictation.status() == SpeechStatus::Recording
        {
            take.started.get_or_insert_with(Instant::now);
        }
        if !self.dictation.status().is_active() {
            self.session = None;
        }
        cx.notify();
    }
}

type Engine = (
    Option<Rc<dyn SpeechRecognizer>>,
    Option<Arc<dyn SpeechModel>>,
);

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn engine(setup: Setup, link: &HostLink, cx: &App) -> Engine {
    let host = cx.global::<crate::remote::ClientAttachment>().host();
    if let Some(recognizer) = host.speech_recognizer() {
        return (Some(recognizer), None);
    }
    #[cfg(target_os = "macos")]
    if !setup.model_dictation {
        let recognizer = tcode_client::speech::SystemRecognizer::new(setup.locale);
        return (Some(Rc::new(recognizer)), None);
    }
    match host.model_speech(link) {
        Some(speech) => (Some(speech.recognizer), Some(speech.model)),
        None => (None, None),
    }
}
