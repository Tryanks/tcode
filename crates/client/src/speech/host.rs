use std::collections::HashMap;
use std::sync::Mutex;

use async_channel::Sender;
use tcode_protocol::{
    Command, DictationUpdate, EventEnvelope, ProtocolError, ServerEvent, SpeechModelKind,
    SpeechModelStatus, Subscription, Topic,
};

use super::{SAMPLE_RATE, SpeechError, SpeechModel, Transcriber, Transcription, to_pcm};
use crate::HostLink;

#[derive(Default)]
pub(crate) struct Routes {
    dictations: Mutex<HashMap<Topic, Sender<DictationUpdate>>>,
    model: Mutex<Option<SpeechModelStatus>>,
    watchers: Mutex<Vec<Sender<()>>>,
}

impl Routes {
    pub(crate) fn take(&self, envelope: &EventEnvelope) -> bool {
        match &envelope.event {
            ServerEvent::DictationUpdated(update) => {
                if let Some(updates) = self.dictations.lock().unwrap().get(&envelope.topic) {
                    let _ = updates.try_send(update.clone());
                }
                true
            }
            ServerEvent::SpeechModelReplaced(status) => {
                *self.model.lock().unwrap() = Some(status.clone());
                self.watchers.lock().unwrap().retain(|watcher| {
                    !matches!(
                        watcher.try_send(()),
                        Err(async_channel::TrySendError::Closed(()))
                    )
                });
                true
            }
            _ => false,
        }
    }

    pub(crate) fn disconnected(&self) -> Vec<Topic> {
        let lost = std::mem::take(&mut *self.dictations.lock().unwrap());
        lost.into_iter()
            .map(|(topic, updates)| {
                let error = "the connection to the machine was lost";
                let _ = updates.try_send(DictationUpdate::Failed(error.into()));
                topic
            })
            .collect()
    }
}

#[derive(Clone)]
pub struct HostSpeech(HostLink);

impl HostSpeech {
    pub fn new(link: HostLink) -> Self {
        if !link.subscribed_topics().contains(&Topic::SpeechModel) {
            report(link.subscribe(Subscription::new(Topic::SpeechModel)));
        }
        Self(link)
    }
}

fn report(sent: Result<(), ProtocolError>) {
    if let Err(error) = sent {
        log::warn!("speech: {}", error.message);
    }
}

impl SpeechModel for HostSpeech {
    fn status(&self) -> Option<SpeechModelStatus> {
        self.0.inner.speech.model.lock().unwrap().clone()
    }

    fn changes(&self) -> async_channel::Receiver<()> {
        let (sender, receiver) = async_channel::bounded(1);
        self.0.inner.speech.watchers.lock().unwrap().push(sender);
        receiver
    }

    fn download(&self) {
        report(self.0.dispatch(Command::DownloadSpeechModel));
    }

    fn cancel_download(&self) {
        report(self.0.dispatch(Command::CancelSpeechModelDownload));
    }

    fn delete(&self) {
        report(self.0.dispatch(Command::DeleteSpeechModel));
    }

    fn choose(&self, model: SpeechModelKind, language: &str) {
        report(self.0.dispatch(Command::ChooseSpeechModel {
            model,
            language: language.to_owned(),
        }));
    }
}

impl Transcriber for HostSpeech {
    fn start(
        &self,
        updates: Sender<DictationUpdate>,
    ) -> Result<Box<dyn Transcription>, SpeechError> {
        if !crate::is_live_state(&self.0.connection_state()) {
            return Err("the machine is not connected".into());
        }
        let dictation = HostDictation {
            link: self.0.clone(),
            id: uuid::Uuid::new_v4().to_string(),
            waiting: Vec::new(),
        };
        let topic = dictation.topic();
        let routes = &self.0.inner.speech.dictations;
        routes.lock().unwrap().insert(topic.clone(), updates);
        self.0
            .subscribe(Subscription::new(topic))
            .map_err(|error| SpeechError::Recognizer(error.message))?;
        Ok(Box::new(dictation))
    }
}

struct HostDictation {
    link: HostLink,
    id: String,
    waiting: Vec<f32>,
}

impl HostDictation {
    const MESSAGE: usize = SAMPLE_RATE as usize / 10;

    fn topic(&self) -> Topic {
        Topic::Dictation {
            dictation_id: self.id.clone(),
        }
    }

    fn send(&self, command: Command) {
        if let Err(error) = self.link.dispatch(command) {
            let dictations = &self.link.inner.speech.dictations;
            if let Some(updates) = dictations.lock().unwrap().remove(&self.topic()) {
                let _ = updates.try_send(DictationUpdate::Failed(error.message));
            }
        }
    }

    fn send_waiting(&mut self) {
        let pcm = to_pcm(&std::mem::take(&mut self.waiting));
        self.send(Command::DictationAudio {
            dictation_id: self.id.clone(),
            pcm,
        });
    }
}

impl Transcription for HostDictation {
    fn hear(&mut self, samples: &[f32]) {
        self.waiting.extend_from_slice(samples);
        if self.waiting.len() >= Self::MESSAGE {
            self.send_waiting();
        }
    }

    fn finish(&mut self) {
        self.send_waiting();
        self.send(Command::FinishDictation {
            dictation_id: self.id.clone(),
        });
    }
}

impl Drop for HostDictation {
    fn drop(&mut self) {
        let topic = self.topic();
        let dictations = &self.link.inner.speech.dictations;
        dictations.lock().unwrap().remove(&topic);
        report(self.link.unsubscribe(Subscription::new(topic)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ConnectionState;
    use tcode_protocol::{ClientPayload, decode_client_line};

    #[test]
    fn a_dictation_ends_with_the_connection_instead_of_starting_again_on_the_next_one() {
        let (to_host, sent) = async_channel::unbounded();
        let (_, from_host) = async_channel::unbounded();
        let link = HostLink::new(to_host, from_host);
        let sent = move || -> Vec<_> {
            std::iter::from_fn(|| sent.try_recv().ok())
                .map(|line: String| decode_client_line(&line).unwrap().payload)
                .collect()
        };
        let speech = HostSpeech::new(link.clone());
        let (sender, updates) = async_channel::unbounded();
        let mut dictation = speech.start(sender).unwrap();
        dictation.hear(&[0.; 4000]);
        assert!(matches!(
            &sent()[..],
            [
                ClientPayload::Subscribe(model),
                ClientPayload::Subscribe(dictation),
                ClientPayload::Command(Command::DictationAudio { dictation_id, pcm }),
            ] if model.topic == Topic::SpeechModel
                && dictation.topic == Topic::Dictation { dictation_id: dictation_id.clone() }
                && pcm.len() == 8000
        ));

        link.set_connection_state(ConnectionState::Reconnecting {
            attempt: 1,
            reason: None,
        });
        assert!(matches!(updates.try_recv(), Ok(DictationUpdate::Failed(_))));
        assert!(speech.start(async_channel::unbounded().0).is_err());
        link.set_connection_state(ConnectionState::Connected { path: None });
        assert!(matches!(
            &sent()[..],
            [ClientPayload::Subscribe(model)] if model.topic == Topic::SpeechModel
        ));
    }
}
