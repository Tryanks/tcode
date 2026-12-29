use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use tcode_client::speech::SpeechModel;
use tcode_protocol::{SpeechChoice, SpeechModelKind, SpeechModelState, SpeechModelStatus};

#[cfg(not(linked_engine))]
use crate::package::{self, PACKAGE};
use crate::tinyasr;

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
pub(crate) const HOSTS: [&str; 2] = ["https://huggingface.co", "https://hf-mirror.com"];

#[derive(Clone)]
pub struct ModelFiles {
    pub(crate) dir: PathBuf,
}

#[derive(Clone)]
struct Choice {
    model: SpeechModelKind,
    language: String,
    saved: bool,
    models: Vec<SpeechModelKind>,
}

pub(crate) enum Engine {
    SenseVoice,
    TinyAsr {
        recognizer: PathBuf,
        files: [PathBuf; 2],
        language: String,
    },
}

impl ModelFiles {
    fn sense_voice(&self) -> PathBuf {
        self.dir.join("sense-voice-small")
    }

    pub(crate) fn recognizer(&self) -> PathBuf {
        self.sense_voice().join(RECOGNIZER.name)
    }

    pub(crate) fn speech_detector(&self) -> PathBuf {
        self.sense_voice().join(SPEECH_DETECTOR.name)
    }

    #[cfg(not(linked_engine))]
    pub(crate) fn engine(&self) -> PathBuf {
        self.dir.join("engine")
    }

    fn tinyasr(&self) -> tinyasr::Files {
        tinyasr::Files::new(self.dir.join("tinyasr"))
    }

    fn choice_file(&self) -> PathBuf {
        self.dir.join("choice.json")
    }

    fn models() -> Vec<SpeechModelKind> {
        #[cfg(linked_engine)]
        let sense_voice = true;
        #[cfg(not(linked_engine))]
        let sense_voice = PACKAGE.is_some();
        [
            (tinyasr::RECOGNIZER.is_some(), SpeechModelKind::TinyAsr),
            (sense_voice, SpeechModelKind::SenseVoiceSmall),
        ]
        .into_iter()
        .filter_map(|(runs, model)| runs.then_some(model))
        .collect()
    }

    fn choice(&self, language: &str) -> Option<Choice> {
        let models = Self::models();
        let saved = std::fs::read(self.choice_file())
            .ok()
            .and_then(|saved| serde_json::from_slice::<serde_json::Value>(&saved).ok());
        let saved_model = saved
            .as_ref()
            .and_then(|saved| serde_json::from_value(saved["model"].clone()).ok())
            .filter(|model| models.contains(model));
        let downloaded = (self.sense_voice().exists()
            && models.contains(&SpeechModelKind::SenseVoiceSmall))
        .then_some(SpeechModelKind::SenseVoiceSmall);
        let model = saved_model.or(downloaded).or(models.first().copied())?;
        let saved_language = saved
            .as_ref()
            .and_then(|saved| saved["language"].as_str())
            .filter(|language| tinyasr::knows(language));
        Some(Choice {
            model,
            language: saved_language.unwrap_or(language).to_owned(),
            saved: saved_model.is_some() && saved_language.is_some(),
            models,
        })
    }

    fn save(&self, model: SpeechModelKind, language: &str) -> Result<(), String> {
        let unwritable = |error| format!("could not write {}: {error}", self.dir.display());
        std::fs::create_dir_all(&self.dir).map_err(unwritable)?;
        let choice = serde_json::json!({ "model": model, "language": language });
        std::fs::write(self.choice_file(), choice.to_string()).map_err(unwritable)
    }

    fn look(&self, choice: Option<&Choice>) -> (SpeechModelState, u64) {
        match choice {
            None => (SpeechModelState::Unsupported, 0),
            Some(choice) if choice.model == SpeechModelKind::TinyAsr => {
                let files = self.tinyasr();
                match files.installed(&choice.language) {
                    true => (SpeechModelState::Ready, files.on_disk()),
                    false => (SpeechModelState::Absent, files.missing(&choice.language)),
                }
            }
            Some(_) => self.look_sense_voice(),
        }
    }

