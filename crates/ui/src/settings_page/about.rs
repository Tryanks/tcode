use super::*;
use crate::widgets::progress::Progress;
use gpui_base::StyledExt as _;
use tcode_client::host::AppUpdate;
use tcode_protocol::{TcodeUpdateStatus, UpdateMode, UpdateProgress};

crate::tr_scope!("settings.about.");

const RELEASES: &str = "https://github.com/Tryanks/tcode/releases";

pub(crate) fn device_update(cx: &App) -> Option<Rc<dyn AppUpdate>> {
    cx.try_global::<crate::attachment::ClientAttachment>()?
        .host()
        .app_update()
        .filter(|update| update.status().way.mode().updates_on_request())
}

pub(crate) fn update_offered(store: &WorkspaceStore, cx: &App) -> bool {
    (store.may_operate() && store.tcode_update_status().update_available)
        || device_update(cx).is_some_and(|update| update.status().update_available)
}

pub(crate) fn update_dot(cx: &App) -> gpui::Div {
    crate::material::status_chip_dot(cx.theme().primary)
}

#[derive(Clone)]
enum Updater {
    Machine(Entity<WorkspaceStore>),
    Device(Rc<dyn AppUpdate>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Check,
    Download,
    Install,
    InstallWhenIdle,
    OpenDownload,
    OpenReleasePage,
}

impl Act {
    fn id(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Download => "download",
            Self::Install => "install",
            Self::InstallWhenIdle => "install-when-idle",
            Self::OpenDownload => "open-download",
            Self::OpenReleasePage => "open-release-page",
        }
    }
}

impl Updater {
    fn status(&self, cx: &App) -> TcodeUpdateStatus {
        match self {
            Self::Machine(store) => store.read(cx).tcode_update_status(),
            Self::Device(update) => update.status(),
        }
    }

    fn key(&self) -> &'static str {
        match self {
            Self::Machine(_) => "machine",
            Self::Device(_) => "device",
        }
    }

    fn now_secs(&self, cx: &App) -> u64 {
        match self {
            Self::Machine(store) => store.read(cx).host_now_secs(cx),
            Self::Device(_) => crate::time::now_secs(cx),
        }
    }

    fn offer(&self, status: &TcodeUpdateStatus, cx: &App) -> Offer {
        match self {
            Self::Machine(store) => machine_offer(status, store.read(cx).is_remote()),
            Self::Device(_) => device_offer(status),
        }
    }

    fn run(&self, act: Act, cx: &mut App) {
        if act == Act::OpenReleasePage {
            let page = self.status(cx).release_url;
            return cx.open_url(page.as_deref().unwrap_or(RELEASES));
        }
        match self {
            Self::Machine(store) => store.update(cx, |store, _| match act {
                Act::Check => store.check_tcode_update(),
                Act::Download => store.download_tcode_update(),
                Act::Install => store.apply_tcode_update(false),
                Act::InstallWhenIdle => store.apply_tcode_update(true),
                Act::OpenDownload => store.open_tcode_download(),
                Act::OpenReleasePage => {}
            }),
            Self::Device(update) => match act {
                Act::Check => update.check(),
                Act::Download => update.download(),
                Act::Install => update.install(),
                Act::InstallWhenIdle | Act::OpenDownload | Act::OpenReleasePage => {}
            },
        }
    }
}

#[derive(Default)]
struct Offer {
    lines: Vec<SharedString>,
    error: Option<SharedString>,
    command: Option<String>,
    underway: Option<Option<u32>>,
    acts: Vec<(Act, SharedString)>,
}

impl Offer {
    fn line(mut self, text: impl Into<SharedString>) -> Self {
        self.lines.push(text.into());
        self
    }

    fn act(mut self, act: Act, label: impl Into<SharedString>) -> Self {
        self.acts.push((act, label.into()));
        self
    }

    fn needs_permission(mut self, status: &TcodeUpdateStatus) -> Self {
        if status.way.mode() == UpdateMode::NeedsElevation {
            self.lines.push(t!("elevation").into());
            self.command = status.way.command.clone();
        }
        self
    }

    fn download(self, failed: bool) -> Self {
        self.act(Act::Download, t_if!(failed, "retry", "download"))
    }
}

