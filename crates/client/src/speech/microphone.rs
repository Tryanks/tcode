use std::{
    future::Future,
    pin::Pin,
    rc::Rc,
    sync::Arc,
    task::{Context, Poll},
};

use async_channel::{Receiver, Sender};

use super::{
    Capture, Microphone, Opening, SpeechError, SpeechEvent, SpeechRecognizer, SpeechSession,
    Transcriber, Transcription, Unavailable, VoiceRecorder, level::LevelMeter, recording_seconds,
    resample::Resampler, to_pcm, wav,
};

pub struct MicrophoneRecognizer {
    microphone: Rc<dyn Microphone>,
    transcriber: Arc<dyn Transcriber>,
}

impl MicrophoneRecognizer {
    pub fn new(microphone: Rc<dyn Microphone>, transcriber: Arc<dyn Transcriber>) -> Self {
        Self {
            microphone,
            transcriber,
        }
    }
}

impl SpeechRecognizer for MicrophoneRecognizer {
    fn availability(&self, _: &str) -> Result<(), Unavailable> {
        self.microphone.availability()
    }

    fn start(
        &self,
        _: &str,
        events: Sender<SpeechEvent>,
    ) -> Result<Box<dyn SpeechSession>, SpeechError> {
        let (sender, updates) = async_channel::unbounded();
        let transcription = self.transcriber.start(sender)?;
        let (stop, stopped) = async_channel::bounded(1);
        let opening = self.microphone.open();
        Ok(Box::new(Session {
            stop,
            recording: Box::pin(async move {
                let recording = async {
                    if let Err(error) = record(opening, transcription, stopped, &events).await {
                        let _ = events.try_send(SpeechEvent::Error(error));
                    }
                };
                let reporting = async {
                    while let Ok(update) = updates.recv().await {
                        let _ = events.try_send(update.into());
                    }
                };
                futures_lite::future::or(recording, reporting).await;
            }),
        }))
    }
}

pub struct MicrophoneRecorder(Rc<dyn Microphone>);

impl MicrophoneRecorder {
    pub fn new(microphone: impl Microphone + 'static) -> Self {
        Self(Rc::new(microphone))
    }
}

impl VoiceRecorder for MicrophoneRecorder {
    fn availability(&self) -> Result<(), Unavailable> {
        self.0.availability()
    }

    fn start(
        &self,
        max_bytes: u64,
        events: Sender<SpeechEvent>,
    ) -> Result<Box<dyn SpeechSession>, SpeechError> {
        let (stop, stopped) = async_channel::bounded(1);
        let opening = self.0.open();
        let take = Take {
            pcm: Vec::new(),
            max_pcm: (recording_seconds(max_bytes) * super::PCM_BYTES_PER_SECOND) as usize,
            events: events.clone(),
        };
        Ok(Box::new(Session {
            stop,
            recording: Box::pin(async move {
                if let Err(error) = record(opening, Box::new(take), stopped, &events).await {
                    let _ = events.try_send(SpeechEvent::Error(error));
                }
            }),
        }))
    }
}

struct Take {
    pcm: Vec<u8>,
    max_pcm: usize,
    events: Sender<SpeechEvent>,
}

impl Take {
    fn deliver(&mut self) {
        let pcm = std::mem::take(&mut self.pcm);
        let _ = self.events.try_send(if pcm.is_empty() {
            SpeechEvent::Finished
        } else {
            SpeechEvent::Recorded(wav(&pcm))
        });
    }
}

impl Transcription for Take {
    fn hear(&mut self, samples: &[f32]) {
        self.pcm.extend(to_pcm(samples));
        if self.pcm.len() >= self.max_pcm {
            self.pcm.truncate(self.max_pcm);
            self.deliver();
        }
    }

    fn finish(&mut self) {
        self.deliver();
    }
}

struct Session {
    stop: Sender<()>,
    recording: Pin<Box<dyn Future<Output = ()>>>,
}

impl SpeechSession for Session {
    fn finish(&mut self) {
        let _ = self.stop.try_send(());
    }

    fn poll(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        self.recording.as_mut().poll(cx)
    }
}

async fn record(
    opening: Opening,
    mut transcription: Box<dyn Transcription>,
    stopped: Receiver<()>,
    events: &Sender<SpeechEvent>,
) -> Result<(), SpeechError> {
    let stop = async || {
        let _ = stopped.recv().await;
    };
    let opened = futures_lite::future::or(async { Some(opening.await) }, async {
        stop().await;
        None
    })
    .await;
    if let Some(capture) = opened {
        let Capture {
            sample_rate,
            audio,
            stream,
        } = capture?;
        let mut meter = LevelMeter::new(sample_rate.into());
        let mut resampler = Resampler::new(sample_rate).map_err(SpeechError::Input)?;
        let mut hear = |samples: Vec<f32>| {
            for &sample in &samples {
                if let Some(level) = meter.push(sample) {
                    let _ = events.try_send(SpeechEvent::Level(level));
                }
            }
            transcription.hear(&resampler.push(&samples));
        };
        let _ = events.try_send(SpeechEvent::Ready);
        let heard = async {
            while let Some(Ok(samples)) =
                futures_lite::future::or(async { Some(audio.recv().await) }, async {
                    stop().await;
                    None
                })
                .await
            {
                hear(samples?);
            }
            drop(stream);
            while let Ok(samples) = audio.try_recv() {
                hear(samples?);
            }
            Ok(())
        }
        .await;
        transcription.hear(&resampler.finish());
        if heard.is_err() {
            transcription.finish();
            return heard;
        }
    }
    transcription.finish();
    std::future::pending().await
}