    fn look_sense_voice(&self) -> (SpeechModelState, u64) {
        let missing: u64 = FILES
            .iter()
            .filter(|file| !self.sense_voice().join(file.name).exists())
            .map(|file| file.size)
            .sum();
        #[cfg(not(linked_engine))]
        let (missing, on_disk) = match PACKAGE {
            None => return (SpeechModelState::Unsupported, 0),
            Some(_) if package::installed(&self.engine()) => {
                let engine: u64 = std::fs::read_dir(self.engine())
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|entry| entry.metadata().ok())
                    .map(|metadata| metadata.len())
                    .sum();
                (missing, SIZE + engine)
            }
            Some(package) => (missing + package.size(), 0),
        };
        #[cfg(linked_engine)]
        let on_disk = SIZE;
        match missing {
            0 => (SpeechModelState::Ready, on_disk),
            missing => (SpeechModelState::Absent, missing),
        }
    }

    fn remove(&self, model: SpeechModelKind) -> std::io::Result<()> {
        let gone = |removed: std::io::Result<()>| match removed {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
        match model {
            SpeechModelKind::TinyAsr => gone(std::fs::remove_dir_all(self.tinyasr().dir())),
            SpeechModelKind::SenseVoiceSmall => {
                gone(std::fs::remove_dir_all(self.sense_voice()))?;
                #[cfg(not(linked_engine))]
                gone(std::fs::remove_dir_all(self.engine()))?;
                Ok(())
            }
        }
    }

    fn remove_partial(&self, model: SpeechModelKind) {
        match model {
            SpeechModelKind::TinyAsr => self.tinyasr().remove_partial(),
            SpeechModelKind::SenseVoiceSmall => {
                let _ = self.remove(model);
                for archive in ["engine.zip", "engine.tar.gz"] {
                    let _ = std::fs::remove_file(self.dir.join(archive));
                }
                let _ = std::fs::remove_dir_all(self.dir.join("engine.part"));
            }
        }
    }
}

#[derive(Clone)]
pub struct ModelStore(Arc<Shared>);

struct Shared {
    files: ModelFiles,
    language: &'static str,
    held: Mutex<Held>,
    watchers: Mutex<Vec<async_channel::Sender<()>>>,
}

struct Held {
    choice: Option<Choice>,
    state: SpeechModelState,
    size: u64,
    error: Option<String>,
    download: Option<Arc<()>>,
}

impl ModelStore {
    pub fn new(data_dir: &Path, interface_language: &str) -> Self {
        let files = ModelFiles {
            dir: data_dir.join("speech"),
        };
        let language = tinyasr::language_for(interface_language);
        let choice = files.choice(language);
        let (state, size) = files.look(choice.as_ref());
        Self(Arc::new(Shared {
            held: Mutex::new(Held {
                choice,
                state,
                size,
                error: None,
                download: None,
            }),
            files,
            language,
            watchers: Mutex::default(),
        }))
    }

    pub(crate) fn files(&self) -> &ModelFiles {
        &self.0.files
    }

    pub(crate) fn engine(&self) -> Engine {
        let held = self.0.held();
        match &held.choice {
            Some(choice) if choice.model == SpeechModelKind::TinyAsr => {
                let files = self.0.files.tinyasr();
                match files.command(&choice.language) {
                    Some((recognizer, files)) => Engine::TinyAsr {
                        recognizer,
                        files,
                        language: choice.language.clone(),
                    },
                    None => Engine::SenseVoice,
                }
            }
            _ => Engine::SenseVoice,
        }
    }
}

impl SpeechModel for ModelStore {
    fn status(&self) -> Option<SpeechModelStatus> {
        let held = self.0.held();
        Some(SpeechModelStatus {
            state: held.state,
            size: held.size,
            error: held.error.clone(),
            choice: held.choice.as_ref().map(|choice| SpeechChoice {
                model: choice.model,
                language: choice.language.clone(),
                models: choice.models.clone(),
            }),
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
                if let Some(choice) = &held.choice {
                    self.0.files.remove_partial(choice.model);
                }
                self.0.look(held);
            }
        });
    }

    fn delete(&self) {
        self.0.change(|held| {
            if held.state == SpeechModelState::Ready
                && let Some(choice) = &held.choice
            {
                let deleted = self.0.files.remove(choice.model);
                held.error = deleted.err().map(|error| error.to_string());
                self.0.look(held);
            }
        });
    }

    fn choose(&self, model: SpeechModelKind, language: &str) {
        self.0.change(|held| {
            if !ModelFiles::models().contains(&model) || !tinyasr::knows(language) {
                held.error = Some(format!(
                    "this machine cannot recognize {language} with {model:?}"
                ));
                return;
            }
            if let Some(choice) = &held.choice
                && held.download.take().is_some()
            {
                self.0.files.remove_partial(choice.model);
            }
            held.error = self.0.files.save(model, language).err();
            self.0.look(held);
        });
    }
}