fn downloading(progress: &UpdateProgress) -> Offer {
    let percent = progress
        .total
        .filter(|total| *total > 0)
        .map(|total| (progress.done.unwrap_or(0).min(total) * 100 / total) as u32);
    Offer {
        underway: Some(percent),
        ..Offer::default()
    }
    .line(t!("downloading", percent = percent.unwrap_or(0)))
}

fn not_started(progress: &UpdateProgress) -> Offer {
    Offer {
        error: progress
            .is(UpdateProgress::FAILED)
            .then(|| t!("failed", error = progress.error.clone().unwrap_or_default()).into()),
        ..Offer::default()
    }
}

fn machine_offer(status: &TcodeUpdateStatus, remote: bool) -> Offer {
    let progress = status.progress.clone().unwrap_or_default();
    match progress.state.as_str() {
        UpdateProgress::DOWNLOADING => downloading(&progress),
        UpdateProgress::READY => Offer::default()
            .line(t!("ready"))
            .needs_permission(status)
            .act(Act::Install, t!("restart"))
            .act(Act::InstallWhenIdle, t!("when_idle")),
        UpdateProgress::WAITING => Offer::default()
            .line(t!("waiting"))
            .act(Act::Install, t!("restart_now")),
        UpdateProgress::APPLYING => Offer {
            underway: Some(None),
            ..Offer::default()
        }
        .line(t!("applying")),
        UpdateProgress::DOWNLOADED => {
            let path = status.download.clone().unwrap_or_default();
            let offer = Offer::default().line(t!("downloaded", path = path));
            if remote {
                offer
            } else {
                offer.act(Act::OpenDownload, t!("open_download"))
            }
        }
        _ => {
            let failed = progress.is(UpdateProgress::FAILED);
            let offer = not_started(&progress);
            match status.way.mode() {
                UpdateMode::InPlace => offer.line(t!("in_place")).download(failed),
                UpdateMode::NeedsElevation => offer.needs_permission(status).download(failed),
                UpdateMode::DownloadOnly if remote => offer.line(t!("on_that_machine")),
                UpdateMode::DownloadOnly => offer.line(t!("download_only")).download(failed),
                UpdateMode::Managed => match status.way.command.clone() {
                    Some(command) => Offer {
                        command: Some(command),
                        ..offer.line(t!("managed"))
                    },
                    None => offer.line(t!("sandboxed")),
                },
                UpdateMode::Image => offer.line(t!("image")),
                UpdateMode::NotifyOnly => offer
                    .line(
                        status
                            .way
                            .explanation
                            .clone()
                            .unwrap_or_else(|| t!("notify_only").into_owned()),
                    )
                    .act(Act::OpenReleasePage, t!("open_release_page")),
            }
        }
    }
}

fn device_offer(status: &TcodeUpdateStatus) -> Offer {
    let progress = status.progress.clone().unwrap_or_default();
    if status.way.mode() == UpdateMode::DownloadOnly {
        return Offer::default()
            .line(t!("device_by_hand"))
            .act(Act::OpenReleasePage, t!("open_release_page"));
    }
    match progress.state.as_str() {
        UpdateProgress::DOWNLOADING => downloading(&progress),
        UpdateProgress::READY => Offer::default()
            .line(t!("device_ready"))
            .act(Act::Install, t!("install")),
        _ => not_started(&progress).download(progress.is(UpdateProgress::FAILED)),
    }
}

