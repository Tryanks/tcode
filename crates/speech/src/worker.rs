use std::io::{Read as _, Write as _};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_channel::{Receiver, Sender};
use smol::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use smol::stream::StreamExt as _;
use tcode_client::speech::{SpeechError, Transcriber, Transcription, from_pcm, to_pcm};
use tcode_protocol::DictationUpdate;

use crate::engine::{self, Heard};
use crate::model::{Engine, ModelFiles, ModelStore};
use crate::tinyasr;

pub const COMMAND: &str = "speech-worker";
const ON_CPU: &str = "cpu";

pub struct WorkerTranscriber {
    model: ModelStore,
    gpu_failed: Arc<AtomicBool>,
}

impl WorkerTranscriber {
    pub fn new(model: ModelStore) -> Self {
        Self {
            model,
            gpu_failed: Arc::default(),
        }
    }
}

impl Transcriber for WorkerTranscriber {
    fn start(
        &self,
        updates: Sender<DictationUpdate>,
    ) -> Result<Box<dyn Transcription>, SpeechError> {
        let unstartable = |error: std::io::Error| SpeechError::Recognizer(error.to_string());
        let engine = self.model.engine();
        let mut command = match &engine {
            Engine::SenseVoice => {
                let mut command = tcode_services::process::async_command(
                    std::env::current_exe().map_err(unstartable)?,
                );
                command.arg(COMMAND).arg(&self.model.files().dir);
                if self.gpu_failed.load(Ordering::Relaxed) {
                    command.arg(ON_CPU);
                }
                command
            }
            Engine::TinyAsr {
                recognizer,
                files,
                language,
            } => {
                let mut command = tcode_services::process::async_command(recognizer);
                command.args(files).arg(language);
                command
            }
        };
        let child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(unstartable)?;
        let (audio, heard) = async_channel::unbounded();
        let working = match engine {
            Engine::SenseVoice => {
                smol::spawn(attend(child, heard, updates, self.gpu_failed.clone()))
            }
            Engine::TinyAsr { .. } => smol::spawn(attend_tinyasr(child, heard, updates)),
        };
        Ok(Box::new(Recording {
            audio: Some(audio),
            _working: working,
        }))
    }
}

struct Recording {
    audio: Option<Sender<Vec<f32>>>,
    _working: smol::Task<()>,
}

impl Transcription for Recording {
    fn hear(&mut self, samples: &[f32]) {
        if let Some(audio) = &self.audio {
            let _ = audio.try_send(samples.to_vec());
        }
    }

    fn finish(&mut self) {
        self.audio = None;
    }
}

async fn speak(stdin: Option<smol::process::ChildStdin>, heard: Receiver<Vec<f32>>) -> bool {
    if let Some(mut stdin) = stdin {
        while let Ok(samples) = heard.recv().await {
            if stdin.write_all(&to_pcm(&samples)).await.is_err() {
                break;
            }
        }
    }
    std::future::pending().await
}

async fn attend(
    mut child: smol::process::Child,
    heard: Receiver<Vec<f32>>,
    updates: Sender<DictationUpdate>,
    gpu_failed: Arc<AtomicBool>,
) {
    let Some(stdout) = child.stdout.take() else {
        return;
    };
    let speaking = speak(child.stdin.take(), heard);
    let reporting = async {
        let mut lines = BufReader::new(stdout).lines();
        while let Some(Ok(line)) = lines.next().await {
            let Ok(update) = serde_json::from_str(&line) else {
                continue;
            };
            let last = matches!(
                update,
                DictationUpdate::Finished | DictationUpdate::Failed(_)
            );
            let _ = updates.try_send(update);
            if last {
                return true;
            }
        }
        false
    };
    if !smol::future::or(speaking, reporting).await {
        gpu_failed.store(true, Ordering::Relaxed);
        let ended = match child.status().await {
            Ok(status) => status.to_string(),
            Err(error) => error.to_string(),
        };
        let _ = updates.try_send(DictationUpdate::Failed(format!(
            "the recognizer stopped ({ended}); it will run without the GPU from now on"
        )));
    }
}

async fn attend_tinyasr(
    mut child: smol::process::Child,
    heard: Receiver<Vec<f32>>,
    updates: Sender<DictationUpdate>,
) {
    let Some(stdout) = child.stdout.take() else {
        return;
    };
    let speaking = speak(child.stdin.take(), heard);
    let reporting = async {
        let mut lines = BufReader::new(stdout).lines();
        let mut heard = tinyasr::Heard::default();
        while let Some(Ok(line)) = lines.next().await {
            if let Some(update) = heard.line(&line) {
                let failed = matches!(update, DictationUpdate::Failed(_));
                let _ = updates.try_send(update);
                if failed {
                    return true;
                }
            }
        }
        false
    };
    if smol::future::or(speaking, reporting).await {
        return;
    }
    let update = match child.status().await {
        Ok(status) if status.success() => DictationUpdate::Finished,
        Ok(status) => DictationUpdate::Failed(format!("the recognizer stopped ({status})")),
        Err(error) => DictationUpdate::Failed(format!("the recognizer stopped ({error})")),
    };
    let _ = updates.try_send(update);
}

pub fn run() {
    let mut args = std::env::args_os().skip(2);
    let dir = args.next().unwrap_or_default().into();
    let gpu = !args.next().is_some_and(|backend| backend == ON_CPU);
    let (sender, audio) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        loop {
            let mut pcm = Vec::new();
            match stdin.by_ref().take(1024).read_to_end(&mut pcm) {
                Ok(1..) if sender.send(Heard::Audio(from_pcm(&pcm))).is_ok() => {}
                _ => break,
            }
        }
        let _ = sender.send(Heard::End);
    });
    let tell = |update: DictationUpdate| {
        let mut stdout = std::io::stdout().lock();
        let _ = serde_json::to_writer(&mut stdout, &update);
        let _ = stdout.write_all(b"\n");
        let _ = stdout.flush();
    };
    if let Err(error) = engine::transcribe(&ModelFiles { dir }, gpu, &audio, tell) {
        tell(DictationUpdate::Failed(error));
    }
}
