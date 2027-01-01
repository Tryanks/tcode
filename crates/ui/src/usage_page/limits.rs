use super::*;
use crate::time::humanize_ago;

impl UsagePage {
    pub(super) fn limits(
        &self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let hosts = self.shown(cx);
        let several = hosts.len() > 1;
        let mut page = vstack().fill_width().gap(crate::material::section_gap(cx));
        for store in &hosts {
            page = page.child(self.host_limits(store, several, window, cx));
        }
        let compact = self.window_state.read(cx).compact;
        let unreachable = self.unreachable(cx);
        page.when(!unreachable.is_empty(), |page| {
            page.child(
                vstack()
                    .gap(4.0)
                    .pad_left(crate::material::CARD_INSET)
                    .text_secondary(compact, cx)
                    .children(unreachable),
            )
        })
    }

    fn host_limits(
        &self,
        entity: &Model<WorkspaceStore>,
        several: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let title = if several {
            crate::machines::host_title(entity, cx)
        } else {
            tr!("usage.section").into()
        };
        let store = entity.read(cx);
        let host = store.host_key();
        let host = host.name();
        let writable = store.can_manage_host();
        let profiles = account_profiles(store);
        let rows: Vec<(String, String, agent::ProviderKind, _, bool)> = profiles
            .iter()
            .map(|profile| {
                (
                    profile.id.clone(),
                    store.provider_profile_display_name(&profile.id),
                    profile.kind,
                    store.provider_usage(&profile.id),
                    store.usage_checking(&profile.id),
                )
            })
            .collect();
        let updated_at = rows
            .iter()
            .filter_map(|(_, _, _, usage, _)| usage.as_ref().map(|usage| usage.fetched_at))
            .max();
        let checking = rows.iter().any(|(_, _, _, _, checking)| *checking);
        let compact = self.window_state.read(cx).compact;

        let mut header = crate::scene::hstack()
            .fill_width()
            .items_center()
            .gap(8.0)
            .child(
                block()
                    .grow()
                    .pad_left(crate::material::CARD_INSET)
                    .text_caption(cx)
                    .child(fade_text(title)),
            );
        let updated = updated_at.map(|updated_at| {
            let ago = humanize_ago(entity.read(cx).host_now_secs(cx).saturating_sub(updated_at));
            tr_s!("usage.updated", when = ago)
        });
        if let Some(updated) =
            crate::motion::shown(ss!("usage-updated-{host}"), updated, window, cx)
        {
            header = header.child(updated.fade(crate::typography::secondary(
                fade_text(updated.value.clone()),
                compact,
                cx,
            )));
        }
        header = header.when(!compact, |header| {
            header.child(
                Button::new(ss!("refresh-usage-{host}"))
                    .ghost_xs()
                    .loading(checking)
                    .disabled(!writable)
                    .icon(Icon::empty().path("icons/rotate-ccw.svg"))
                    .tooltip(tr!("usage.refresh"))
                    .on_activate({
                        let store = entity.clone();
                        move |_, _, cx| store.update(cx, |store, _| store.refresh_provider_usage())
                    }),
            )
        });

        let mut section = vstack().fill_width().child(header);
        if let Some(none) =
            crate::motion::shown_if(ss!("usage-no-profiles-{host}"), rows.is_empty(), window, cx)
        {
            section = section.child(block().fill_width().pad_top(12.0).child(none.fade(
                crate::material::grouped(
                    vec![self.usage_note_row(
                        if several {
                            tr_s!("usage.no_data")
                        } else {
                            tr_s!("usage.no_profiles")
                        },
                        None,
                        cx,
                    )],
                    cx,
                ),
            )));
        }
        let cards = rows
            .into_iter()
            .map(|row| (SmolStr::from(row.0.clone()), row));
        let cards = crate::motion::keyed(
            ss!("usage-cards-{host}"),
            cards,
            window,
            cx,
            |_, (profile_id, name, kind, usage, checking), window, cx| {
                block()
                    .fill_width()
                    .pad_top(12.0)
                    .child(self.usage_card(
                        entity,
                        profile_id,
                        name,
                        *kind,
                        usage.as_ref(),
                        *checking,
                        window,
                        cx,
                    ))
                    .widget()
            },
        );
        section.child(cards.render(vstack().fill_width()))
    }

