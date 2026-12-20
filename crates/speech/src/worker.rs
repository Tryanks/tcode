use std::io::{Read as _, Write as _};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_channel::{Receiver, Sender};
use smol::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use smol::stream::StreamExt as _;
use tcode_client::speech::{SpeechError, Transcriber, Transcription, from_pcm, to_pcm};
use tcode_protocol::DictationUpdate;

use crate::engine::{self, Backend, Heard};
use crate::model::{ModelFiles, ModelStore};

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
        let mut command =
            tcode_services::process::async_command(std::env::current_exe().map_err(unstartable)?);
        command.arg(COMMAND).arg(&self.model.files().dir);
        if self.gpu_failed.load(Ordering::Relaxed) {
            command.arg(ON_CPU);
        }
        let child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(unstartable)?;
        let (audio, heard) = async_channel::unbounded();
        Ok(Box::new(Recording {
            audio: Some(audio),
            _working: smol::spawn(attend(child, heard, updates, self.gpu_failed.clone())),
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

async fn attend(
    mut child: smol::process::Child,
    heard: Receiver<Vec<f32>>,
    updates: Sender<DictationUpdate>,
    gpu_failed: Arc<AtomicBool>,
) {
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return;
    };
    let speaking = async move {
        while let Ok(samples) = heard.recv().await {
            if stdin.write_all(&to_pcm(&samples)).await.is_err() {
                break;
            }
        }
        drop(stdin);
        std::future::pending().await
    };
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

pub fn run() {
    transcribe_cpp::init_logging();
    let mut args = std::env::args_os().skip(2);
    let dir = args.next().unwrap_or_default().into();
    let backend = if args.next().is_some_and(|backend| backend == ON_CPU) {
        #[cfg(all(feature = "vulkan", any(target_os = "linux", target_os = "windows")))]
        crate::vulkan::keep_unloaded();
        Backend::Cpu
    } else {
        Backend::Auto
    };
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
    if let Err(error) = engine::transcribe(&ModelFiles { dir }, backend, &audio, tell) {
        tell(DictationUpdate::Failed(error.to_string()));
    }
}
