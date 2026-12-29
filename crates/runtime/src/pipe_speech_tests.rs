use super::tests::PipeHost;
use super::*;
use tcode_client::speech::{
    HostSpeech, SpeechError, SpeechModel, Transcriber, Transcription, to_pcm,
};
use tcode_protocol::{DictationUpdate, SpeechModelState, SpeechModelStatus};

struct Model;

impl SpeechModel for Model {
    fn status(&self) -> Option<SpeechModelStatus> {
        Some(SpeechModelStatus {
            state: SpeechModelState::Ready,
            size: 1,
            error: None,
            choice: None,
        })
    }
    fn changes(&self) -> async_channel::Receiver<()> {
        async_channel::bounded(1).1
    }
    fn download(&self) {}
    fn cancel_download(&self) {}
    fn delete(&self) {}
    fn choose(&self, _: tcode_protocol::SpeechModelKind, _: &str) {}
}

struct Counting(async_channel::Sender<usize>);

struct Count {
    samples: usize,
    updates: async_channel::Sender<DictationUpdate>,
    ended: async_channel::Sender<usize>,
}

impl Transcriber for Counting {
    fn start(
        &self,
        updates: async_channel::Sender<DictationUpdate>,
    ) -> Result<Box<dyn Transcription>, SpeechError> {
        Ok(Box::new(Count {
            samples: 0,
            updates,
            ended: self.0.clone(),
        }))
    }
}

impl Transcription for Count {
    fn hear(&mut self, samples: &[f32]) {
        self.samples += samples.len();
    }
    fn finish(&mut self) {
        let heard = DictationUpdate::Phrase(self.samples.to_string());
        self.updates.try_send(heard).unwrap();
        self.updates.try_send(DictationUpdate::Finished).unwrap();
    }
}

impl Drop for Count {
    fn drop(&mut self) {
        let _ = self.ended.try_send(self.samples);
    }
}

#[test]
fn a_dictation_is_its_subscriber_s_alone_and_ends_with_the_subscription() {
    let (sender, ended) = async_channel::unbounded();
    let host = PipeHost::new(
        "speech-host",
        |_, _| {},
        HostServices {
            speech: Some(crate::app::SpeechHost {
                model: Arc::new(Model),
                transcriber: Arc::new(Counting(sender)),
            }),
            ..HostServices::default()
        },
    );
    let audio = |id: &str, samples: usize| Command::DictationAudio {
        dictation_id: id.into(),
        pcm: to_pcm(&vec![0.; samples]),
    };
    let (tab, _) = host.attach(Principal::Full);
    tab.subscribe(Subscription::new(Topic::Dictation {
        dictation_id: "theirs".into(),
    }))
    .unwrap();
    let (sender, updates) = async_channel::unbounded();
    let mut mine = HostSpeech::new(host.link.clone()).start(sender).unwrap();
    mine.hear(&[0.; 3]);
    tab.command_blocking(audio("theirs", 7)).unwrap();
    host.cmd(audio("nobody", 1));
    mine.hear(&[0.; 2]);
    mine.finish();
    assert_eq!(
        [
            updates.recv_blocking().unwrap(),
            updates.recv_blocking().unwrap()
        ],
        [
            DictationUpdate::Phrase("5".into()),
            DictationUpdate::Finished
        ]
    );

    drop(mine);
    assert_eq!(ended.recv_blocking(), Ok(5));
    tab.close();
    assert_eq!(ended.recv_blocking(), Ok(7));
}
