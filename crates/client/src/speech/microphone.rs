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
    Transcriber, Transcription, Unavailable, level::LevelMeter, resample::Resampler,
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
        transcription.hear(&resampler.finish());
    }
    transcription.finish();
    std::future::pending().await
}
