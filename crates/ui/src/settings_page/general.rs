use super::*;
use tcode_protocol::SettingsPatch;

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
        let mut appearance = vec![
            self.language_row(language.as_deref(), cx),
            self.theme_row(theme, cx),
        ];
        if self.window_state.read(cx).glass_available {
            appearance.push(self.glass_effect_row(cx));
        }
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
        kids!(
            v_flex().gap(crate::material::section_gap(cx)),
            crate::settings_rows::settings_group(t!("appearance_section"), appearance, cx,),
            crate::settings_rows::settings_group(t!("device_section"), device, cx,)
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

    fn glass_effect_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let enabled = DevicePreferences::glass_effect(cx);
        ToggleRow::new(
            "glass-effect",
            t!("glass_effect.title"),
            enabled,
            self.window_state.read(cx).compact,
            |enabled: &bool, _, cx| DevicePreferences::set_glass_effect(*enabled, cx),
        )
        .description(t!("glass_effect.description"))
        .reset(crate::settings_rows::reset_action(
            "reset-glass-effect",
            !enabled,
            |_, _, cx| DevicePreferences::set_glass_effect(true, cx),
        ))
        .into_any_element()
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
}
