use super::*;
impl HarnessDialog {
    pub(super) fn render_run(
        &mut self,
        description: &HarnessDescription,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let shared = self.lists_accounts(cx);
        let mut rows = Vec::new();
        rows.extend(self.default_permission_row(description, cx));
        if let Some(binary) = description.binary_name.clone() {
            rows.push(self.field_row(
                Field::Binary,
                ts!("binary"),
                shared.then(|| ts!("all_accounts")),
                Some(ts!("binary_placeholder", binary = binary)),
                window,
                cx,
            ));
        }
        if !shared && let Some(variable) = description.config_dir_env.clone() {
            rows.push(self.field_row(
                Field::ConfigDir,
                ts!("config_dir"),
                Some(variable),
                description.default_config_dir.clone(),
                window,
                cx,
            ));
        }
        if description.launch_args {
            rows.push(self.field_row(
                Field::LaunchArgs,
                tr_s!("providers.launch_args"),
                shared.then(|| ts!("all_accounts")),
                None,
                window,
                cx,
            ));
        }
        for toggle in description.toggles.clone() {
            let enabled = self
                .store
                .read(cx)
                .provider_profile_settings(self.builtin_id())
                .toggle(&toggle);
            let builtin = self.builtin_id().to_owned();
            let id = toggle.clone();
            let selector = format!("harness-toggle-{toggle}");
            rows.push(
                block()
                    .fill_width()
                    .test_id(move || selector.clone())
                    .child(
                        ToggleRow::new(
                            ss!("harness-toggle-{toggle}"),
                            tr_s!(&format!("providers.toggle.{toggle}")),
                            enabled,
                            self.compact(),
                            cx.handler(move |this, checked: &bool, _, cx| {
                                this.update_profile(
                                    builtin.clone(),
                                    ProfileSettingsPatch::SetToggle {
                                        id: id.clone(),
                                        enabled: *checked,
                                    },
                                    cx,
                                )
                            }),
                        )
                        .description(tr_s!(&format!("providers.toggle.{toggle}_help"))),
                    )
                    .widget(),
            );
        }
        let env = self.harness_env(window, cx);
        let unreadable = self.secrets_unreadable(cx);
        rows.push(
            kids!(
                vstack()
                    .fill_width()
                    .pad_x(crate::material::CARD_INSET)
                    .pad_y(10.)
                    .gap(4.0),
                row_labels(
                    tr_s!("providers.env.title"),
                    shared.then(|| ts!("all_accounts").into()),
                    None,
                    self.compact(),
                    cx,
                ),
                ..unreadable,
                env
            )
            .widget(),
        );
        vstack()
            .fill_width()
            .dbg("harness-run")
            .child(self.group(Some(ts!("run")), rows, cx))
            .widget()
    }

    pub(super) fn default_permission_row(
        &self,
        description: &HarnessDescription,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let tcode_protocol::HarnessPermission {
            id,
            options,
            recommended,
        } = description.permission.clone()?;
        let builtin = self.builtin_id().to_owned();
        let chosen = self
            .store
            .read(cx)
            .provider_profile_settings(&builtin)
            .default_permission
            .clone();
        let current = chosen.clone().or(recommended);
        let selected = options
            .iter()
            .find(|option| Some(&option.value) == current.as_ref())
            .map(|option| crate::i18n::permission_option(&id, option).0)
            .unwrap_or_default();
        let options = options
            .iter()
            .map(|option| {
                let (label, description) = crate::i18n::permission_option(&id, option);
                crate::settings_rows::SelectRowOption {
                    value: option.value.clone(),
                    id: ss!("harness-permission-{}", option.value),
                    label: label.into(),
                    description: description.map(Into::into),
                    selected: Some(&option.value) == current.as_ref(),
                }
            })
            .collect();
        let reset = crate::settings_rows::reset_action(
            "harness-permission-reset",
            chosen.is_some(),
            cx.handler({
                let builtin = builtin.clone();
                move |this, _, _, cx| {
                    this.update_profile(
                        builtin.clone(),
                        ProfileSettingsPatch::SetDefaultPermission(None),
                        cx,
                    )
                }
            }),
        );
        let dialog = cx.owner();
        let compact = self.compact();
        Some(
            crate::settings_rows::SelectRow::new(
                "harness-permission",
                ts!("default_permission"),
                selected,
                options,
                move |value, _, cx| {
                    dialog.update(cx, |this, cx| {
                        this.update_profile(
                            builtin.clone(),
                            ProfileSettingsPatch::SetDefaultPermission(Some(value)),
                            cx,
                        )
                    })
                },
            )
            .menu_width(320.)
            .description(ts!("default_permission_help"))
            .reset(reset)
            .render_with(
                crate::settings_rows::flip_row(&self.motion, "harness-permission", compact),
                cx,
            ),
        )
    }

