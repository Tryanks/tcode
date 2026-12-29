use super::*;
use tcode_core::usage::UsageWindowKind;

impl SettingsPage {
    pub(super) fn render_usage(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        kids!(
            v_flex().w_full().gap(crate::material::section_gap(cx)),
            if self.window_state.read(cx).compact => Button::new("open-usage").label(tr!("usage.open")).icon(IconName::ChartPie).on_click(cx.listener(|this, _, _, cx| {
                this.window_state.update(cx, |state,cx| state.open_usage(cx));
            })),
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
}
