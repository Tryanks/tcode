use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tcode_client::machines::MachineStanding;
use tcode_core::control::Reach;
use tcode_protocol::{
    MachineRoles, Principal, UpdateMode, UpdateProgress, UpdateReply, UpdateRequest, UpdateWay,
};
use tcode_services::version_check::{apply, install, release};

use super::{AppState, control};
use crate::host::HostCx;

pub use install::Binary;

#[derive(Clone)]
pub struct SelfUpdateHost {
    pub binary: Binary,
    pub restart: Arc<dyn Fn(PathBuf) + Send + Sync>,
}

#[derive(Clone, Default)]
pub(crate) struct UpdateAsker {
    machine: Option<String>,
    groups: Vec<String>,
}

impl UpdateAsker {
    pub(crate) fn of(cx: &HostCx) -> Self {
        Self {
            machine: match &cx.principal {
                Principal::Machine { machine_id, .. } => Some(machine_id.clone()),
                _ => None,
            },
            groups: cx.reach.as_ref().and_then(Reach::limit).unwrap_or_default(),
        }
    }

    pub(super) fn roles(&self, standing: &MachineStanding) -> MachineRoles {
        match &self.machine {
            Some(machine) => standing.roles_in(self.groups.first().map(String::as_str), machine),
            None if self.groups.is_empty() => standing.roles,
            None => standing
                .groups
                .iter()
                .filter(|group| self.groups.contains(&group.id))
                .map(|group| group.roles)
                .reduce(MachineRoles::most_open)
                .unwrap_or_default(),
        }
    }
}

#[derive(Default)]
pub(crate) struct SelfUpdate {
    host: Option<SelfUpdateHost>,
    install: Option<&'static install::SelfInstall>,
    job: Option<Job>,
    failed: Option<(String, UpdateProgress)>,
    delivered: Option<(String, PathBuf)>,
    asked_by: Option<UpdateAsker>,
}

struct Job {
    version: String,
    staged: Option<PathBuf>,
    running: bool,
    apply: Option<When>,
    applied_for: Option<UpdateAsker>,
    applied_here: Option<When>,
    rechecking: bool,
}

impl Job {
    fn ask(&mut self, when: When, asker: Option<UpdateAsker>) {
        self.apply = Some(when);
        if asker.is_none() {
            self.applied_here = Some(when);
        }
        self.applied_for = asker;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    Now,
    Idle,
}

pub fn update_way(binary: Binary) -> UpdateWay {
    install::detect(binary).way.clone()
}

const IDLE_RECHECK: Duration = Duration::from_secs(30);
const RELEASE_CHECK: Duration = Duration::from_secs(6 * 60 * 60);

impl AppState {
    pub(crate) fn attach_self_update(&mut self, host: Option<SelfUpdateHost>, cx: &mut HostCx) {
        let Some(host) = host else {
            return;
        };
        let binary = host.binary;
        self.self_update.host = Some(host);
        cx.unblock_then(
            move || install::detect(binary),
            |state, detected, cx| {
                state.self_update.install = Some(detected);
                state.providers.tcode_update.way = detected.way.clone();
                state.download_available_update(cx);
            },
        );
    }

    pub(crate) fn watch_tcode_releases(&self, cx: &HostCx) {
        let host = cx.clone();
        cx.spawn_detached(async move {
            loop {
                host.clock().timer(RELEASE_CHECK).await;
                let checked =
                    host.enqueue_and_wait(|state, cx| state.check_tcode_release_if_enabled(cx));
                if checked.await.is_err() {
                    return;
                }
            }
        });
    }

    pub(crate) fn self_update_way(&self) -> UpdateWay {
        self.self_update.install.map_or_else(
            || UpdateWay::new(UpdateMode::NotifyOnly),
            |install| install.way.clone(),
        )
    }

    pub(crate) fn update_asked_by(&mut self, asker: Option<UpdateAsker>) {
        self.self_update.asked_by = asker;
    }

