use super::*;
use tcode_protocol::SettingsPatch;

impl SettingsPage {
    pub(super) fn render_browser(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let settings = self.store.read(cx).settings();
        let rows = vec![
            self.bool_setting(
                ("browser-enabled", "reset-browser-enabled"),
                (
                    tr!("browser.enable.title"),
                    tr!("browser.enable.description"),
                ),
                (settings.browser.enabled, true),
                cx,
                SettingsPatch::BrowserEnabled,
            ),
            self.home_url_row(cx),
            self.bool_setting(
                ("browser-allow-eval", "reset-browser-allow-eval"),
                (
                    tr!("browser.allow_evaluate.title"),
                    tr!("browser.allow_evaluate.description"),
                ),
                (settings.browser.allow_evaluate, true),
                cx,
                SettingsPatch::BrowserAllowEvaluate,
            ),
        ];
        v_flex().gap(crate::material::section_gap(cx)).child(
            v_flex()
                .child(crate::material::group_caption(tr!("browser.section"), cx))
                .child(crate::material::group(cx).children(rows)),
        )
    }

    pub(super) fn home_url_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let overridden = self.store.read(cx).settings().browser.home_url.is_some();
        let reset = crate::settings_rows::reset_action(
            "reset-browser-home-url",
            overridden,
            cx.listener(|this, _, window, cx| {
                this.patch(SettingsPatch::BrowserHomeUrl(None), cx);
                this.home_url_input.push(String::new(), window, cx);
            }),
        );
        self.labeled_row(
            "browser-home-url",
            (
                tr!("browser.home_url.title"),
                tr!("browser.home_url.description"),
            ),
            reset,
            None,
            |row, cx| {
                row.field(
                    Input::new(&self.home_url_input.state)
                        .placeholder(tr!("browser.home_url.placeholder")),
                    cx,
                )
                .into_any_element()
            },
            cx,
        )
    }

    pub(super) fn image_mode_row(&self, mode: ImageMode, cx: &mut Context<Self>) -> AnyElement {
        let reset = self.reset_patch(
            "reset-cu-image-mode",
            mode != ImageMode::Auto,
            SettingsPatch::ComputerUseImageMode(ImageMode::Auto),
            cx,
        );
        let label = match mode {
            ImageMode::Auto => tr!("computer_use.image_mode.auto"),
            ImageMode::Always => tr!("computer_use.image_mode.always"),
            ImageMode::Never => tr!("computer_use.image_mode.never"),
        };
        let option = |value, label_key: &'static str, desc_key: &'static str| SelectRowOption {
            value,
            id: label_key.into(),
            label: tr!(label_key).into(),
            description: Some(tr!(desc_key).into()),
            selected: value == mode,
        };
        let page = cx.entity();
        crate::settings_rows::SelectRow::new(
            "cu-image-mode-dropdown",
            tr_s!("computer_use.image_mode.title"),
            label.into_owned(),
            vec![
                option(
                    ImageMode::Auto,
                    "computer_use.image_mode.auto",
                    "computer_use.image_mode.auto_desc",
                ),
                option(
                    ImageMode::Always,
                    "computer_use.image_mode.always",
                    "computer_use.image_mode.always_desc",
                ),
                option(
                    ImageMode::Never,
                    "computer_use.image_mode.never",
                    "computer_use.image_mode.never_desc",
                ),
            ],
            move |mode, _, cx| {
                page.update(cx, |page, cx| {
                    page.dispatch_settings(
                        |store| store.patch_settings(SettingsPatch::ComputerUseImageMode(mode)),
                        cx,
                    )
                })
            },
        )
        .popover_id("cu-image-mode-popover")
        .menu_id("cu-image-mode-menu")
        .menu_width(260.)
        .description(tr_s!("computer_use.image_mode.description"))
        .reset(reset)
        .render_with(self.flip_row("cu-image-mode-dropdown", cx), cx)
    }
}