    #[allow(clippy::too_many_arguments)]
    fn usage_card(
        &self,
        store: &Model<WorkspaceStore>,
        profile_id: &str,
        name: &str,
        kind: agent::ProviderKind,
        usage: Option<&tcode_core::usage::ProviderUsage>,
        checking: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let card_id = crate::scene::ViewKey::from(ss!(
            "usage-card-{}-{profile_id}",
            store.read(cx).host_key().name()
        ));
        let plan = crate::motion::shown(
            (card_id.clone(), "plan"),
            usage.and_then(|u| u.plan.clone()),
            window,
            cx,
        );
        let header = self.usage_card_header(store, profile_id, name, kind, plan, cx);
        let reported = usage.filter(|usage| {
            usage.error.is_some()
                || !usage.windows.is_empty()
                || !usage.credits.is_empty()
                || usage.resets.is_some()
        });
        let error = crate::motion::shown(
            (card_id.clone(), "error"),
            reported.and_then(|usage| usage.error.clone()),
            window,
            cx,
        );
        let hairline =
            |cx: &ClientUi| crate::material::row_hairline(crate::material::CARD_INSET, cx);
        let slot = match reported {
            Some(_) => "windows",
            None if checking => "checking",
            None => "no-data",
        };
        let body = crate::motion::cross_fade(
            (card_id.clone(), "body"),
            slot,
            window,
            cx,
            |slot, window, cx| match *slot {
                "windows" => {
                    let error = match error.as_ref() {
                        Some(error) => error.fold(kids!(
                            block(),
                            hairline(cx),
                            self.usage_note_row(
                                tr_s!("usage.unavailable"),
                                Some(error.value.clone()),
                                cx,
                            )
                        )),
                        None => crate::empty(),
                    };
                    let now = store.read(cx).host_now_secs(cx);
                    let windows = reported
                        .into_iter()
                        .flat_map(|usage| usage.windows.iter())
                        .map(|window| {
                            (
                                SmolStr::from(crate::usage::window_label(window)),
                                window.clone(),
                            )
                        });
                    let windows = crate::motion::keyed(
                        (card_id.clone(), "windows"),
                        windows,
                        window,
                        cx,
                        |_, window, _, cx| {
                            crate::settings_rows::hairlined(
                                self.usage_window_row(window, now, cx),
                                cx,
                            )
                        },
                    );
                    let credits = reported
                        .into_iter()
                        .flat_map(|usage| usage.credits.iter())
                        .map(|credit| {
                            crate::settings_rows::hairlined(
                                self.usage_credit_row(credit, now, cx),
                                cx,
                            )
                        })
                        .collect::<Vec<_>>();
                    let resets = reported
                        .and_then(|usage| usage.resets.as_ref())
                        .map(|resets| {
                            crate::settings_rows::hairlined(
                                self.usage_resets_row(store, profile_id, resets, checking, now, cx),
                                cx,
                            )
                        });
                    kids!(
                        vstack().fill_width(),
                        error,
                        windows.render(vstack().fill_width()),
                        ..credits,
                        ..resets
                    )
                    .widget()
                }
                slot => kids!(
                    vstack().fill_width(),
                    hairline(cx),
                    self.usage_note_row(
                        if slot == "checking" {
                            tr_s!("usage.checking")
                        } else {
                            tr_s!("usage.no_data")
                        },
                        None,
                        cx,
                    )
                )
                .widget(),
            },
        );
        block()
            .id(card_id)
            .child(crate::material::grouped(vec![header, body], cx))
            .widget()
    }

    fn usage_card_header(
        &self,
        store: &Model<WorkspaceStore>,
        profile_id: &str,
        name: &str,
        kind: agent::ProviderKind,
        plan: Option<crate::motion::Shown<String>>,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let muted = cx.theme().muted_foreground;
        let compact = self.window_state.read(cx).compact;
        kids!(
            crate::material::group_row(cx).text_body(compact, cx),
            crate::provider_card::profile_glyph(store.read(cx), kind, Some(profile_id),),
            block().grow().child(fade_text(name.to_owned()))
        )
        .when_some(plan, |row, plan| {
            row.child(plan.fade(crate::material::semantic_chip(
                crate::usage::plan_label(&plan.value),
                cx.theme().muted,
                muted,
                cx,
            )))
        })
        .widget()
    }

