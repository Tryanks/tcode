use super::*;
use tcode_protocol::SettingsPatch;

impl SettingsPage {
    pub(super) fn render_computer_use(&mut self, cx: &mut ModelCx<Self>) -> crate::scene::Block {
        let compact = self.window_state.read(cx).compact;
        let settings = self.store.read(cx).settings();
        let rows = vec![
            self.bool_setting(
                ("cu-enabled", "reset-cu-enabled"),
                (
                    tr!("computer_use.enable.title"),
                    tr!("computer_use.enable.description"),
                ),
                (settings.computer_use.enabled, false),
                cx,
                SettingsPatch::ComputerUseEnabled,
            ),
            self.image_mode_row(settings.computer_use.image_mode, cx),
            self.bool_setting(
                ("cu-allow-input", "reset-cu-allow-input"),
                (
                    tr!("computer_use.allow_input.title"),
                    tr!("computer_use.allow_input.description"),
                ),
                (settings.computer_use.allow_input, true),
                cx,
                SettingsPatch::ComputerUseAllowInput,
            ),
            self.bool_setting(
                ("cu-show-agent-cursor", "reset-cu-show-agent-cursor"),
                (
                    tr!("computer_use.show_agent_cursor.title"),
                    tr!("computer_use.show_agent_cursor.description"),
                ),
                (settings.computer_use.show_agent_cursor, true),
                cx,
                SettingsPatch::ComputerUseShowAgentCursor,
            ),
        ];
        kids!(
            vstack().gap(crate::material::section_gap(cx)),
            kids!(
                vstack(),
                crate::material::group_caption(tr!("computer_use.section"), cx,),
                crate::material::group(cx).children(rows),
                ..self
                    .store
                    .read(cx)
                    .harness_descriptions()
                    .iter()
                    .filter(|description| description.native_computer_use)
                    .map(|description| description.provider)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .map(|kind| {
                        block()
                            .pad_top(cx.theme().tokens.spacing.sm)
                            .pad_left(crate::material::CARD_INSET)
                            .text_secondary(compact, cx)
                            .child(tr!(
                                "providers.native_computer_use",
                                name = kind.display_name()
                            ))
                    })
            ),
            self.permissions_group(cx)
        )
    }
}
