use super::*;
use tcode_protocol::SettingsPatch;

impl SettingsPage {
    pub(super) fn render_computer_use(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let compact = self.window_state.read(cx).compact;
        let settings = self.store.read(cx).settings();
        let rows = vec![
            self.bool_setting(
                ("cu-enabled", "reset-cu-enabled"),
                (
                    crate::tr!("computer_use.enable.title"),
                    crate::tr!("computer_use.enable.description"),
                ),
                (settings.computer_use.enabled, false),
                cx,
                SettingsPatch::ComputerUseEnabled,
            ),
            self.image_mode_row(settings.computer_use.image_mode, cx),
            self.bool_setting(
                ("cu-allow-input", "reset-cu-allow-input"),
                (
                    crate::tr!("computer_use.allow_input.title"),
                    crate::tr!("computer_use.allow_input.description"),
                ),
                (settings.computer_use.allow_input, true),
                cx,
                SettingsPatch::ComputerUseAllowInput,
            ),
            self.bool_setting(
                ("cu-show-agent-cursor", "reset-cu-show-agent-cursor"),
                (
                    crate::tr!("computer_use.show_agent_cursor.title"),
                    crate::tr!("computer_use.show_agent_cursor.description"),
                ),
                (settings.computer_use.show_agent_cursor, true),
                cx,
                SettingsPatch::ComputerUseShowAgentCursor,
            ),
        ];
        v_flex()
            .gap(crate::material::section_gap(cx))
            .child(
                v_flex()
                    .child(crate::material::group_caption(
                        crate::tr!("computer_use.section"),
                        cx,
                    ))
                    .child(crate::material::group(cx).children(rows))
                    .children(
                        self.store
                            .read(cx)
                            .harness_descriptions()
                            .iter()
                            .filter(|description| description.native_computer_use)
                            .map(|description| description.provider)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .map(|kind| {
                                div()
                                    .pt(cx.theme().tokens.spacing.sm)
                                    .pl(px(crate::material::CARD_INSET))
                                    .text_secondary(compact, cx)
                                    .child(crate::tr!(
                                        "providers.native_computer_use",
                                        name = kind.display_name()
                                    ))
                            }),
                    ),
            )
            .child(self.permissions_group(cx))
    }
}
