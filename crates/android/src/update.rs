use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tcode_protocol::{TcodeUpdateStatus, UpdateMode, UpdateProgress, UpdateWay};
use tcode_services::version_check::{self as releases, release};

const RECHECK: Duration = Duration::from_secs(12 * 60 * 60);

pub(crate) struct AndroidUpdate {
    shared: Arc<Shared>,
    install: Box<dyn Fn(PathBuf)>,
}

struct Shared {
    dir: PathBuf,
    status: Mutex<TcodeUpdateStatus>,
    apk: Mutex<Option<(String, PathBuf)>>,
    watchers: Mutex<Vec<async_channel::Sender<()>>>,
}

impl AndroidUpdate {
    pub(crate) fn start(data_dir: PathBuf, install: impl Fn(PathBuf) + 'static) -> Self {
        let released = option_env!("TCODE_BUILD_VERSION").is_some();
        let shared = Arc::new(Shared {
            dir: data_dir.join("updates"),
            status: Mutex::new(TcodeUpdateStatus {
                current: tcode_protocol::app_version().into(),
                way: UpdateWay::new(if released {
                    UpdateMode::InPlace
                } else {
                    UpdateMode::NotifyOnly
                }),
                ..TcodeUpdateStatus::default()
            }),
            apk: Mutex::new(None),
            watchers: Mutex::new(Vec::new()),
        });
        if released {
            let checking = shared.clone();
            std::thread::spawn(move || {
                loop {
                    checking.check();
                    std::thread::sleep(RECHECK);
                }
            });
        }
        Self {
            shared,
            install: Box::new(install),
        }
    }
}

impl Shared {
    fn change(&self, edit: impl FnOnce(&mut TcodeUpdateStatus)) {
        edit(&mut self.status.lock().unwrap());
        self.watchers.lock().unwrap().retain(|watcher| {
            !matches!(
                watcher.try_send(()),
                Err(async_channel::TrySendError::Closed(_))
            )
        });
    }

    fn check(&self) {
        let mut already = false;
        self.change(|status| already = std::mem::replace(&mut status.checking, true));
        if already {
            return;
        }
        let current = self.status.lock().unwrap().current.clone();
        let json = release::latest_json();
        let assessment = releases::check(&current, json.as_deref().map_err(String::as_str));
        self.change(|status| {
            status.checking = false;
            status.check_error = assessment.failure.clone();
            if status.check_error.is_some() {
                return;
            }
            status.checked_at = Some(tcode_services::store::now_secs());
            status.latest = assessment.latest.clone();
            status.release_url = assessment.release_url.clone();
            status.update_available = assessment.update_available;
        });
        if let (true, Some(version)) = (assessment.update_available, assessment.latest) {
            self.download(&version);
        }
    }

    fn download(&self, version: &str) {
        let downloading = self
            .status
            .lock()
            .unwrap()
            .progress
            .as_ref()
            .is_some_and(|progress| progress.is(UpdateProgress::DOWNLOADING));
        let have = self
            .apk
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|(staged, _)| staged == version);
        if downloading || have {
            return;
        }
        self.change(|status| {
            status.progress = Some(UpdateProgress::new(UpdateProgress::DOWNLOADING))
        });
        let fetched = std::fs::create_dir_all(&self.dir)
            .map_err(|error| format!("could not create {}: {error}", self.dir.display()))
            .and_then(|()| {
                let mut reported = 0u64;
                release::fetch_asset(
                    version,
                    &format!("tcode-{version}-android-arm64.apk"),
                    &self.dir,
                    |done, total| {
                        if done - reported >= total / 100 || done == total {
                            reported = done;
                            self.change(|status| {
                                if let Some(progress) = status.progress.as_mut() {
                                    progress.done = Some(done);
                                    progress.total = Some(total);
                                }
                            });
                        }
                    },
                )
            });
        match fetched {
            Ok(apk) => {
                for stale in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
                    if stale.path() != apk {
                        let _ = std::fs::remove_file(stale.path());
                    }
                }
                *self.apk.lock().unwrap() = Some((version.to_owned(), apk));
                self.change(|status| {
                    status.progress = Some(UpdateProgress::new(UpdateProgress::READY));
                });
            }
            Err(error) => self.change(|status| {
                status.progress = Some(UpdateProgress {
                    error: Some(error),
                    ..UpdateProgress::new(UpdateProgress::FAILED)
                });
            }),
        }
    }
}

impl tcode_client::host::AppUpdate for AndroidUpdate {
    fn status(&self) -> TcodeUpdateStatus {
        self.shared.status.lock().unwrap().clone()
    }

    fn changes(&self) -> async_channel::Receiver<()> {
        let (sender, receiver) = async_channel::bounded(1);
        self.shared.watchers.lock().unwrap().push(sender);
        receiver
    }

    fn check(&self) {
        let shared = self.shared.clone();
        std::thread::spawn(move || shared.check());
    }

    fn download(&self) {
        let status = self.status();
        if let (true, Some(version)) = (status.update_available, status.latest) {
            let shared = self.shared.clone();
            std::thread::spawn(move || shared.download(&version));
        }
    }

    fn install(&self) {
        if let Some((_, apk)) = self.shared.apk.lock().unwrap().clone() {
            (self.install)(apk);
        }
    }
}
