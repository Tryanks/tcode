use std::sync::mpsc;

use async_channel::Sender;
use tcode_client::speech::{SpeechError, Transcriber, Transcription};
use tcode_protocol::DictationUpdate;

use crate::engine::{self, Backend, Heard};
use crate::model::ModelStore;

pub struct ThreadTranscriber(ModelStore);

impl ThreadTranscriber {
    pub fn new(model: ModelStore) -> Self {
        Self(model)
    }
}

impl Transcriber for ThreadTranscriber {
    fn start(
        &self,
        updates: Sender<DictationUpdate>,
    ) -> Result<Box<dyn Transcription>, SpeechError> {
        let files = self.0.files().clone();
        let (audio, heard) = mpsc::channel();
        std::thread::spawn(move || {
            let tell = |update| {
                let _ = updates.try_send(update);
            };
            if let Err(error) = engine::transcribe(&files, Backend::Cpu, &heard, tell) {
                tell(DictationUpdate::Failed(error.to_string()));
            }
        });
        Ok(Box::new(Recording(audio)))
    }
}

struct Recording(mpsc::Sender<Heard>);

impl Transcription for Recording {
    fn hear(&mut self, samples: &[f32]) {
        let _ = self.0.send(Heard::Audio(samples.to_vec()));
    }

    fn finish(&mut self) {
        let _ = self.0.send(Heard::End);
    }
}
