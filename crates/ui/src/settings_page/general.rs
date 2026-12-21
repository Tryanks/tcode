use super::*;
use crate::widgets::progress::Progress;
use tcode_protocol::{SettingsPatch, UpdateMode, UpdateProgress};

crate::tr_scope!("settings.");

pub(super) struct LaunchAtLogin {
    system: Rc<dyn tcode_client::host::LaunchAtLogin>,
    enabled: bool,
    failure: Option<SharedString>,
}

impl LaunchAtLogin {
    pub(super) fn of(cx: &App) -> Option<Self> {
        let system = cx
            .try_global::<crate::attachment::ClientAttachment>()?
            .host()
            .launch_at_login()?;
        Some(Self {
            enabled: system.enabled(),
            system,
            failure: None,
        })
    }

    pub(super) fn reread(&mut self) -> bool {
        let enabled = self.system.enabled();
        let changed = enabled != self.enabled;
        if changed {
            self.enabled = enabled;
            self.failure = None;
        }
        changed
    }

    fn set(&mut self, enabled: bool) {
        self.failure = self
            .system
            .set_enabled(enabled)
            .err()
            .map(|error| t!("launch_at_login.failed", error = error).into());
        self.enabled = self.system.enabled();
    }
}

impl SettingsPage {
    pub(super) fn render_general(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let language = DevicePreferences::language(cx);
        let theme = DevicePreferences::theme(cx);
        let device_name_overridden = DevicePreferences::device_name_overridden(cx);
        let attachment_limit_overridden =
            DevicePreferences::remote_attachment_limit_mib(cx).is_some();
        let appearance = vec![
            self.language_row(language.as_deref(), cx),
            self.theme_row(theme, cx),
        ];
        let mut device = vec![
            self.device_name_row(device_name_overridden, cx),
            self.remote_attachment_limit_row(attachment_limit_overridden, cx),
        ];
        if cfg!(not(any(
            target_family = "wasm",
            target_os = "ios",
            target_os = "android"
        ))) {
            device.push(self.system_notifications_row(cx));
            device.push(self.tray_row(cx));
        }
        if let Some(launch) = &self.launch_at_login {
            let in_tray = launch.enabled && DevicePreferences::tray(cx);
            device.push(self.launch_at_login_row(launch, cx));
            if let Some(shown) = crate::motion::shown_if("start-in-tray", in_tray, window, cx) {
                device.push(shown.fold(self.start_in_tray_row(cx)));
            }
        }
        if let Some(update) = cx
            .try_global::<crate::attachment::ClientAttachment>()
            .and_then(|attachment| attachment.host().app_update())
            .filter(|update| update.status().way.mode().updates_on_request())
        {
            if self.app_update_watch.is_none() {
                let changes = update.changes();
                self.app_update_watch = Some(cx.spawn(async move |this, cx| {
                    while changes.recv().await.is_ok() {
                        if this.update(cx, |_, cx| cx.notify()).is_err() {
                            return;
                        }
                    }
                }));
            }
            device.push(self.app_update_row(update, cx));
        }
        kids!(
            v_flex().gap(crate::material::section_gap(cx)),
            crate::settings_rows::settings_group(t!("appearance_section"), appearance, cx,),
            crate::settings_rows::settings_group(t!("device_section"), device, cx,)
        )
    }

    pub(super) fn render_maintenance(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let throttle_disabled = self
            .store
            .read(cx)
            .settings()
            .inactive_frame_throttle_disabled;
        let performance = vec![self.bool_setting(
            ("inactive-frame-throttle", "reset-inactive-frame-throttle"),
            (
                t!("inactive_frame_throttle.title"),
                t!("inactive_frame_throttle.description"),
            ),
            (!throttle_disabled, true),
            cx,
            |checked| SettingsPatch::InactiveFrameThrottleDisabled(!checked),
        )];
        let migration = self.store.read(cx).storage_migration().cloned();
        let migration = crate::motion::shown("storage-migration", migration, window, cx)
            .map(|shown| shown.fold(self.storage_migration_group(&shown.value, cx)));
        kids!(
            v_flex().gap(crate::material::section_gap(cx)),
            ..migration,
            ..self.disk_usage_groups(window, cx),
            crate::settings_rows::settings_group(t!("performance_section"), performance, cx,),
            crate::settings_rows::settings_group(
                t!("reset_section"),
                vec![self.restore_all_row(cx)],
                cx,
            )
        )
    }

