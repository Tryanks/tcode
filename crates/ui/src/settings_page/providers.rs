use super::*;
use tcode_protocol::SettingsPatch;

impl SettingsPage {
    pub(super) fn render_providers(
        &mut self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let checked_at = self.store.read(cx).providers_checked_at();
        let checking = self.store.read(cx).providers_checking();
        let run = self.store.read(cx).provider_update_run();
        let automatic = self.store.read(cx).automatic_provider_updates();
        let compact = self.window_state.read(cx).compact;

        let mut header = crate::scene::hstack()
            .fill_width()
            .flex_wrap()
            .items_center()
            .gap(8.0)
            .child(
                block()
                    .grow()
                    .pad_left(crate::material::CARD_INSET)
                    .text_caption(cx)
                    .child(fade_text(tr!("settings.providers_section"))),
            );
        let checked = checked_at.map(|checked_at| {
            let ago = humanize_ago(
                self.store
                    .read(cx)
                    .host_now_secs(cx)
                    .saturating_sub(checked_at),
            );
            tr_s!("providers.checked", when = ago)
        });
        if let Some(checked) = crate::motion::shown("providers-checked", checked, window, cx) {
            header = header.child(checked.fade(crate::typography::secondary(
                fade_text(checked.value.clone()),
                compact,
                cx,
            )));
        }
        header = header.child(
            Button::new("add-acp-agent")
                .outline_xs()
                .icon(IconName::Plus)
                .label(tr!("providers.acp.add_agent"))
                .on_activate(cx.handler(|this, _, window, cx| {
                    this.open_acp_dialog(window, cx);
                })),
        );
        if let Some(update_all) = crate::motion::shown(
            "update-all-providers",
            (!automatic.is_empty()).then(|| automatic.clone()),
            window,
            cx,
        ) {
            let automatic = update_all.value.clone();
            header = header.child(
                update_all.fade(
                    Button::new("update-all-providers")
                        .outline_xs()
                        .loading(run.is_some())
                        .label(tr!("providers.update_all"))
                        .on_activate(cx.handler(move |this, _, _, cx| {
                            this.store
                                .update(cx, |store, _cx| store.update_providers(automatic.clone()));
                        })),
                ),
            );
        }
        header = header.child(
            Button::new("refresh-providers")
                .ghost_xs()
                .loading(checking)
                .icon(Icon::empty().path("icons/rotate-ccw.svg"))
                .tooltip(tr!("providers.refresh"))
                .on_activate(cx.handler(|this, _, _, cx| {
                    this.store.update(cx, |store, _cx| {
                        store.refresh_provider_status();
                        store.check_provider_versions();
                    });
                })),
        );

        let update_checks_disabled = self
            .store
            .read(cx)
            .settings()
            .provider_update_checks_disabled;
        let apart = self
            .store
            .read(cx)
            .host_takes(tcode_protocol::BuildVersion::checks_tcode_apart);
        let updates = vec![self.bool_setting(
            ("provider-update-checks", "reset-provider-update-checks"),
            (
                tr!("settings.provider_updates.title"),
                if apart {
                    tr!("settings.provider_updates.description")
                } else {
                    tr!("settings.provider_updates.description_with_tcode")
                },
            ),
            (!update_checks_disabled, true),
            cx,
            |checked| SettingsPatch::ProviderUpdateChecksDisabled(!checked),
        )];

        let harnesses: Vec<(SmolStr, HarnessId)> = {
            let store = self.store.read(cx);
            let profiles = store.all_provider_profiles();
            agent::ProviderKind::NATIVE
                .into_iter()
                .filter(|kind| profiles.iter().any(|profile| profile.kind == *kind))
                .map(HarnessId::Native)
                .chain(
                    store
                        .settings_installed_acp_agents()
                        .into_iter()
                        .map(|agent| HarnessId::Acp(agent.id)),
                )
                .map(|harness| (SmolStr::from(harness.key()), harness))
                .collect()
        };
        let page = cx.owner().downgrade();
        let store = self.store.clone();
        let provider_rows = crate::settings_rows::grouped_keyed(
            "harness-rows",
            harnesses,
            window,
            cx,
            |_, harness, _, cx| {
                let page = page.clone();
                let open = harness.clone();
                crate::provider_card::harness_row(
                    &store,
                    harness,
                    move |_, window, cx| {
                        _ = page.update(cx, |page, cx| page.open_harness(open.clone(), window, cx));
                    },
                    cx,
                )
            },
        );

        let mut section = vstack().fill_width().gap(12.0).child(header);
        if let Some(shown) = crate::motion::shown("provider-update-run", run, window, cx) {
            let run = &shown.value;
            section = section.child(shown.fold(kids!(vstack()
                        .fill_width()
                        .gap(8.0)
                        .pad_x(crate::material::CARD_INSET), crate::typography::secondary(
                            tr!(
                                "providers.update_progress",
                                provider = run
                                    .current
                                    .map(|provider| provider.display_name())
                                    .unwrap_or_default(),
                                completed = run.completed,
                                total = run.total
                            ),
                            compact,
                            cx,
                        ), crate::widgets::progress::Progress::new("provider-update-progress")
                                .value(100. * run.completed as f32 / run.total.max(1) as f32))));
        }
        if let Some(error) = self.store.read(cx).login_shell_unread() {
            section = section.child(
                crate::material::notice(crate::material::StatusTone::Warning, cx)
                    .dbg("providers-login-shell-unread")
                    .child(
                        block()
                            .grow_min()
                            .text_secondary(compact, cx)
                            .child(tr!("providers.login_shell_unread", error = error)),
                    ),
            );
        }
        section = section.child(crate::material::group(cx).child(provider_rows));
        section.child(block().pad_top(crate::material::section_gap(cx)).child(
            crate::settings_rows::settings_group(tr!("settings.updates_section"), updates, cx),
        ))
    }
}