    pub(super) fn drop_refused_update(&mut self, standing: &MachineStanding) {
        let Some(job) = self.self_update.job.as_mut() else {
            return;
        };
        let applying = job.running && job.staged.is_some();
        let refused = job
            .applied_for
            .as_ref()
            .is_some_and(|asker| control::update_refusal(asker.roles(standing)).is_some());
        if !refused || job.apply.is_none() || applying {
            return;
        }
        job.apply = job.applied_here;
        job.applied_for = None;
        if job.staged.is_some() && job.apply.is_none() {
            self.providers.tcode_update.progress = Some(UpdateProgress::new(UpdateProgress::READY));
        }
    }

    fn update_mode(&self) -> UpdateMode {
        self.self_update_way().mode()
    }

    pub(super) fn download_available_update(&mut self, cx: &mut HostCx) {
        let status = &self.providers.tcode_update;
        if !status.update_available
            || !matches!(
                self.update_mode(),
                UpdateMode::InPlace | UpdateMode::NeedsElevation
            )
        {
            return;
        }
        if let Some(version) = status.latest.clone()
            && !self
                .self_update
                .job
                .as_ref()
                .is_some_and(|job| job.version != version && job.apply.is_some())
        {
            self.start_update_download(version, None, cx);
        }
    }

    pub(crate) fn download_tcode_update(&mut self, cx: &mut HostCx) {
        self.self_update.failed = None;
        if let Some(version) = self.providers.tcode_update.latest.clone()
            && self.providers.tcode_update.update_available
            && matches!(
                self.update_mode(),
                UpdateMode::InPlace | UpdateMode::NeedsElevation | UpdateMode::DownloadOnly
            )
        {
            self.start_update_download(version, None, cx);
        }
    }

    pub(crate) fn apply_tcode_update(&mut self, idle: bool, cx: &mut HostCx) {
        self.self_update.failed = None;
        self.request_apply(idle, cx);
    }

    fn request_apply(&mut self, idle: bool, cx: &mut HostCx) {
        let when = if idle { When::Idle } else { When::Now };
        if let Some(job) = self.self_update.job.as_mut() {
            job.ask(when, self.self_update.asked_by.clone());
            if job.staged.is_some() {
                self.apply_staged_update(cx);
            }
            return;
        }
        if let Some(version) = self.providers.tcode_update.latest.clone()
            && self.providers.tcode_update.update_available
        {
            self.start_update_download(version, Some(when), cx);
        }
    }

    pub(crate) fn open_tcode_download(&mut self) -> Result<(), String> {
        let path = self
            .providers
            .tcode_update
            .download
            .clone()
            .ok_or("no Tcode download is waiting to be opened")?;
        apply::open(std::path::Path::new(&path))
    }

    pub(crate) fn answer_update_request(
        &mut self,
        request: UpdateRequest,
        cx: &mut HostCx,
    ) -> UpdateReply {
        let current = self.providers.tcode_update.current.clone();
        let this = tcode_protocol::BuildVersion::this_build(self.self_update_way());
        if !tcode_protocol::is_newer(&request.version, &current) {
            return UpdateReply {
                result: UpdateReply::CURRENT.into(),
                version: Some(this),
                ..UpdateReply::default()
            };
        }
        let mode = self.update_mode();
        if !mode.updates_on_request() {
            return UpdateReply {
                version: Some(this),
                ..UpdateReply::refused(mode.name())
            };
        }
        if let Some((version, path)) = &self.self_update.delivered
            && *version == request.version
            && path.exists()
        {
            return UpdateReply {
                result: UpdateReply::STARTED.into(),
                status: Some(UpdateProgress::new(UpdateProgress::DOWNLOADED)),
                version: Some(this),
                ..UpdateReply::default()
            };
        }
        if let Some((_, status)) = self
            .self_update
            .failed
            .take_if(|(version, _)| *version == request.version)
        {
            return UpdateReply {
                status: Some(status),
                version: Some(this),
                ..UpdateReply::refused(UpdateReply::FAILED)
            };
        }
        let when = if request.now() { When::Now } else { When::Idle };
        let same = self
            .self_update
            .job
            .as_ref()
            .is_some_and(|job| job.version == request.version);
        if same {
            self.request_apply(when == When::Idle, cx);
        } else if self.self_update.job.as_ref().is_some_and(|job| job.running) {
            return UpdateReply {
                result: UpdateReply::REFUSED.into(),
                reason: Some("busy".into()),
                status: self.providers.tcode_update.progress.clone(),
                version: Some(this),
            };
        } else {
            self.start_update_download(request.version, Some(when), cx);
        }
        let waiting = self
            .providers
            .tcode_update
            .progress
            .as_ref()
            .is_some_and(|progress| progress.is(UpdateProgress::WAITING));
        UpdateReply {
            result: if waiting {
                UpdateReply::WAITING
            } else {
                UpdateReply::STARTED
            }
            .into(),
            reason: None,
            status: self.providers.tcode_update.progress.clone(),
            version: Some(this),
        }
    }

