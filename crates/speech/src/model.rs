use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use tcode_client::speech::SpeechModel;
use tcode_protocol::{SpeechModelState, SpeechModelStatus};

struct Published {
    repository: &'static str,
    revision: &'static str,
    name: &'static str,
    size: u64,
    sha256: &'static str,
}

const RECOGNIZER: Published = Published {
    repository: "handy-computer/SenseVoiceSmall-gguf",
    revision: "ff8f085a8fa2e5ccae0e849ef19ebc6dc18e608b",
    name: "SenseVoiceSmall-Q8_0.gguf",
    size: 252_684_608,
    sha256: "6c759ee4c9748c9b3f7a5a60ca74f0f7e685fb9d45d1378fce7cfd62f59adf29",
};
const SPEECH_DETECTOR: Published = Published {
    repository: "handy-computer/silero-vad-v6.2-gguf",
    revision: "a9b2d61c20ae4ddf3644edb34969e8185a485448",
    name: "silero-vad-v6.2-F32.gguf",
    size: 1_241_056,
    sha256: "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6",
};
const FILES: [Published; 2] = [SPEECH_DETECTOR, RECOGNIZER];
const SIZE: u64 = RECOGNIZER.size + SPEECH_DETECTOR.size;
const HOSTS: [&str; 2] = ["https://huggingface.co", "https://hf-mirror.com"];

#[derive(Clone)]
pub struct ModelFiles {
    pub(crate) dir: PathBuf,
}

impl ModelFiles {
    pub(crate) fn recognizer(&self) -> PathBuf {
        self.dir.join(RECOGNIZER.name)
    }

    pub(crate) fn speech_detector(&self) -> PathBuf {
        self.dir.join(SPEECH_DETECTOR.name)
    }

    fn state(&self) -> SpeechModelState {
        if !runs_here() {
            SpeechModelState::Unsupported
        } else if self.recognizer().exists() && self.speech_detector().exists() {
            SpeechModelState::Ready
        } else {
            SpeechModelState::Absent
        }
    }
}

#[cfg(target_arch = "x86_64")]
fn runs_here() -> bool {
    is_x86_feature_detected!("avx2")
        && is_x86_feature_detected!("fma")
        && is_x86_feature_detected!("f16c")
        && is_x86_feature_detected!("bmi2")
}

#[cfg(not(target_arch = "x86_64"))]
fn runs_here() -> bool {
    true
}

#[derive(Clone)]
pub struct ModelStore(Arc<Shared>);

struct Shared {
    files: ModelFiles,
    held: Mutex<Held>,
    watchers: Mutex<Vec<async_channel::Sender<()>>>,
}

struct Held {
    state: SpeechModelState,
    error: Option<String>,
    download: Option<Arc<()>>,
}

impl ModelStore {
    pub fn new(data_dir: &Path) -> Self {
        let files = ModelFiles {
            dir: data_dir.join("speech").join("sense-voice-small"),
        };
        Self(Arc::new(Shared {
            held: Mutex::new(Held {
                state: files.state(),
                error: None,
                download: None,
            }),
            files,
            watchers: Mutex::default(),
        }))
    }

    pub(crate) fn files(&self) -> &ModelFiles {
        &self.0.files
    }
}

impl SpeechModel for ModelStore {
    fn status(&self) -> Option<SpeechModelStatus> {
        let held = self.0.held();
        Some(SpeechModelStatus {
            state: held.state,
            size: SIZE,
            error: held.error.clone(),
        })
    }

    fn changes(&self) -> async_channel::Receiver<()> {
        let (sender, receiver) = async_channel::bounded(1);
        self.0.watchers.lock().unwrap().push(sender);
        receiver
    }

    fn download(&self) {
        let download = Arc::new(());
        let start = self.0.change(|held| {
            let start = held.state == SpeechModelState::Absent;
            if start {
                held.state = SpeechModelState::Downloading { done: 0 };
                held.error = None;
                held.download = Some(download.clone());
            }
            start
        });
        if start {
            let shared = self.0.clone();
            std::thread::spawn(move || shared.download(&download));
        }
    }

    fn cancel_download(&self) {
        self.0.change(|held| {
            if held.download.take().is_some() {
                held.state = SpeechModelState::Absent;
                let _ = std::fs::remove_dir_all(&self.0.files.dir);
            }
        });
    }

    fn delete(&self) {
        self.0.change(|held| {
            if held.state == SpeechModelState::Ready {
                let deleted = std::fs::remove_dir_all(&self.0.files.dir);
                held.error = deleted.err().map(|error| error.to_string());
                held.state = self.0.files.state();
            }
        });
    }
}

impl Shared {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap()
    }

    fn change<T>(&self, change: impl FnOnce(&mut Held) -> T) -> T {
        let changed = change(&mut self.held());
        self.watchers.lock().unwrap().retain(|watcher| {
            !matches!(
                watcher.try_send(()),
                Err(async_channel::TrySendError::Closed(()))
            )
        });
        changed
    }

    fn download(&self, download: &Arc<()>) {
        let fetched = self.fetch(download);
        self.change(|held| {
            if held.wants(download) {
                held.download = None;
                held.state = self.files.state();
                held.error = fetched.err();
            }
        });
    }

    fn fetch(&self, download: &Arc<()>) -> Result<(), String> {
        let dir = &self.files.dir;
        let unwritable = |error| format!("could not write {}: {error}", dir.display());
        std::fs::create_dir_all(dir).map_err(unwritable)?;
        let mut before = 0;
        for file in FILES {
            let to = dir.join(file.name);
            if !to.exists() {
                let part = dir.join(format!("{}.part", file.name));
                let urls = HOSTS.map(|host| {
                    format!(
                        "{host}/{}/resolve/{}/{}",
                        file.repository, file.revision, file.name
                    )
                });
                let progress = |done| self.progress(download, before + done);
                tcode_services::download::fetch(&urls, file.size, file.sha256, &part, progress)?;
                let held = self.held();
                if held.wants(download) {
                    std::fs::rename(&part, &to).map_err(unwritable)?;
                }
            }
            before += file.size;
        }
        Ok(())
    }

    fn progress(&self, download: &Arc<()>, now: u64) -> bool {
        let held = self.held();
        if !held.wants(download) {
            return false;
        }
        let SpeechModelState::Downloading { done } = held.state else {
            return false;
        };
        drop(held);
        if now.abs_diff(done) >= SIZE / 1000 {
            self.change(|held| {
                if held.wants(download) {
                    held.state = SpeechModelState::Downloading { done: now };
                }
            });
        }
        true
    }
}

impl Held {
    fn wants(&self, download: &Arc<()>) -> bool {
        self.download
            .as_ref()
            .is_some_and(|wanted| Arc::ptr_eq(wanted, download))
    }
}