    pub(super) fn render_native_mcp(&self, cx: &mut ModelCx<Self>) -> Option<Widget> {
        let rows = match self.native_mcp.as_ref()? {
            Ok(servers) if servers.is_empty() => {
                vec![self.row(ts!("native_mcp_empty"), None, None, cx)]
            }
            Ok(servers) => servers
                .iter()
                .map(|server| {
                    let selector = format!("harness-native-mcp-{}", server.name);
                    let target = if server.enabled {
                        server.target.clone()
                    } else {
                        ts!("native_mcp_off", target = server.target)
                    };
                    block()
                        .fill_width()
                        .test_id(move || selector.clone())
                        .child(self.row(server.name.clone(), Some(target), None, cx))
                        .widget()
                })
                .collect(),
            Err(error) => vec![self.row(ts!("native_mcp_failed"), Some(error.clone()), None, cx)],
        };
        let name = harness_name(self.store.read(cx), &self.harness);
        let help = if self.lists_accounts(cx) {
            t!("native_mcp_help_default", name = name)
        } else {
            t!("native_mcp_help", name = name)
        };
        Some(
            kids!(
                vstack().fill_width().dbg("harness-native-mcp"),
                self.group(Some(ts!("native_mcp")), rows, cx),
                crate::settings_rows::footnote(help, self.compact(), cx)
            )
            .widget(),
        )
    }

    pub(super) fn render_integrations(
        &self,
        description: &HarnessDescription,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let mut rows = Vec::new();
        let name = harness_name(self.store.read(cx), &self.harness);
        if description.plugins.manages() {
            let builtin = self.builtin_id().to_owned();
            rows.push(
                kids!(
                    crate::material::accessible_clickable(
                        crate::material::group_row(cx),
                        "harness-plugins",
                        fuju::Role::Button,
                        ts!("plugins"),
                        cx,
                    )
                    .dbg("harness-plugins")
                    .pointer(),
                    crate::material::row_hover(0., cx),
                    row_labels(
                        ts!("plugins"),
                        Some(ts!("plugins_help").into()),
                        None,
                        self.compact(),
                        cx,
                    ),
                    crate::muted_icon(IconName::ChevronRight, cx)
                )
                .on_activate(cx.handler(move |this, _, window, cx| {
                    this.manage_plugins(builtin.clone(), window, cx)
                }))
                .widget(),
            );
        }
        if description.native_computer_use {
            rows.push(self.row(
                ts!("computer_use"),
                Some(tr_s!("providers.native_computer_use", name = name)),
                None,
                cx,
            ));
        }
        (!rows.is_empty()).then(|| self.group(Some(ts!("integrations")), rows, cx))
    }

    pub(super) fn danger_row(
        &self,
        id: &'static str,
        title: String,
        body: String,
        action: String,
        on_click: impl Fn(&crate::scene::Activation, &mut Surface, &mut ClientUi) + 'static,
        cx: &ClientUi,
    ) -> Widget {
        crate::material::grouped(
            vec![
                kids!(
                    crate::material::group_row(cx),
                    row_labels(title, Some(body.into()), None, self.compact(), cx,),
                    Button::new(id)
                        .test_id(move || id.into())
                        .danger()
                        .xsmall()
                        .label(action)
                        .on_activate(on_click)
                )
                .widget(),
            ],
            cx,
        )
        .widget()
    }
}