impl Shared {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap()
    }

    fn look(&self, held: &mut Held) {
        held.choice = self.files.choice(self.language);
        (held.state, held.size) = self.files.look(held.choice.as_ref());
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
                self.look(held);
                held.error = fetched.err();
            }
        });
    }

    fn fetch(&self, download: &Arc<()>) -> Result<(), String> {
        let Some(choice) = self.held().choice.clone() else {
            return Ok(());
        };
        if !choice.saved {
            self.files.save(choice.model, &choice.language)?;
        }
        let keep = |keep: &dyn Fn() -> std::io::Result<()>| {
            let held = self.held();
            match held.wants(download) {
                true => keep().map_err(|error| {
                    format!("could not write {}: {error}", self.files.dir.display())
                }),
                false => Ok(()),
            }
        };
        match choice.model {
            SpeechModelKind::TinyAsr => self.files.tinyasr().fetch(
                &choice.language,
                |more| {
                    self.change(|held| {
                        if held.wants(download) {
                            held.size += more;
                        }
                    })
                },
                |done| self.progress(download, done),
                keep,
            ),
            SpeechModelKind::SenseVoiceSmall => self.fetch_sense_voice(download, keep),
        }
    }

    fn fetch_sense_voice(
        &self,
        download: &Arc<()>,
        keep: impl Fn(&dyn Fn() -> std::io::Result<()>) -> Result<(), String>,
    ) -> Result<(), String> {
        let unwritable = |error| format!("could not write {}: {error}", self.files.dir.display());
        let model = self.files.sense_voice();
        std::fs::create_dir_all(&model).map_err(unwritable)?;
        let mut before = 0;
        for file in FILES {
            let to = model.join(file.name);
            if !to.exists() {
                let part = model.join(format!("{}.part", file.name));
                let urls = HOSTS.map(|host| {
                    format!(
                        "{host}/{}/resolve/{}/{}",
                        file.repository, file.revision, file.name
                    )
                });
                let progress = |done| self.progress(download, before + done);
                tcode_services::download::fetch(&urls, file.size, file.sha256, &part, progress)?;
                keep(&|| std::fs::rename(&part, &to))?;
                before += file.size;
            }
        }
        #[cfg(not(linked_engine))]
        if let Some(package) = PACKAGE
            && !package::installed(&self.files.engine())
        {
            let progress = |done| self.progress(download, before + done);
            let unpacked = package.fetch(&self.files.dir, progress)?;
            let engine = self.files.engine();
            keep(&|| {
                if engine.exists() {
                    std::fs::remove_dir_all(&engine)?;
                }
                std::fs::rename(&unpacked, &engine)
            })?;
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
        let size = held.size;
        drop(held);
        if now.abs_diff(done) >= size / 1000 {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(tinyasr_recognizer)]
    fn chosen(data_dir: &Path) -> Option<SpeechChoice> {
        ModelStore::new(data_dir, "zh-CN").status()?.choice
    }

    #[cfg(tinyasr_recognizer)]
    #[test]
    fn a_device_that_downloaded_sense_voice_keeps_it_and_any_other_starts_on_tinyasr() {
        let root = std::env::temp_dir().join(format!("tcode-speech-choice-{}", std::process::id()));
        let (fresh, upgraded) = (root.join("fresh"), root.join("upgraded"));
        std::fs::create_dir_all(upgraded.join("speech/sense-voice-small")).unwrap();

        let fresh = chosen(&fresh).unwrap();
        assert_eq!(
            (fresh.model, fresh.language.as_str()),
            (SpeechModelKind::TinyAsr, "zh-Hans")
        );
        assert_eq!(
            chosen(&upgraded).unwrap().model,
            SpeechModelKind::SenseVoiceSmall
        );

        ModelStore::new(&upgraded, "en").choose(SpeechModelKind::TinyAsr, "ja");
        let switched = chosen(&upgraded).unwrap();
        assert_eq!(
            (switched.model, switched.language.as_str()),
            (SpeechModelKind::TinyAsr, "ja")
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
