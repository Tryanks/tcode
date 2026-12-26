use super::*;
use tcode_core::usage::UsageWindowKind;

impl SettingsPage {
    pub(super) fn render_usage(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        crate::time::redraw_each_minute("usage-minutes", window, cx);
        let store = self.store.read(cx);
        let profiles: Vec<_> = store
            .enabled_profiles()
            .into_iter()
            .filter(|profile| profile.supports_account_usage())
            .collect();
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

        let mut header = gpui_base::h_flex().w_full().items_center().gap_2().child(
            div()
                .flex_1()
                .pl(px(crate::material::CARD_INSET))
                .text_caption(cx)
                .child(fade_text(tr!("usage.section"))),
        );
        let updated = updated_at.map(|updated_at| {
            let ago = humanize_ago(
                self.store
                    .read(cx)
                    .host_now_secs(cx)
                    .saturating_sub(updated_at),
            );
            tr_s!("usage.updated", when = ago)
        });
        if let Some(updated) = crate::motion::shown("usage-updated", updated, window, cx) {
            header = header.child(updated.fade(crate::typography::secondary(
                fade_text(updated.value.clone()),
                compact,
                cx,
            )));
        }
        header = header.child(
            Button::new("refresh-usage")
                .ghost_xs()
                .loading(checking)
                .icon(Icon::empty().path("icons/rotate-ccw.svg"))
                .tooltip(tr!("usage.refresh"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.store
                        .update(cx, |store, _cx| store.refresh_provider_usage());
                })),
        );