    fn start_update_download(&mut self, version: String, apply: Option<When>, cx: &mut HostCx) {
        let Some(install) = self.self_update.install else {
            return;
        };
        if let Some(job) = self.self_update.job.as_mut()
            && job.version == version
        {
            if let Some(when) = apply {
                job.ask(when, self.self_update.asked_by.clone());
            }
            if job.staged.is_some() && job.apply.is_some() {
                self.apply_staged_update(cx);
            } else if job.staged.is_some() && !job.running {
                self.providers.tcode_update.progress =
                    Some(UpdateProgress::new(UpdateProgress::READY));
            }
            return;
        }
        if self.self_update.job.as_ref().is_some_and(|job| job.running) {
            return;
        }
        self.self_update.job = Some(Job {
            version: version.clone(),
            staged: None,
            running: true,
            apply,
            applied_for: apply.and(self.self_update.asked_by.clone()),
            applied_here: apply.filter(|_| self.self_update.asked_by.is_none()),
            rechecking: false,
        });
        self.providers.tcode_update.download = None;
        self.providers.tcode_update.progress =
            Some(UpdateProgress::new(UpdateProgress::DOWNLOADING));
        let host = cx.clone();
        let wanted = version.clone();
        let updates = self.store.root().join("updates");
        cx.unblock_then(
            move || fetch(install, &version, &updates, &host),
            move |state, fetched, cx| state.finish_update_download(&wanted, fetched, cx),
        );
    }

    fn finish_update_download(
        &mut self,
        version: &str,
        fetched: Result<PathBuf, String>,
        cx: &mut HostCx,
    ) {
        let download_only = self.update_mode() == UpdateMode::DownloadOnly;
        let Some(job) = self
            .self_update
            .job
            .as_mut()
            .filter(|job| job.version == version)
        else {
            return;
        };
        job.running = false;
        let staged = match fetched {
            Ok(staged) => staged,
            Err(error) => {
                let asked = job.apply.is_some();
                self.self_update.job = None;
                self.fail_update(version, asked, error);
                return;
            }
        };
        if download_only {
            self.self_update.job = None;
            self.providers.tcode_update.download = Some(staged.display().to_string());
            self.self_update.delivered = Some((version.to_owned(), staged));
            self.providers.tcode_update.progress =
                Some(UpdateProgress::new(UpdateProgress::DOWNLOADED));
            return;
        }
        if self.update_mode() == UpdateMode::NeedsElevation
            && cfg!(unix)
            && let Some(target) = self
                .self_update
                .install
                .and_then(|install| install.target.as_ref())
        {
            self.providers.tcode_update.way.command = Some(format!(
                "sudo '{}' --apply-update '{}' '{}'",
                staged.display(),
                staged.display(),
                target.display()
            ));
        }
        let Some(job) = self.self_update.job.as_mut() else {
            return;
        };
        job.staged = Some(staged);
        self.providers.tcode_update.progress = Some(UpdateProgress::new(UpdateProgress::READY));
        if job.apply.is_some() {
            self.apply_staged_update(cx);
        }
    }