impl SettingsPage {
    pub(super) fn render_about(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut column = v_flex().gap(crate::material::section_gap(cx));
        let device = device_update(cx);
        let (apart_from_machine, operates) = {
            let store = self.store.read(cx);
            (store.is_remote(), store.may_operate())
        };
        let shows_device = device.is_some() || apart_from_machine || !operates;
        if shows_device {
            let caption = t!("device_section").into();
            column = column.child(match device {
                Some(update) => {
                    self.updater_group(caption, Updater::Device(update), None, window, cx)
                }
                None => crate::settings_rows::settings_group(
                    caption,
                    vec![self.device_version_row(cx)],
                    cx,
                ),
            });
        }
        if !operates {
            return column;
        }
        let machine_caption: SharedString = if shows_device {
            t!(
                "machine_section",
                name = crate::machines::host_title(&self.store, cx)
            )
            .into()
        } else {
            t!("section").into()
        };
        let apart = self
            .store
            .read(cx)
            .host_takes(tcode_protocol::BuildVersion::checks_tcode_apart);
        let automatic = apart.then(|| {
            let enabled = self.store.read(cx).settings().tcode_update_checks_enabled();
            self.bool_setting(
                ("tcode-update-checks", "reset-tcode-update-checks"),
                (t!("automatic.title"), t!("automatic.description")),
                (enabled, true),
                cx,
                |checked| SettingsPatch::TcodeUpdateChecksDisabled(!checked),
            )
        });
        let network = (apart
            && self
                .store
                .read(cx)
                .host_takes(tcode_protocol::BuildVersion::takes_network_proxy))
        .then(|| {
            crate::settings_rows::settings_group(
                t!("network_section"),
                vec![self.network_proxy_row(cx)],
                cx,
            )
        });
        let machine = Updater::Machine(self.store.clone());
        let updates = self.updater_group(machine_caption, machine, automatic, window, cx);
        let throttle_disabled = self
            .store
            .read(cx)
            .settings()
            .inactive_frame_throttle_disabled;
        let performance = vec![self.bool_setting(
            ("inactive-frame-throttle", "reset-inactive-frame-throttle"),
            (
                tr!("settings.inactive_frame_throttle.title"),
                tr!("settings.inactive_frame_throttle.description"),
            ),
            (!throttle_disabled, true),
            cx,
            |checked| SettingsPatch::InactiveFrameThrottleDisabled(!checked),
        )];
        let migration = self.store.read(cx).storage_migration().cloned();
        let migration = crate::motion::shown("storage-migration", migration, window, cx)
            .map(|shown| shown.fold(self.storage_migration_group(&shown.value, cx)));
        kids!(
            column,
            updates,
            ..network,
            ..migration,
            ..self.disk_usage_groups(window, cx),
            crate::settings_rows::settings_group(
                tr!("settings.performance_section"),
                performance,
                cx,
            ),
            crate::settings_rows::settings_group(
                tr!("settings.reset_section"),
                vec![self.restore_all_row(cx)],
                cx,
            )
        )
    }

    fn updater_group(
        &self,
        caption: SharedString,
        updater: Updater,
        automatic: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let status = updater.status(cx);
        let mut rows = vec![self.version_row(&updater, &status, cx)];
        let offered = status.update_available.then(|| status.clone());
        if let Some(offer) = crate::motion::shown(
            ss!("tcode-update-offer-{}", updater.key()),
            offered,
            window,
            cx,
        ) {
            rows.push(offer.fold(self.offer_row(&updater, &offer.value, cx)));
        }
        rows.extend(automatic);
        crate::settings_rows::settings_group(caption, rows, cx)
    }