        let mut section = v_flex().w_full().child(header);
        if let Some(none) =
            crate::motion::shown_if("usage-no-profiles", rows.is_empty(), window, cx)
        {
            section = section.child(div().w_full().pt_3().child(none.fade(
                crate::material::grouped(
                    vec![self.usage_note_row(tr_s!("usage.no_profiles"), None, cx)],
                    cx,
                ),
            )));
        }
        let cards = rows
            .into_iter()
            .map(|row| (SharedString::from(row.0.clone()), row));
        let cards = crate::motion::keyed(
            "usage-cards",
            cards,
            window,
            cx,
            |_, (profile_id, name, kind, usage, checking), window, cx| {
                div()
                    .w_full()
                    .pt_3()
                    .child(self.usage_card(
                        profile_id,
                        name,
                        *kind,
                        usage.as_ref(),
                        *checking,
                        window,
                        cx,
                    ))
                    .into_any_element()
            },
        );
        kids!(
            v_flex().w_full().gap(crate::material::section_gap(cx)),
            section.child(cards.render(v_flex().w_full())),
            crate::settings_rows::settings_group(
                tr!("usage.show.section"),
                vec![self.usage_show_row(cx)],
                cx,
            ),
            crate::settings_rows::settings_group(
                tr!("usage.spend_by.section"),
                vec![
                    self.spend_by_row(
                        ("usage-spend-five-hour", "reset-usage-spend-five-hour"),
                        tr_s!("usage.spend_by.five_hour"),
                        UsageWindowKind::FiveHour,
                        &[0, 1, 2, 3],
                        DevicePreferences::five_hour_usage_overridden(cx),
                        DevicePreferences::set_five_hour_usage_spent_before_reset_hours,
                        cx,
                    ),
                    self.spend_by_row(
                        ("usage-spend-weekly", "reset-usage-spend-weekly"),
                        tr_s!("usage.spend_by.weekly"),
                        UsageWindowKind::Weekly,
                        &[0, 2, 5, 12, 24, 48],
                        DevicePreferences::weekly_usage_overridden(cx),
                        DevicePreferences::set_weekly_usage_spent_before_reset_hours,
                        cx,
                    ),
                ],
                cx,
            )
        )
    }

    fn usage_show_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let remaining = DevicePreferences::usage_shows_remaining(cx);
        let option =
            |value: bool, id: &'static str, label: String, description: String| SelectRowOption {
                value,
                id: id.into(),
                label: label.into(),
                description: Some(description.into()),
                selected: value == remaining,
            };
        let (used, left) = (tr_s!("usage.show.used"), tr_s!("usage.show.remaining"));
        crate::settings_rows::SelectRow::new(
            "usage-show",
            tr!("usage.show.title"),
            if remaining {
                left.clone()
            } else {
                used.clone()
            },
            vec![
                option(
                    false,
                    "usage-show-used",
                    used,
                    tr_s!("usage.show.used_description"),
                ),
                option(
                    true,
                    "usage-show-remaining",
                    left,
                    tr_s!("usage.show.remaining_description"),
                ),
            ],
            |remaining, _, cx| DevicePreferences::set_usage_shows_remaining(remaining, cx),
        )
        .reset(crate::settings_rows::reset_action(
            "reset-usage-show",
            remaining,
            |_, _, cx| DevicePreferences::set_usage_shows_remaining(false, cx),
        ))
        .render_with(self.flip_row("usage-show", cx), cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn spend_by_row(
        &self,
        (id, reset_id): (&'static str, &'static str),
        title: String,
        kind: UsageWindowKind,
        choices: &[u32],
        overridden: bool,
        set: fn(Option<u32>, &mut App),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = |hours: u32| match hours {
            0 => tr_s!("usage.spend_by.at_reset"),
            hours => tr_s!("usage.spend_by.hours_before", hours = hours),
        };
        let chosen = DevicePreferences::usage_spent_before_reset_hours(kind, cx);
        let options = choices
            .iter()
            .map(|hours| SelectRowOption {
                value: *hours,
                id: ss!("{id}-{hours}"),
                label: label(*hours).into(),
                description: None,
                selected: *hours == chosen,
            })
            .collect();
        crate::settings_rows::SelectRow::new(
            id,
            title,
            label(chosen),
            options,
            move |hours, _, cx| set(Some(hours), cx),
        )
        .reset(crate::settings_rows::reset_action(
            reset_id,
            overridden,
            move |_, _, cx| set(None, cx),
        ))
        .render_with(self.flip_row(id, cx), cx)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn usage_card(
        &self,
        profile_id: &str,
        name: &str,
        kind: agent::ProviderKind,
        usage: Option<&tcode_core::usage::ProviderUsage>,
        checking: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card_id = gpui::ElementId::from(ss!("usage-card-{profile_id}"));
        let plan = crate::motion::shown(
            (card_id.clone(), "plan"),
            usage.and_then(|u| u.plan.clone()),
            window,
            cx,
        );
        let header = self.usage_card_header(profile_id, name, kind, plan, cx);
        let reported = usage.filter(|usage| usage.error.is_some() || !usage.windows.is_empty());
        let error = crate::motion::shown(
            (card_id.clone(), "error"),
            reported.and_then(|usage| usage.error.clone()),
            window,
            cx,
        );
        let hairline =
            |cx: &App| crate::material::row_hairline(px(crate::material::CARD_INSET), cx);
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
                            div(),
                            hairline(cx),
                            self.usage_note_row(
                                tr_s!("usage.unavailable"),
                                Some(error.value.clone()),
                                cx,
                            )
                        )),
                        None => crate::empty(),
                    };
                    let now = self.store.read(cx).host_now_secs(cx);
                    let windows = reported
                        .into_iter()
                        .flat_map(|usage| usage.windows.iter())
                        .map(|window| {
                            (
                                SharedString::from(crate::usage::window_label(window)),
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
                    kids!(v_flex().w_full(), error, windows.render(v_flex().w_full()))
                        .into_any_element()
                }
                slot => kids!(
                    v_flex().w_full(),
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
                .into_any_element(),
            },
        );
        div()
            .id(card_id)
            .child(crate::material::grouped(vec![header, body], cx))
            .into_any_element()
    }

    pub(super) fn usage_card_header(
        &self,
        profile_id: &str,
        name: &str,
        kind: agent::ProviderKind,
        plan: Option<crate::motion::Shown<String>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let compact = self.window_state.read(cx).compact;
        kids!(
            crate::material::group_row(cx).text_body(compact, cx),
            crate::provider_card::profile_glyph(self.store.read(cx), kind, Some(profile_id),),
            div().flex_1().child(fade_text(name.to_owned()))
        )
        .when_some(plan, |row, plan| {
            row.child(plan.fade(crate::material::semantic_chip(
                crate::usage::plan_label(&plan.value),
                cx.theme().muted,
                muted,
                cx,
            )))
        })
        .into_any_element()
    }

    pub(super) fn usage_window_row(
        &self,
        window: &tcode_core::usage::UsageWindow,
        now: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = self.window_state.read(cx).compact;
        let label = crate::usage::window_label(window);
        kids!(
            crate::material::group_row_stacked(cx),
            kids!(
                gpui_base::h_flex()
                    .w_full()
                    .items_start()
                    .justify_between()
                    .gap_3(),
                v_flex()
                    .gap_0p5()
                    .child(crate::typography::caption(fade_text(label.clone()), cx))
                    .when_some(crate::usage::timing_label(window, now, cx), |col, label| {
                        col.child(crate::typography::secondary(label, compact, cx))
                    }),
                div()
                    .flex_none()
                    .text_meta_mono(compact, cx)
                    .child(crate::usage::amount_label(window, cx))
            ),
            crate::usage::window_bar(ss!("usage-window-{label}"), window, now, cx)
        )
        .into_any_element()
    }

    pub(super) fn usage_note_row(
        &self,
        label: String,
        detail: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = self.window_state.read(cx).compact;
        kids!(
            crate::material::group_row_stacked(cx).text_secondary(compact, cx),
            label,
            ..detail
        )
        .into_any_element()
    }
}