    fn fail_update(&mut self, version: &str, asked: bool, error: String) {
        let failed = UpdateProgress {
            error: Some(error),
            ..UpdateProgress::new(UpdateProgress::FAILED)
        };
        self.self_update.failed = asked.then(|| (version.to_owned(), failed.clone()));
        self.providers.tcode_update.progress = Some(failed);
    }

    fn update_blocked_by_work(&self) -> bool {
        self.residents.values().any(|session| {
            session.turn_in_flight
                || session.timeline.turn_running
                || session.background_work() > 0
                || session.delivery_in_flight.is_some()
                || (session.runs()
                    && session
                        .meta
                        .pending_wakes(true)
                        .any(|wake| wake.ends_with_process))
                || session.terminal_workspace.in_use()
        }) || self
            .terminal_workspaces
            .values()
            .any(|workspace| workspace.in_use())
    }

    fn apply_staged_update(&mut self, cx: &mut HostCx) {
        let Some(install) = self.self_update.install else {
            return;
        };
        self.drop_refused_update(&self.standing());
        let Some(job) = self.self_update.job.as_ref() else {
            return;
        };
        let (Some(staged), Some(when), false) = (job.staged.clone(), job.apply, job.running) else {
            return;
        };
        let version = job.version.clone();
        let Some(target) = install.target.clone() else {
            return;
        };
        if when == When::Idle && self.update_blocked_by_work() {
            self.providers.tcode_update.progress =
                Some(UpdateProgress::new(UpdateProgress::WAITING));
            if let Some(job) = self.self_update.job.as_mut()
                && !std::mem::replace(&mut job.rechecking, true)
            {
                let host = cx.clone();
                cx.spawn_detached(async move {
                    host.clock().timer(IDLE_RECHECK).await;
                    host.enqueue(|state, cx| {
                        if let Some(job) = state.self_update.job.as_mut() {
                            job.rechecking = false;
                        }
                        state.apply_staged_update(cx);
                    });
                });
            }
            return;
        }
        if let Some(job) = self.self_update.job.as_mut() {
            job.running = true;
        }
        self.providers.tcode_update.progress = Some(UpdateProgress::new(UpdateProgress::APPLYING));
        let elevated = install.mode() == UpdateMode::NeedsElevation;
        let restart = self
            .self_update
            .host
            .as_ref()
            .map(|host| host.restart.clone());
        let installed_at = target.clone();
        cx.unblock_then(
            move || {
                if elevated {
                    apply::preflight(&target, &version)
                        .or_else(|_| apply::install_elevated(&staged, &target))
                } else {
                    apply::install(&staged, &target)
                }
            },
            move |state, installed, cx| match installed {
                Ok(()) => {
                    if let Some(staged) = state
                        .self_update
                        .job
                        .as_ref()
                        .and_then(|job| job.staged.as_ref())
                    {
                        discard(staged);
                    }
                    if let Some(restart) = restart {
                        let stopped =
                            state.suspend_threads(tcode_core::project::CutOffCause::Restart, cx);
                        cx.spawn_detached(async move {
                            let _ = stopped.recv().await;
                            restart(installed_at);
                        });
                    }
                }
                Err(error) => {
                    let version = state.self_update.job.as_mut().map(|job| {
                        job.running = false;
                        job.apply = None;
                        job.version.clone()
                    });
                    state.fail_update(&version.unwrap_or_default(), true, error);
                }
            },
        );
    }
}

fn discard(staged: &std::path::Path) {
    if let Some(dir) = staged.parent() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn fetch(
    install: &install::SelfInstall,
    version: &str,
    updates: &std::path::Path,
    host: &HostCx,
) -> Result<PathBuf, String> {
    let dir = apply::staging_dir(updates, version)?;
    let fetched = stage(install, version, host, &dir);
    if fetched.is_err() || install.mode() == UpdateMode::DownloadOnly {
        let _ = std::fs::remove_dir_all(&dir);
    }
    fetched
}

fn stage(
    install: &install::SelfInstall,
    version: &str,
    host: &HostCx,
    dir: &std::path::Path,
) -> Result<PathBuf, String> {
    let mut reported = 0u64;
    let archive = release::fetch_asset(version, &install.asset(version), dir, |done, total| {
        if done - reported >= total / 100 || done == total {
            reported = done;
            host.enqueue(move |state, _| {
                if let Some(progress) = state.providers.tcode_update.progress.as_mut()
                    && progress.is(UpdateProgress::DOWNLOADING)
                {
                    progress.done = Some(done);
                    progress.total = Some(total);
                }
            });
        }
    })?;
    let name = archive
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if install.mode() == UpdateMode::DownloadOnly {
        return apply::deliver(&archive, &name);
    }
    let binary = dir.join(if cfg!(windows) { "tcode.exe" } else { "tcode" });
    apply::extract(&archive, &install.inner(version), &binary)?;
    let _ = std::fs::remove_file(&archive);
    apply::preflight(&binary, version)?;
    Ok(binary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{TestAppContext, TestClientState, TestStore};

    #[test]
    fn a_machine_that_asked_for_an_update_hears_once_that_it_failed() {
        let cx = &mut TestAppContext::default();
        let store = TestStore::new("tcode-self-update-failure");
        let state = cx.new_entity(TestClientState::new((*store).clone()));
        let ask = UpdateRequest {
            version: "99.0.0".into(),
            when: UpdateRequest::IDLE.into(),
        };
        let (failed, asked_again) = state.update(cx, |state, cx| {
            let host = &mut state.host;
            host.self_update.install = Some(Box::leak(Box::new(install::SelfInstall {
                binary: Binary::Headless,
                way: UpdateWay::new(UpdateMode::InPlace),
                target: Some(PathBuf::from("/nonexistent/tcode-headless")),
            })));
            host.providers.tcode_update.current = "1.0.0".into();
            host.fail_update("99.0.0", true, "the download stopped".into());
            (
                host.answer_update_request(ask.clone(), cx),
                host.answer_update_request(ask.clone(), cx),
            )
        });
        assert_eq!(failed.result, UpdateReply::REFUSED);
        let status = failed.status.unwrap();
        assert!(status.is(UpdateProgress::FAILED));
        assert_eq!(status.error.as_deref(), Some("the download stopped"));
        assert_eq!(asked_again.result, UpdateReply::STARTED);
        assert!(
            asked_again
                .status
                .is_some_and(|status| status.is(UpdateProgress::DOWNLOADING))
        );
    }

    fn downloading(version: &str) -> Job {
        Job {
            version: version.into(),
            staged: None,
            running: true,
            apply: None,
            applied_for: None,
            applied_here: None,
            rechecking: false,
        }
    }

    fn in_place(host: &mut AppState) {
        host.self_update.install = Some(Box::leak(Box::new(install::SelfInstall {
            binary: Binary::Headless,
            way: UpdateWay::new(UpdateMode::InPlace),
            target: Some(PathBuf::from("/nonexistent/tcode-headless")),
        })));
        host.providers.tcode_update.current = "1.0.0".into();
        host.providers.tcode_update.latest = Some("99.0.0".into());
        host.providers.tcode_update.update_available = true;
    }

    #[test]
    fn an_update_asked_here_outlives_the_same_update_asked_from_elsewhere() {
        let cx = &mut TestAppContext::default();
        let store = TestStore::new("tcode-self-update-both");
        let state = cx.new_entity(TestClientState::new((*store).clone()));
        let kept = state.update(cx, |state, cx| {
            let host = &mut state.host;
            in_place(host);
            host.self_update.job = Some(downloading("99.0.0"));
            host.update_asked_by(None);
            host.apply_tcode_update(true, cx);
            host.update_asked_by(Some(UpdateAsker::default()));
            host.answer_update_request(
                UpdateRequest {
                    version: "99.0.0".into(),
                    when: String::new(),
                },
                cx,
            );
            host.drop_refused_update(&MachineStanding::default());
            host.self_update.job.as_ref().and_then(|job| job.apply)
        });
        assert!(kept == Some(When::Idle));
    }

    #[test]
    fn an_update_asked_from_elsewhere_is_not_applied_once_the_machine_refuses_them() {
        let cx = &mut TestAppContext::default();
        let store = TestStore::new("tcode-self-update-refused");
        let staged = store.root().join("updates").join("tcode-headless");
        let state = cx.new_entity(TestClientState::new((*store).clone()));
        let progress = state.update(cx, |state, cx| {
            let host = &mut state.host;
            in_place(host);
            assert!(
                host.remote_update_refusal(&UpdateAsker::default())
                    .is_some()
            );
            host.self_update.job = Some(Job {
                apply: Some(When::Now),
                applied_for: Some(UpdateAsker::default()),
                ..downloading("99.0.0")
            });
            host.finish_update_download("99.0.0", Ok(staged), cx);
            host.providers.tcode_update.progress.clone()
        });
        assert!(progress.is_some_and(|progress| progress.is(UpdateProgress::READY)));
    }

    #[test]
    fn a_machine_that_only_downloads_does_not_download_again_for_every_request() {
        let cx = &mut TestAppContext::default();
        let store = TestStore::new("tcode-self-update-delivered");
        let image = store.root().join("tcode.dmg");
        std::fs::write(&image, b"image").unwrap();
        let state = cx.new_entity(TestClientState::new((*store).clone()));
        let ask = |version: &str| UpdateRequest {
            version: version.into(),
            when: UpdateRequest::IDLE.into(),
        };
        let (same, newer) = state.update(cx, |state, cx| {
            let host = &mut state.host;
            host.self_update.install = Some(Box::leak(Box::new(install::SelfInstall {
                binary: Binary::Desktop,
                way: UpdateWay::new(UpdateMode::DownloadOnly),
                target: None,
            })));
            host.providers.tcode_update.current = "1.0.0".into();
            host.self_update.delivered = Some(("99.0.0".into(), image));
            (
                host.answer_update_request(ask("99.0.0"), cx),
                host.answer_update_request(ask("99.0.1"), cx),
            )
        });
        let state = |reply: UpdateReply| reply.status.map(|status| status.state);
        assert_eq!(state(same).as_deref(), Some(UpdateProgress::DOWNLOADED));
        assert_eq!(state(newer).as_deref(), Some(UpdateProgress::DOWNLOADING));
    }

    #[test]
    fn a_failed_release_check_keeps_the_offer_and_a_newer_release_is_announced() {
        use tcode_protocol::{RuntimeNotice, RuntimeNotification, Topic};
        use tcode_services::version_check::Assessment;

        let cx = &mut TestAppContext::default();
        let store = TestStore::new("tcode-self-update-check");
        let state = cx.new_entity(TestClientState::new((*store).clone()));
        state.subscribe(cx, Topic::RuntimeEvents);
        let found = |version: &str| Assessment {
            latest: Some(version.into()),
            update_available: true,
            ..Assessment::default()
        };
        let unreachable = Assessment {
            failure: Some("GitHub did not answer".into()),
            ..Assessment::default()
        };
        for (check, offered) in [
            (found("99.0.0"), "99.0.0"),
            (unreachable, "99.0.0"),
            (found("99.0.0"), "99.0.0"),
            (found("99.0.1"), "99.0.1"),
        ] {
            state.update(cx, |state, cx| {
                state.host.record_release_check(check, cx);
                let status = &state.host.providers.tcode_update;
                assert!(status.update_available);
                assert_eq!(status.latest.as_deref(), Some(offered));
            });
        }
        cx.run_until_parked();
        let announced: Vec<_> = cx
            .seen()
            .notifications()
            .iter()
            .filter_map(|event| match event {
                RuntimeNotification::Notice(RuntimeNotice::TcodeUpdateAvailable { version }) => {
                    Some(version.as_str())
                }
                _ => None,
            })
            .collect();
        assert_eq!(announced, ["99.0.0", "99.0.1"]);
    }
}