    pub(super) fn storage_migration_group(
        &self,
        migration: &tcode_protocol::StorageMigration,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let compact = self.window_state.read(cx).compact;
        let percent = 100. * migration.moved as f32 / migration.total.max(1) as f32;
        let row = kids!(crate::material::group_row_stacked(cx)
        .dbg("storage-migration"), kids!(gpui_base::h_flex()
                .w_full()
                .items_start()
                .justify_between()
                .gap_3(), crate::typography::caption(
                    fade_text(t!("storage_migration.title")),
                    cx,
                ), div()
                        .flex_none()
                        .text_meta_mono(compact, cx)
                        .child(format!("{}%", percent.floor() as u32))), crate::widgets::progress::Progress::new("storage-migration-progress")
                .small()
                .value(percent), if migration.waiting_for_space => crate::typography::secondary(
                t!("storage_migration.waiting_for_space"),
                compact,
                cx,
            ));
        crate::settings_rows::settings_group(
            t!("storage_migration.section"),
            vec![row.into_any_element()],
            cx,
        )
    }

    pub(super) fn restore_all_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let row = self.flip_row("restore-all", cx);
        let layout = row.row(
            crate::settings_rows::row_labels(
                t!("reset_all"),
                Some(t!("restore_description").into()),
                None,
                row.compact(),
                cx,
            ),
            Button::new("restore-defaults")
                .danger()
                .outline_sm()
                .label(t!("restore"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.confirm_restore(window, cx);
                })),
            cx,
        );
        row.render(layout)
    }

    pub(super) fn title_generation_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let chosen = self.store.read(cx).settings().title_generation.is_some();
        let reset = self.reset_patch(
            "reset-title-generation",
            chosen,
            SettingsPatch::TitleGeneration(None),
            cx,
        );
        self.labeled_row(
            "title-generation",
            (
                t!("title_generation.title"),
                t!("title_generation.description"),
            ),
            reset,
            None,
            |_, _| self.title_model_picker.clone().into_any_element(),
            cx,
        )
    }

    pub(super) fn device_name_row(&self, overridden: bool, cx: &mut Context<Self>) -> AnyElement {
        let reset = crate::settings_rows::reset_action(
            "reset-device-name",
            overridden,
            cx.listener(|this, _, window, cx| {
                DevicePreferences::set_device_name(None, cx);
                let name = DevicePreferences::device_name(cx);
                this.device_name_input.push(name, window, cx);
            }),
        );
        self.labeled_row(
            "device-name",
            (t!("device_name.title"), t!("device_name.description")),
            reset,
            Some("settings-device-name-row"),
            |row, cx| {
                row.field(
                    Input::new(&self.device_name_input.state)
                        .placeholder(t!("device_name.placeholder")),
                    cx,
                )
                .into_any_element()
            },
            cx,
        )
    }

    fn app_update_row(
        &self,
        update: std::rc::Rc<dyn tcode_client::host::AppUpdate>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let status = update.status();
        let version = status.latest.clone().unwrap_or_default();
        let by_hand = status.way.mode() == UpdateMode::DownloadOnly;
        let progress = status.progress.clone().unwrap_or_default();
        let description = if progress.is(UpdateProgress::DOWNLOADING) {
            let percent = progress
                .total
                .filter(|total| *total > 0)
                .map_or(0, |total| {
                    progress.done.unwrap_or(0).min(total) * 100 / total
                });
            tr!(
                "providers.tcode_update_downloading",
                version = version,
                percent = percent
            )
        } else if progress.is(UpdateProgress::READY) {
            t!("app_update.ready", version = version)
        } else if progress.is(UpdateProgress::FAILED) {
            tr!(
                "providers.tcode_update_failed",
                error = progress.error.clone().unwrap_or_default()
            )
        } else if status.update_available && by_hand {
            t!("app_update.by_hand", version = version)
        } else if status.update_available {
            tr!("providers.tcode_update_available", version = version)
        } else if let Some(error) = status.check_error.clone() {
            tr!("providers.tcode_update_unchecked", error = error)
        } else {
            t!("app_update.current", version = status.current.clone())
        };
        let page = status
            .release_url
            .clone()
            .filter(|_| by_hand && status.update_available);
        let action = if page.is_some() {
            Some((t!("app_update.open_page"), false))
        } else if progress.is(UpdateProgress::READY) {
            Some((t!("app_update.install"), true))
        } else if progress.is(UpdateProgress::FAILED) {
            Some((tr!("providers.tcode_update_retry"), false))
        } else if status.update_available && status.progress.is_none() {
            Some((tr!("providers.tcode_update_download"), false))
        } else {
            None
        };
        self.labeled_row(
            "app-update",
            (t!("app_update.title"), description),
            None,
            Some("settings-app-update-row"),
            move |_, _| match action {
                Some((label, install)) => Button::new("settings-app-update-action")
                    .primary_sm()
                    .label(label)
                    .on_click(move |_, _, cx| {
                        if let Some(page) = &page {
                            cx.open_url(page);
                        } else if install {
                            update.install();
                        } else {
                            update.download();
                        }
                    })
                    .into_any_element(),
                None => div().into_any_element(),
            },
            cx,
        )
    }

    pub(super) fn system_notifications_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let enabled = DevicePreferences::system_notifications(cx);
        let compact = self.window_state.read(cx).compact;
        ToggleRow::new(
            "system-notifications",
            t!("system_notifications.title"),
            enabled,
            compact,
            |enabled: &bool, _, cx| DevicePreferences::set_system_notifications(*enabled, cx),
        )
        .description(t!("system_notifications.description"))
        .reset(crate::settings_rows::reset_action(
            "reset-system-notifications",
            enabled,
            |_, _, cx| DevicePreferences::set_system_notifications(false, cx),
        ))
        .into_any_element()
    }

    pub(super) fn tray_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let enabled = DevicePreferences::tray(cx);
        let compact = self.window_state.read(cx).compact;
        ToggleRow::new(
            "tray",
            if cfg!(target_os = "macos") {
                t!("tray.title_macos")
            } else {
                t!("tray.title")
            },
            enabled,
            compact,
            |enabled: &bool, _, cx| DevicePreferences::set_tray(*enabled, cx),
        )
        .description(if cfg!(target_os = "macos") {
            t!("tray.description_macos")
        } else if cfg!(target_os = "linux") {
            t!("tray.description_linux")
        } else {
            t!("tray.description")
        })
        .reset(crate::settings_rows::reset_action(
            "reset-tray",
            enabled,
            |_, _, cx| DevicePreferences::set_tray(false, cx),
        ))
        .into_any_element()
    }

    fn launch_at_login_row(&self, launch: &LaunchAtLogin, cx: &mut Context<Self>) -> AnyElement {
        ToggleRow::new(
            "launch-at-login",
            t!("launch_at_login.title"),
            launch.enabled,
            self.window_state.read(cx).compact,
            cx.listener(|this, enabled: &bool, _, cx| this.set_launch_at_login(*enabled, cx)),
        )
        .description(if cfg!(target_os = "macos") {
            t!("launch_at_login.description_macos")
        } else if cfg!(target_os = "windows") {
            t!("launch_at_login.description_windows")
        } else {
            t!("launch_at_login.description_linux")
        })
        .error(launch.failure.clone())
        .reset(crate::settings_rows::reset_action(
            "reset-launch-at-login",
            launch.enabled,
            cx.listener(|this, _: &gpui::ClickEvent, _, cx| this.set_launch_at_login(false, cx)),
        ))
        .into_any_element()
    }

    fn set_launch_at_login(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if let Some(launch) = &mut self.launch_at_login {
            launch.set(enabled);
            cx.notify();
        }
    }

    fn start_in_tray_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let enabled = DevicePreferences::start_in_tray(cx);
        ToggleRow::new(
            "start-in-tray",
            if cfg!(target_os = "macos") {
                t!("start_in_tray.title_macos")
            } else {
                t!("start_in_tray.title")
            },
            enabled,
            self.window_state.read(cx).compact,
            |enabled: &bool, _, cx| DevicePreferences::set_start_in_tray(*enabled, cx),
        )
        .description(if cfg!(target_os = "macos") {
            t!("start_in_tray.description_macos")
        } else if cfg!(target_os = "linux") {
            t!("start_in_tray.description_linux")
        } else {
            t!("start_in_tray.description")
        })
        .reset(crate::settings_rows::reset_action(
            "reset-start-in-tray",
            enabled,
            |_, _, cx| DevicePreferences::set_start_in_tray(false, cx),
        ))
        .into_any_element()
    }

    pub(super) fn remote_attachment_limit_row(
        &self,
        overridden: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let reset = crate::settings_rows::reset_action(
            "reset-remote-attachment-limit",
            overridden,
            cx.listener(|this, _, window, cx| {
                DevicePreferences::set_remote_attachment_limit_mib(None, cx);
                let limit = remote_attachment_limit_value(cx);
                this.remote_attachment_limit_input.push(limit, window, cx);
            }),
        );
        self.labeled_row(
            "remote-attachment-limit",
            (
                t!("remote_attachment_limit.title"),
                t!("remote_attachment_limit.description"),
            ),
            reset,
            Some("settings-remote-attachment-limit-row"),
            |_, _| {
                crate::widgets::input::NumberInput::new(&self.remote_attachment_limit_input.state)
                    .accessibility_label(t!("remote_attachment_limit.title"))
                    .into_any_element()
            },
            cx,
        )
    }

    pub(super) fn render_tcode_update_popover(
        &self,
        cx: &mut Context<Self>,
    ) -> impl gpui::IntoElement {
        let store = self.store.read(cx);
        let status = store.tcode_update_status();
        let remote = store.is_remote();
        let version = status.latest.clone().unwrap_or_default();
        let release_url = status.release_url.clone().unwrap_or_default();
        let progress = status.progress.clone();
        let percent = progress.as_ref().and_then(|progress| {
            let total = progress.total.filter(|total| *total > 0)?;
            Some((progress.done.unwrap_or(0).min(total) * 100 / total) as u32)
        });
        let state = progress
            .as_ref()
            .map(|progress| progress.state.clone())
            .unwrap_or_default();
        let label = match state.as_str() {
            UpdateProgress::DOWNLOADING => tr!(
                "providers.tcode_update_downloading_short",
                percent = percent.unwrap_or(0)
            ),
            UpdateProgress::READY | UpdateProgress::WAITING => {
                tr!("providers.tcode_update_ready_short", version = version)
            }
            _ => tr!("providers.tcode_update_available", version = version),
        };
        let store = self.store.clone();

        crate::material::overlay_popover("tcode-update-popover", cx)
            .p_3()
            .trigger(
                Button::new("tcode-update-available")
                    .ghost_xs()
                    .icon(Icon::empty().path("icons/download.svg"))
                    .label(label)
                    .tooltip(tr!("providers.tcode_update_aria")),
            )
            .content(move |_, _, cx| {
                let release_url = release_url.clone();
                let act = |action: fn(&mut crate::store::WorkspaceStore)| {
                    let store = store.clone();
                    move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                        store.update(cx, |store, _| action(store));
                    }
                };
                let error = progress
                    .as_ref()
                    .and_then(|progress| progress.error.clone())
                    .unwrap_or_default();
                let way = status.way.clone();
                let mode = way.mode();
                let mut body = v_flex().w(px(320.)).gap_2().child(crate::typography::title(
                    tr!("providers.tcode_update_title"),
                    cx,
                ));
                let mut buttons = h_flex().gap_2().flex_wrap();
                fn secondary(text: impl IntoElement, cx: &App) -> gpui::Div {
                    crate::typography::secondary(text, false, cx)
                }
                match state.as_str() {
                    UpdateProgress::DOWNLOADING => {
                        body = body
                            .child(secondary(
                                tr!(
                                    "providers.tcode_update_downloading",
                                    version = version,
                                    percent = percent.unwrap_or(0)
                                ),
                                cx,
                            ))
                            .child(
                                Progress::new("tcode-update-progress")
                                    .small()
                                    .loading(percent.is_none())
                                    .value(percent.unwrap_or(0) as f32),
                            );
                    }
                    UpdateProgress::READY => {
                        body = body.child(secondary(
                            tr!("providers.tcode_update_ready", version = version),
                            cx,
                        ));
                        if mode == UpdateMode::NeedsElevation {
                            body =
                                body.child(secondary(tr!("providers.tcode_update_elevation"), cx));
                            if let Some(command) = way.command.clone() {
                                body = body.child(crate::typography::code(command, cx));
                            }
                        }
                        buttons = buttons
                            .child(
                                Button::new("tcode-update-restart")
                                    .primary_sm()
                                    .label(tr!("providers.tcode_update_restart"))
                                    .on_click(act(|store| store.apply_tcode_update(false))),
                            )
                            .child(
                                Button::new("tcode-update-when-idle")
                                    .outline_sm()
                                    .label(tr!("providers.tcode_update_when_idle"))
                                    .on_click(act(|store| store.apply_tcode_update(true))),
                            );
                    }
                    UpdateProgress::WAITING => {
                        body = body.child(secondary(
                            tr!("providers.tcode_update_waiting", version = version),
                            cx,
                        ));
                        buttons = buttons.child(
                            Button::new("tcode-update-restart-now")
                                .primary_sm()
                                .label(tr!("providers.tcode_update_restart_now"))
                                .on_click(act(|store| store.apply_tcode_update(false))),
                        );
                    }
                    UpdateProgress::APPLYING => {
                        body = body.child(secondary(
                            tr!("providers.tcode_update_applying", version = version),
                            cx,
                        ));
                    }
                    UpdateProgress::DOWNLOADED => {
                        let path = status.download.clone().unwrap_or_default();
                        body = body.child(secondary(
                            tr!("providers.tcode_update_downloaded", path = path),
                            cx,
                        ));
                        if !remote {
                            buttons = buttons.child(
                                Button::new("tcode-update-open")
                                    .primary_sm()
                                    .label(tr!("providers.tcode_update_open"))
                                    .on_click(act(|store| store.open_tcode_download())),
                            );
                        }
                    }
                    _ => {
                        if state == UpdateProgress::FAILED {
                            body = body.child(
                                crate::material::notice(crate::material::StatusTone::Warning, cx)
                                    .child(div().grow_min().text_secondary(false, cx).child(tr!(
                                        "providers.tcode_update_failed",
                                        error = error
                                    ))),
                            );
                        }
                        let download = match mode {
                            UpdateMode::InPlace => true,
                            UpdateMode::NeedsElevation => {
                                body = body
                                    .child(secondary(tr!("providers.tcode_update_elevation"), cx));
                                if let Some(command) = way.command.clone() {
                                    body = body.child(crate::typography::code(command, cx));
                                }
                                true
                            }
                            UpdateMode::DownloadOnly => {
                                body = body.child(secondary(
                                    tr!("providers.tcode_update_download_only"),
                                    cx,
                                ));
                                !remote
                            }
                            UpdateMode::Managed => {
                                if let Some(command) = way.command.clone() {
                                    body = body
                                        .child(secondary(tr!("providers.tcode_update_managed"), cx))
                                        .child(crate::typography::code(command, cx));
                                } else {
                                    body = body.child(secondary(
                                        tr!("providers.tcode_update_sandboxed"),
                                        cx,
                                    ));
                                }
                                false
                            }
                            UpdateMode::Image => {
                                body =
                                    body.child(secondary(tr!("providers.tcode_update_image"), cx));
                                false
                            }
                            UpdateMode::NotifyOnly => {
                                body = body.child(secondary(
                                    way.explanation
                                        .clone()
                                        .map(SharedString::from)
                                        .unwrap_or_else(|| {
                                            tr!("providers.tcode_update_message").into()
                                        }),
                                    cx,
                                ));
                                false
                            }
                        };
                        if download {
                            buttons = buttons.child(
                                Button::new("tcode-update-download")
                                    .primary_sm()
                                    .label(if state == UpdateProgress::FAILED {
                                        tr!("providers.tcode_update_retry")
                                    } else {
                                        tr!("providers.tcode_update_download")
                                    })
                                    .on_click(act(|store| store.download_tcode_update())),
                            );
                        }
                    }
                }
                body.child(
                    buttons.child(
                        Button::new("view-tcode-release")
                            .ghost_sm()
                            .label(tr!("providers.view_release"))
                            .on_click(move |_, _, cx| cx.open_url(&release_url)),
                    ),
                )
            })
    }
}
