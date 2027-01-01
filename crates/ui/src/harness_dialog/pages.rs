use super::*;
impl HarnessDialog {
    pub(super) fn render_profile(
        &mut self,
        profile_id: String,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let store = self.store.read(cx);
        let Some(description) = describe(store, &self.harness) else {
            return crate::material::empty_row(tr!("composer.loading"), cx).widget();
        };
        let builtin = profile_id == self.builtin_id();
        let endpoint = self.is_endpoint_profile(cx);
        let own = store.provider_profile_own_settings(&profile_id);
        let home = store.provider_profile_settings(&profile_id).home_path;
        let local = !store.is_remote();
        let mut column = vstack().fill_width().gap(crate::material::section_gap(cx));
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
                crate::material::notice(crate::material::StatusTone::Warning, cx)
                    .dbg("harness-banner-profile")
                    .child(block().grow_min().text_secondary(false, cx).child(trouble)),
            );
        }
        column = column.children(if endpoint {
            Some(self.render_endpoint(&description, window, cx))
        } else {
            self.render_sign_in(&description, &profile_id, window, cx)
        });
        column = column.child(self.render_identity(&profile_id, window, cx));
        if !builtin {
            column = column.children(self.render_models(Some(&profile_id), window, cx));
        }
        let mut advanced = Vec::new();
        if let Some(variable) = description.config_dir_env.clone() {
            if builtin {
                advanced.push(self.field_row(
                    Field::ConfigDir,
                    ts!("config_dir"),
                    Some(variable),
                    description.default_config_dir.clone(),
                    window,
                    cx,
                ));
            } else if let Some(home) = home {
                let shown = home.display().to_string();
                advanced.push(self.row(
                    ts!("config_dir"),
                    Some(shown),
                    local.then(|| {
                        hstack()
                            .fill_width()
                            .justify_end()
                            .child(
                                Button::new("harness-reveal-home")
                                    .ghost_xs()
                                    .label(tr!("chat.reveal_in_file_manager"))
                                    .on_activate(move |_, _, cx| {
                                        crate::host_file::reveal(&home, cx)
                                    }),
                            )
                            .widget()
                    }),
                    cx,
                ));
            }
        }
        if own.as_ref().is_some_and(|own| own.binary_path.is_some()) {
            advanced.push(self.field_row(
                Field::OwnBinary,
                ts!("binary"),
                Some(ts!("own_override")),
                None,
                window,
                cx,
            ));
        }
        if own.as_ref().is_some_and(|own| own.launch_args.is_some()) {
            advanced.push(self.field_row(
                Field::OwnArgs,
                tr_s!("providers.launch_args"),
                Some(ts!("own_override")),
                None,
                window,
                cx,
            ));
        }
        let env = self.profile_env(window, cx);
        let unreadable = self.secrets_unreadable(cx);
        advanced.push(
            vstack()
                .fill_width()
                .pad_x(crate::material::CARD_INSET)
                .pad_y(10.)
                .gap(4.0)
                .child(row_labels(
                    if endpoint {
                        ts!("other_env")
                    } else {
                        tr_s!("providers.env.title")
                    },
                    Some(ts!("this_account").into()),
                    None,
                    self.compact(),
                    cx,
                ))
                .children(unreadable)
                .child(env)
                .widget(),
        );
        column = column.child(self.group(Some(ts!("advanced")), advanced, cx));
        if !builtin {
            let id = profile_id.clone();
            let (title, body) = if endpoint {
                (ts!("delete_endpoint"), ts!("delete_endpoint_body"))
            } else {
                (ts!("delete_account"), ts!("delete_account_body"))
            };
            column = column.child(self.danger_row(
                "harness-delete-profile",
                title,
                body,
                ts!("delete"),
                cx.handler(move |this, _, window, cx| this.confirm_delete(id.clone(), window, cx)),
                cx,
            ));
        }
        column.widget()
    }

    pub(super) fn render_add(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let endpoint_page = self.page == Page::AddEndpoint;
        let mut column = vstack().fill_width().gap(12.0);
        let presets = self.presets(cx);
        if endpoint_page {
            let mut tabs = TabBar::new("harness-presets").segmented();
            for (index, preset) in presets.iter().enumerate() {
                tabs = tabs.item(
                    TabItem::new(("harness-preset", index), preset.name.clone())
                        .selected(self.preset == Some(index))
                        .on_activate(cx.handler(move |this, _, window, cx| {
                            this.preset = Some(index);
                            this.seed_preset(window, cx);
                            cx.changed();
                        })),
                );
            }
            tabs = tabs.item(
                TabItem::new("harness-preset-custom", ts!("custom"))
                    .selected(self.preset.is_none())
                    .on_activate(cx.handler(|this, _, window, cx| {
                        this.preset = None;
                        this.seed_preset(window, cx);
                        cx.changed();
                    })),
            );
            column = column.child(tabs).child(crate::typography::secondary(
                match self.preset.and_then(|index| presets.get(index)) {
                    Some(preset) => {
                        ts!("preset_help", name = preset.name.clone())
                    }
                    None => tr_s!("providers.third_party.custom_help"),
                },
                false,
                cx,
            ));
        } else {
            column = column.child(crate::typography::secondary(
                t!("add_account_help"),
                false,
                cx,
            ));
        }
        let mut rows = vec![self.field_row(
            Field::AddName,
            ts!("name"),
            None,
            (!endpoint_page).then(|| tr_s!("providers.account.name_hint")),
            window,
            cx,
        )];
        if endpoint_page {
            rows.push(self.field_row(
                Field::AddBaseUrl,
                tr_s!("providers.third_party.base_url"),
                None,
                None,
                window,
                cx,
            ));
            rows.push(self.field_row(
                Field::AddModel,
                tr_s!("providers.third_party.model"),
                None,
                None,
                window,
                cx,
            ));
            rows.push(self.field_row(
                Field::AddKey,
                tr_s!("providers.third_party.key"),
                None,
                Some(tr_s!("providers.third_party.key_hint")),
                window,
                cx,
            ));
        }
        rows.push(
            ToggleRow::new(
                "harness-inherit-config",
                tr_s!("providers.inherit_config"),
                self.inherit_config,
                self.compact(),
                cx.handler(|this, checked: &bool, _, cx| {
                    this.inherit_config = *checked;
                    cx.changed();
                }),
            )
            .widget(),
        );
        column = column.child(crate::material::grouped(rows, cx));
        if let Some(error) = self.add_error.clone() {
            column = column.child(
                block()
                    .text_secondary(false, cx)
                    .ink(cx.theme().danger_foreground)
                    .child(error),
            );
        }
        column
            .child(
                hstack().fill_width().justify_end().gap(8.0).child(
                    Button::new_dbg("harness-add")
                        .primary_sm()
                        .loading(self.adding)
                        .label(if endpoint_page {
                            t!("add")
                        } else {
                            tr!("providers.login.sign_in")
                        })
                        .on_activate(cx.handler(|this, _, window, cx| this.add(window, cx))),
                ),
            )
            .widget()
    }
}