    fn network_proxy_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let configured = self.store.read(cx).settings().network_proxy().is_some();
        let reset = crate::settings_rows::reset_action(
            "reset-network-proxy",
            configured,
            cx.listener(|this, _, window, cx| {
                this.patch(SettingsPatch::NetworkProxy(None), cx);
                this.network_proxy_input.push(String::new(), window, cx);
            }),
        );
        self.labeled_row(
            "network-proxy",
            (t!("network_proxy.title"), t!("network_proxy.description")),
            reset,
            Some("settings-network-proxy-row"),
            |row, cx| {
                row.field(
                    Input::new(&self.network_proxy_input.state)
                        .placeholder(t!("network_proxy.placeholder")),
                    cx,
                )
                .into_any_element()
            },
            cx,
        )
    }

    fn device_version_row(&self, cx: &App) -> AnyElement {
        let compact = self.window_state.read(cx).compact;
        crate::material::group_row(cx)
            .dbg("tcode-version-device")
            .child(crate::typography::body(
                t!("version", version = tcode_protocol::app_version()),
                compact,
                cx,
            ))
            .into_any_element()
    }

    fn version_row(
        &self,
        updater: &Updater,
        status: &TcodeUpdateStatus,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = updater.key();
        let standing = if status.checking {
            t!("checking")
        } else if status.update_available {
            t!("outdated")
        } else if status.latest.is_some() {
            t!("current")
        } else {
            t!("unchecked")
        };
        let standing = match status.checked_at.filter(|_| !status.checking) {
            Some(at) => ts!(
                "checked",
                standing = standing,
                ago = humanize_ago(updater.now_secs(cx).saturating_sub(at))
            ),
            None => standing.into_owned(),
        };
        let row = self.flip_row(ss!("tcode-version-{key}"), cx);
        let compact = row.compact();
        let labels = kids!(
            crate::settings_rows::row_labels(
                t!("version", version = status.current.clone()),
                Some(standing.into()),
                None,
                compact,
                cx,
            ),
            ..status
                .check_error
                .clone()
                .filter(|_| !status.checking)
                .map(|error| {
                    crate::typography::secondary(t!("check_failed", error = error), compact, cx)
                        .text_color(cx.theme().warning_foreground)
                        .dbg(ss!("tcode-check-failed-{key}"))
                })
        );
        let check = updater.clone();
        let control = kids!(
            h_flex().flex_none().gap_2(),
            crate::settings_rows::external_link(
                ss!("tcode-releases-{key}"),
                t!("release_notes").into(),
                RELEASES.into(),
            ),
            Button::new_dbg(ss!("tcode-check-{key}"))
                .outline_sm()
                .touch_in_row(compact)
                .loading(status.checking)
                .label(t!("check"))
                .on_click(move |_, _, cx| check.run(Act::Check, cx))
        );
        let layout = row.row(labels, control, cx);
        row.render(layout)
    }

    fn offer_row(
        &self,
        updater: &Updater,
        status: &TcodeUpdateStatus,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = updater.key();
        let compact = self.window_state.read(cx).compact;
        let offer = updater.offer(status, cx);
        let version = status.latest.clone().unwrap_or_default();
        let whats_new = status.release_url.clone().map(|url| {
            crate::settings_rows::external_link(
                ss!("tcode-whats-new-{key}"),
                t!("whats_new").into(),
                url,
            )
        });
        let command = offer.command.map(|command| {
            let copied = self.copied.is(&command);
            let copy = command.clone();
            kids!(
                h_flex().w_full().gap_2(),
                crate::typography::code(command, cx).grow_min(),
                crate::widgets::copy::copy_button(
                    "tcode-update-command",
                    copied,
                    compact,
                    cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy.clone()));
                        this.copied.mark(copy.clone(), |this| &mut this.copied, cx);
                    }),
                    cx,
                )
            )
        });
        let progress = offer.underway.map(|percent| {
            Progress::new(ss!("tcode-update-progress-{key}"))
                .small()
                .loading(percent.is_none())
                .value(percent.unwrap_or(0) as f32)
        });
        let buttons = offer
            .acts
            .into_iter()
            .enumerate()
            .map(|(index, (act, label))| {
                let updater = updater.clone();
                let button = Button::new_dbg(ss!("tcode-{}-{key}", act.id()))
                    .label(label)
                    .touch_in_row(compact)
                    .on_click(move |_, _, cx| updater.run(act, cx));
                if index == 0 {
                    button.primary_sm()
                } else {
                    button.outline_sm()
                }
            })
            .collect::<Vec<_>>();
        kids!(
            crate::material::group_row_stacked(cx).dbg(ss!("tcode-update-offer-{key}")),
            kids!(
                h_flex().w_full().justify_between().gap_3(),
                crate::typography::body(
                    fade_text(t!("available", version = version)),
                    compact,
                    cx,
                )
                .font_medium(),
                ..whats_new
            ),
            ..offer.error.map(|error| {
                crate::material::notice(crate::material::StatusTone::Warning, cx).child(
                    div()
                        .grow_min()
                        .text_secondary(compact, cx)
                        .child(error),
                )
            }),
            ..offer
                .lines
                .into_iter()
                .map(|line| crate::typography::secondary(line, compact, cx)),
            ..command,
            ..progress,
            if !buttons.is_empty() => h_flex().gap_2().flex_wrap().children(buttons)
        )
        .into_any_element()
    }
}
