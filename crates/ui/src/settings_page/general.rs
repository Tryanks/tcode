use super::*;
use crate::motion::STEP;
use tcode_protocol::SettingsPatch;

impl SettingsPage {
    pub(super) fn render_general(&mut self, cx: &mut Context<Self>) -> gpui::Div {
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
        }
        v_flex()
            .gap(crate::material::section_gap(cx))
            .child(crate::settings_rows::settings_group(
                crate::tr!("settings.appearance_section"),
                appearance,
                cx,
            ))
            .child(crate::settings_rows::settings_group(
                crate::tr!("settings.device_section"),
                device,
                cx,
            ))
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
                crate::tr!("settings.inactive_frame_throttle.title"),
                crate::tr!("settings.inactive_frame_throttle.description"),
            ),
            (!throttle_disabled, true),
            cx,
            |checked| SettingsPatch::InactiveFrameThrottleDisabled(!checked),
        )];
        let migration = self.store.read(cx).storage_migration().cloned();
        let migration = crate::motion::shown("storage-migration", migration, STEP, window, cx)
            .map(|shown| shown.fold(self.storage_migration_group(&shown.value, cx)));
        v_flex()
            .gap(crate::material::section_gap(cx))
            .children(migration)
            .children(self.disk_usage_groups(window, cx))
            .child(crate::settings_rows::settings_group(
                crate::tr!("settings.performance_section"),
                performance,
                cx,
            ))
            .child(crate::settings_rows::settings_group(
                crate::tr!("settings.reset_section"),
                vec![self.restore_all_row(cx)],
                cx,
            ))
    }

    pub(super) fn storage_migration_group(
        &self,
        migration: &tcode_protocol::StorageMigration,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let compact = self.window_state.read(cx).compact;
        let percent = 100. * migration.moved as f32 / migration.total.max(1) as f32;
        let row = crate::material::group_row_stacked(cx)
            .debug_selector(|| "storage-migration".into())
            .child(
                gpui_base::h_flex()
                    .w_full()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_caption(cx)
                            .child(crate::widgets::fade_text(crate::tr!(
                                "settings.storage_migration.title"
                            ))),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_meta_mono(compact, cx)
                            .child(format!("{}%", percent.floor() as u32)),
                    ),
            )
            .child(
                crate::widgets::progress::Progress::new("storage-migration-progress")
                    .small()
                    .value(percent),
            )
            .when(migration.waiting_for_space, |row| {
                row.child(
                    div()
                        .text_secondary(compact, cx)
                        .child(crate::tr!("settings.storage_migration.waiting_for_space")),
                )
            });
        crate::settings_rows::settings_group(
            crate::tr!("settings.storage_migration.section"),
            vec![row.into_any_element()],
            cx,
        )
    }

    pub(super) fn restore_all_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let row = self.flip_row("restore-all", cx);
        let layout = row.row(
            crate::settings_rows::row_labels(
                crate::tr!("settings.reset_all"),
                Some(crate::tr!("settings.restore_description").into()),
                None,
                row.compact(),
                cx,
            ),
            Button::new("restore-defaults")
                .danger()
                .outline()
                .small()
                .label(crate::tr!("settings.restore"))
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
                crate::tr!("settings.title_generation.title"),
                crate::tr!("settings.title_generation.description"),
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
            (
                crate::tr!("settings.device_name.title"),
                crate::tr!("settings.device_name.description"),
            ),
            reset,
            Some("settings-device-name-row"),
            |row, cx| {
                row.field(
                    Input::new(&self.device_name_input.state)
                        .placeholder(crate::tr!("settings.device_name.placeholder")),
                    cx,
                )
                .into_any_element()
            },
            cx,
        )
    }

    pub(super) fn system_notifications_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let enabled = DevicePreferences::system_notifications(cx);
        let compact = self.window_state.read(cx).compact;
        ToggleRow::new(
            "system-notifications",
            crate::tr!("settings.system_notifications.title"),
            enabled,
            compact,
            |enabled: &bool, _, cx| DevicePreferences::set_system_notifications(*enabled, cx),
        )
        .description(crate::tr!("settings.system_notifications.description"))
        .reset(crate::settings_rows::reset_action(
            "reset-system-notifications",
            enabled,
            |_, _, cx| DevicePreferences::set_system_notifications(false, cx),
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
                crate::tr!("settings.remote_attachment_limit.title"),
                crate::tr!("settings.remote_attachment_limit.description"),
            ),
            reset,
            Some("settings-remote-attachment-limit-row"),
            |_, _| {
                crate::widgets::input::NumberInput::new(&self.remote_attachment_limit_input.state)
                    .accessibility_label(crate::tr!("settings.remote_attachment_limit.title"))
                    .into_any_element()
            },
            cx,
        )
    }

    pub(super) fn render_tcode_update_popover(&self, cx: &mut Context<Self>) -> AnyElement {
        let status = self.store.read(cx).tcode_update_status();
        let version = status.latest.unwrap_or_default();
        let release_url = status.release_url.unwrap_or_default();

        crate::material::overlay_popover("tcode-update-popover", cx)
            .p_3()
            .trigger(
                Button::new("tcode-update-available")
                    .ghost()
                    .xsmall()
                    .icon(Icon::empty().path("icons/download.svg"))
                    .label(crate::tr!(
                        "providers.tcode_update_available",
                        version = version
                    ))
                    .tooltip(crate::tr!("providers.tcode_update_aria")),
            )
            .content(move |_, _, cx| {
                let release_url = release_url.clone();
                v_flex()
                    .w(px(320.))
                    .gap_2()
                    .child(
                        div()
                            .text_title(cx)
                            .child(crate::tr!("providers.tcode_update_title")),
                    )
                    .child(
                        div()
                            .text_secondary(false, cx)
                            .child(crate::tr!("providers.tcode_update_message")),
                    )
                    .child(
                        Button::new("view-tcode-release")
                            .primary()
                            .small()
                            .label(crate::tr!("providers.view_release"))
                            .on_click(move |_, _, cx| cx.open_url(&release_url)),
                    )
            })
            .into_any_element()
    }
}
