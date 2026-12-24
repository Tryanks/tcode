use std::io::Read as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tcode_protocol::{TcodeUpdateStatus, UpdateMode, UpdateWay};

const LATEST: &str = "https://api.github.com/repos/Tryanks/tcode/releases/latest";
const RECHECK: Duration = Duration::from_secs(12 * 60 * 60);

#[derive(serde::Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
}

pub(crate) struct IosUpdate(Arc<Shared>);

struct Shared {
    status: Mutex<TcodeUpdateStatus>,
    watchers: Mutex<Vec<async_channel::Sender<()>>>,
}

impl IosUpdate {
    pub(crate) fn start() -> Option<Self> {
        option_env!("TCODE_BUILD_VERSION")?;
        let shared = Arc::new(Shared {
            status: Mutex::new(TcodeUpdateStatus {
                current: tcode_protocol::app_version().into(),
                way: UpdateWay::new(UpdateMode::DownloadOnly),
                ..TcodeUpdateStatus::default()
            }),
            watchers: Mutex::new(Vec::new()),
        });
        let checking = shared.clone();
        std::thread::spawn(move || {
            loop {
                checking.check();
                std::thread::sleep(RECHECK);
            }
        });
        Some(Self(shared))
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
        if !already {
            self.record(latest());
        }
    }

    fn record(&self, found: Result<Release, String>) {
        self.change(|status| {
            status.checking = false;
            match found {
                Ok(release) => {
                    status.update_available =
                        tcode_protocol::is_newer(&release.tag_name, &status.current);
                    status.latest = Some(release.tag_name.trim_start_matches('v').to_owned());
                    status.release_url = Some(release.html_url);
                    status.checked_at = Some(tcode_core::project::now_secs());
                    status.check_error = None;
                }
                Err(error) => status.check_error = Some(error),
            }
        });
    }
}

fn latest() -> Result<Release, String> {
    let mut body = Vec::new();
    let mut config = ureq::get(LATEST)
        .header("User-Agent", "tcode")
        .config()
        .timeout_global(Some(Duration::from_secs(30)));
    if let Some(proxy) = tcode_core::proxy::configured() {
        let parsed = ureq::Proxy::new(&proxy)
            .map_err(|error| format!("could not use network proxy {proxy}: {error}"))?;
        config = config.proxy(Some(parsed));
    }
    config
        .build()
        .call()
        .map_err(|error| error.to_string())?
        .into_body()
        .into_reader()
        .take(1 << 20)
        .read_to_end(&mut body)
        .map_err(|error| error.to_string())?;
    serde_json::from_slice(&body).map_err(|error| error.to_string())
}

impl tcode_client::host::AppUpdate for IosUpdate {
    fn status(&self) -> TcodeUpdateStatus {
        self.0.status.lock().unwrap().clone()
    }

    fn changes(&self) -> async_channel::Receiver<()> {
        let (sender, receiver) = async_channel::bounded(1);
        self.0.watchers.lock().unwrap().push(sender);
        receiver
    }

    fn check(&self) {
        let shared = self.0.clone();
        std::thread::spawn(move || shared.check());
    }
}