    fn usage_window_row(
        &self,
        window: &tcode_core::usage::UsageWindow,
        now: u64,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let compact = self.window_state.read(cx).compact;
        let label = crate::usage::window_label(window);
        kids!(
            crate::material::group_row_stacked(cx),
            kids!(
                crate::scene::hstack()
                    .fill_width()
                    .items_start()
                    .justify_between()
                    .gap(12.0),
                vstack()
                    .gap(2.0)
                    .child(crate::typography::caption(fade_text(label.clone()), cx))
                    .when_some(crate::usage::timing_label(window, now, cx), |col, label| {
                        col.child(crate::typography::secondary(label, compact, cx))
                    }),
                block()
                    .fixed()
                    .text_meta_mono(compact, cx)
                    .child(crate::usage::amount_label(window, cx))
            ),
            crate::usage::window_bar(ss!("usage-window-{label}"), window, now, cx)
        )
        .widget()
    }

    fn usage_credit_row(
        &self,
        credit: &tcode_core::usage::UsageCredit,
        now: u64,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let compact = self.window_state.read(cx).compact;
        kids!(
            crate::material::group_row_stacked(cx),
            kids!(
                crate::scene::hstack()
                    .fill_width()
                    .items_start()
                    .justify_between()
                    .gap(12.0),
                vstack()
                    .gap(2.0)
                    .child(crate::typography::caption(
                        fade_text(crate::usage::credit_label(credit)),
                        cx
                    ))
                    .when_some(crate::usage::credit_timing(credit, now), |col, label| {
                        col.child(crate::typography::secondary(label, compact, cx))
                    }),
                block()
                    .fixed()
                    .text_meta_mono(compact, cx)
                    .child(crate::usage::credit_amount(credit))
            )
        )
        .widget()
    }

    #[allow(clippy::too_many_arguments)]
    fn usage_resets_row(
        &self,
        store: &Model<WorkspaceStore>,
        profile_id: &str,
        resets: &tcode_core::usage::UsageResets,
        checking: bool,
        now: u64,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let compact = self.window_state.read(cx).compact;
        let writable = store.read(cx).can_manage_host();
        let profile_id = profile_id.to_owned();
        let redeeming = store.clone();
        let redeem = (resets.redeemable && writable).then(|| {
            Button::new(ss!(
                "usage-redeem-reset-{}-{profile_id}",
                store.read(cx).host_key().name()
            ))
            .ghost_xs()
            .label(tr!("usage.resets.use"))
            .loading(checking)
            .disabled(checking)
            .on_activate(cx.handler(move |_, _, window, cx| {
                let store = redeeming.clone();
                let profile_id = profile_id.clone();
                window.confirm_dialog(
                    cx,
                    crate::overlay::ConfirmSpec::new(
                        tr!("usage.resets.confirm_title"),
                        tr!("usage.resets.confirm_body"),
                        tr!("usage.resets.use"),
                        move |_, cx| {
                            store.update(cx, |store, _| {
                                store.redeem_usage_reset(profile_id.clone())
                            });
                            true
                        },
                    ),
                );
            }))
        });
        kids!(
            crate::material::group_row_stacked(cx),
            kids!(
                crate::scene::hstack()
                    .fill_width()
                    .items_center()
                    .justify_between()
                    .gap(12.0),
                vstack()
                    .gap(2.0)
                    .child(crate::typography::caption(
                        fade_text(tr_s!("usage.resets.title")),
                        cx
                    ))
                    .when_some(
                        crate::usage::expires_label(resets.expires_at, now),
                        |col, label| {
                            col.child(crate::typography::secondary(label, compact, cx))
                        }
                    ),
                kids!(
                    crate::scene::hstack().fixed().items_center().gap(8.0),
                    block()
                        .text_meta_mono(compact, cx)
                        .child(tr_s!("usage.resets.available", count = resets.available)),
                    ..redeem
                )
            )
        )
        .widget()
    }

    fn usage_note_row(
        &self,
        label: String,
        detail: Option<String>,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let compact = self.window_state.read(cx).compact;
        kids!(
            crate::material::group_row_stacked(cx).text_secondary(compact, cx),
            label,
            ..detail
        )
        .widget()
    }
}
