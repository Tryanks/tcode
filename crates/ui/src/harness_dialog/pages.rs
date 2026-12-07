use super::*;

impl HarnessDialog {
    pub(super) fn render_profile(
        &mut self,
        profile_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = self.store.read(cx);
        let Some(description) = describe(store, &self.harness) else {
            return crate::material::empty_row(crate::tr!("composer.loading"), cx)
                .into_any_element();
        };
        let builtin = profile_id == self.builtin_id();
        let endpoint = self.is_endpoint_profile(cx);
        let own = store.provider_profile_own_settings(&profile_id);
        let home = store.provider_profile_settings(&profile_id).home_path;
        let local = !store.is_remote();
        let mut column = v_flex().w_full().gap(crate::material::section_gap(cx));
        let trouble = store
            .provider_profile_snapshot(&profile_id)
            .filter(|snapshot| {
                matches!(
                    snapshot.status,
                    Some(ProviderStatusKind::Warning | ProviderStatusKind::Error)
                ) && !matches!(
                    snapshot.diagnostic,
                    Some(ProviderProbeDiagnostic::Unauthenticated)
                )
            })
            .map(|snapshot| crate::provider_status::snapshot_detail(&description, &snapshot))
            .filter(|detail| !detail.is_empty());
        if let Some(trouble) = trouble {
            column = column.child(
                crate::material::notice(cx.theme().warning, cx)
                    .debug_selector(|| "harness-banner-profile".into())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_secondary(false, cx)
                            .child(trouble),
                    ),
            );
        }
        column = column.children(if endpoint {
            Some(self.render_endpoint(&description, window, cx))
        } else {
            self.render_sign_in(&description, &profile_id, window, cx)
        });
        column = column.child(self.render_identity(&profile_id, window, cx));
        if !endpoint {
            column = column.child(self.render_models(&profile_id, window, cx));
        }
        let mut advanced = Vec::new();
        if let Some(variable) = description.config_dir_env.clone() {
            if builtin {
                advanced.push(self.field_row(
                    Field::ConfigDir,
                    crate::tr_s!("providers.harness.config_dir"),
                    Some(variable),
                    description.default_config_dir.clone(),
                    window,
                    cx,
                ));
            } else if let Some(home) = home {
                let shown = home.display().to_string();
                advanced.push(self.row(
                    crate::tr_s!("providers.harness.config_dir"),
                    Some(shown),
                    local.then(|| {
                        h_flex()
                            .w_full()
                            .justify_end()
                            .child(
                                Button::new("harness-reveal-home")
                                    .ghost()
                                    .xsmall()
                                    .label(crate::tr!("chat.reveal_in_file_manager"))
                                    .on_click(move |_, _, cx| cx.reveal_path(&home)),
                            )
                            .into_any_element()
                    }),
                    cx,
                ));
            }
        }
        if own.as_ref().is_some_and(|own| own.binary_path.is_some()) {
            advanced.push(self.field_row(
                Field::OwnBinary,
                crate::tr_s!("providers.harness.binary"),
                Some(crate::tr_s!("providers.harness.own_override")),
                None,
                window,
                cx,
            ));
        }
        if own.as_ref().is_some_and(|own| own.launch_args.is_some()) {
            advanced.push(self.field_row(
                Field::OwnArgs,
                crate::tr_s!("providers.launch_args"),
                Some(crate::tr_s!("providers.harness.own_override")),
                None,
                window,
                cx,
            ));
        }
        let env = self.profile_env(window, cx);
        let unreadable = self.secrets_unreadable(cx);
        advanced.push(
            v_flex()
                .w_full()
                .px(px(crate::material::CARD_INSET))
                .py(px(10.))
                .gap_1()
                .child(row_labels(
                    if endpoint {
                        crate::tr_s!("providers.harness.other_env")
                    } else {
                        crate::tr_s!("providers.env.title")
                    },
                    Some(crate::tr_s!("providers.harness.this_account").into()),
                    None,
                    self.compact(),
                    cx,
                ))
                .children(unreadable)
                .child(env)
                .into_any_element(),
        );
        column = column.child(self.group(
            Some(crate::tr_s!("providers.harness.advanced")),
            advanced,
            cx,
        ));
        if !builtin {
            let id = profile_id.clone();
            let (title, body) = if endpoint {
                (
                    crate::tr_s!("providers.harness.delete_endpoint"),
                    crate::tr_s!("providers.harness.delete_endpoint_body"),
                )
            } else {
                (
                    crate::tr_s!("providers.harness.delete_account"),
                    crate::tr_s!("providers.harness.delete_account_body"),
                )
            };
            column = column.child(self.danger_row(
                "harness-delete-profile",
                title,
                body,
                crate::tr_s!("providers.harness.delete"),
                cx.listener(move |this, _, window, cx| this.confirm_delete(id.clone(), window, cx)),
                cx,
            ));
        }
        column.into_any_element()
    }

    pub(super) fn render_add(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let endpoint_page = self.page == Page::AddEndpoint;
        let mut column = v_flex().w_full().gap_3();
        let presets = self.presets(cx);
        if endpoint_page {
            let mut tabs = TabBar::new("harness-presets").segmented();
            for (index, preset) in presets.iter().enumerate() {
                tabs = tabs.item(
                    TabItem::new(("harness-preset", index), preset.name.clone())
                        .selected(self.preset == Some(index))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.preset = Some(index);
                            this.seed_preset(window, cx);
                            cx.notify();
                        })),
                );
            }
            tabs = tabs.item(
                TabItem::new(
                    "harness-preset-custom",
                    crate::tr_s!("providers.harness.custom"),
                )
                .selected(self.preset.is_none())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.preset = None;
                    this.seed_preset(window, cx);
                    cx.notify();
                })),
            );
            column = column.child(tabs).child(crate::typography::secondary(
                match self.preset.and_then(|index| presets.get(index)) {
                    Some(preset) => {
                        crate::tr_s!("providers.harness.preset_help", name = preset.name.clone())
                    }
                    None => crate::tr_s!("providers.third_party.custom_help"),
                },
                false,
                cx,
            ));
        } else {
            column = column.child(crate::typography::secondary(
                crate::tr!("providers.harness.add_account_help"),
                false,
                cx,
            ));
        }
        let mut rows = vec![self.field_row(
            Field::AddName,
            crate::tr_s!("providers.harness.name"),
            None,
            (!endpoint_page).then(|| crate::tr_s!("providers.account.name_hint")),
            window,
            cx,
        )];
        if endpoint_page {
            rows.push(self.field_row(
                Field::AddBaseUrl,
                crate::tr_s!("providers.third_party.base_url"),
                None,
                None,
                window,
                cx,
            ));
            rows.push(self.field_row(
                Field::AddModel,
                crate::tr_s!("providers.third_party.model"),
                None,
                None,
                window,
                cx,
            ));
            rows.push(self.field_row(
                Field::AddKey,
                crate::tr_s!("providers.third_party.key"),
                None,
                Some(crate::tr_s!("providers.third_party.key_hint")),
                window,
                cx,
            ));
        }
        rows.push(
            ToggleRow::new(
                "harness-inherit-config",
                crate::tr_s!("providers.inherit_config"),
                self.inherit_config,
                self.compact(),
                cx.listener(|this, checked: &bool, _, cx| {
                    this.inherit_config = *checked;
                    cx.notify();
                }),
            )
            .into_any_element(),
        );
        column = column.child(crate::material::grouped(rows, cx));
        if let Some(error) = self.add_error.clone() {
            column = column.child(
                div()
                    .text_secondary(false, cx)
                    .text_color(cx.theme().danger_foreground)
                    .child(error),
            );
        }
        column
            .child(
                h_flex().w_full().justify_end().gap_2().child(
                    Button::new("harness-add")
                        .debug_selector(|| "harness-add".into())
                        .primary()
                        .small()
                        .loading(self.adding)
                        .label(if endpoint_page {
                            crate::tr!("providers.harness.add")
                        } else {
                            crate::tr!("providers.login.sign_in")
                        })
                        .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                ),
            )
            .into_any_element()
    }
}
