use tcode_client::speech::{SpeechModel, Transcriber, Transcription, from_pcm};
use tcode_protocol::{DictationUpdate, SpeechModelState, SpeechModelStatus};

use super::*;

pub struct SpeechHost {
    pub model: Arc<dyn SpeechModel>,
    pub transcriber: Arc<dyn Transcriber>,
}

#[derive(Default)]
pub(super) struct Speech {
    host: Option<SpeechHost>,
    dictations: HashMap<String, Box<dyn Transcription>>,
}

impl AppState {
    pub(crate) fn attach_speech(&mut self, speech: Option<SpeechHost>, cx: &mut HostCx) {
        if let Some(speech) = &speech {
            let changes = speech.model.changes();
            let host = cx.clone();
            cx.spawn_detached(async move {
                while changes.recv().await.is_ok() {
                    host.enqueue(|state, cx| {
                        cx.emit_domain(
                            Topic::SpeechModel,
                            ServerEvent::SpeechModelReplaced(state.speech_model_status()),
                        );
                    });
                }
            });
        }
        self.speech.host = speech;
    }

    pub(super) fn speech_model_status(&self) -> SpeechModelStatus {
        self.speech_model()
            .and_then(SpeechModel::status)
            .unwrap_or(SpeechModelStatus {
                state: SpeechModelState::Unsupported,
                size: 0,
                error: None,
                choice: None,
            })
    }

    pub(crate) fn speech_model(&self) -> Option<&dyn SpeechModel> {
        self.speech.host.as_ref().map(|speech| &*speech.model)
    }

    pub(super) fn start_dictation(&mut self, id: &str, cx: &mut HostCx) {
        let (sender, updates) = async_channel::unbounded();
        let started = match &self.speech.host {
            Some(speech) => speech.transcriber.start(sender.clone()),
            None => Err(tcode_client::speech::SpeechError::Unsupported),
        };
        match started {
            Ok(dictation) => {
                self.speech.dictations.insert(id.to_owned(), dictation);
            }
            Err(error) => {
                let _ = sender.try_send(DictationUpdate::Failed(error.to_string()));
            }
        }
        let topic = Topic::Dictation {
            dictation_id: id.to_owned(),
        };
        let host = cx.clone();
        cx.spawn_detached(async move {
            while let Ok(update) = updates.recv().await {
                let topic = topic.clone();
                host.enqueue(move |_, cx| {
                    cx.emit_domain(topic, ServerEvent::DictationUpdated(update));
                });
            }
        });
    }

    pub(crate) fn hear_dictation(&mut self, id: &str, pcm: &[u8]) {
        if let Some(dictation) = self.speech.dictations.get_mut(id) {
            dictation.hear(&from_pcm(pcm));
        }
    }

    pub(crate) fn finish_dictation(&mut self, id: &str) {
        if let Some(dictation) = self.speech.dictations.get_mut(id) {
            dictation.finish();
        }
    }

    pub(super) fn end_dictation(&mut self, id: &str) {
        self.speech.dictations.remove(id);
    }
}
