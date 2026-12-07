use super::*;
use tcode_protocol::SettingsPatch;

impl SettingsPage {
    pub(super) fn render_browser(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let settings = self.store.read(cx).settings();
        let rows = vec![
            self.bool_setting(
                ("browser-enabled", "reset-browser-enabled"),
                (
                    crate::tr!("browser.enable.title"),
                    crate::tr!("browser.enable.description"),
                ),
                (settings.browser.enabled, true),
                cx,
                SettingsPatch::BrowserEnabled,
            ),
            self.home_url_row(cx),
            self.bool_setting(
                ("browser-allow-eval", "reset-browser-allow-eval"),
                (
                    crate::tr!("browser.allow_evaluate.title"),
                    crate::tr!("browser.allow_evaluate.description"),
                ),
                (settings.browser.allow_evaluate, true),
                cx,
                SettingsPatch::BrowserAllowEvaluate,
            ),
        ];
        v_flex().gap(crate::material::section_gap(cx)).child(
            v_flex()
                .child(crate::material::group_caption(
                    crate::tr!("browser.section"),
                    cx,
                ))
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
                crate::tr!("browser.home_url.title"),
                crate::tr!("browser.home_url.description"),
            ),
            reset,
            None,
            |row, cx| {
                row.field(
                    Input::new(&self.home_url_input.state)
                        .placeholder(crate::tr!("browser.home_url.placeholder")),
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
            ImageMode::Auto => crate::tr!("computer_use.image_mode.auto"),
            ImageMode::Always => crate::tr!("computer_use.image_mode.always"),
            ImageMode::Never => crate::tr!("computer_use.image_mode.never"),
        };
        let option = |value, label_key: &'static str, desc_key: &'static str| SelectRowOption {
            value,
            id: label_key.into(),
            label: crate::tr!(label_key).into_owned().into(),
            description: Some(crate::tr!(desc_key).into_owned().into()),
            selected: value == mode,
        };
        crate::settings_rows::select_row(
            "cu-image-mode-dropdown",
            "cu-image-mode-popover",
            "cu-image-mode-menu",
            260.,
            crate::tr!("computer_use.image_mode.title")
                .into_owned()
                .into(),
            Some(
                crate::tr!("computer_use.image_mode.description")
                    .into_owned()
                    .into(),
            ),
            label.into_owned().into(),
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
            reset,
            self.flip_row("cu-image-mode-dropdown", cx),
            {
                let page = cx.entity();
                move |mode, _, cx| {
                    page.update(cx, |page, cx| {
                        page.dispatch_settings(
                            |store| store.patch_settings(SettingsPatch::ComputerUseImageMode(mode)),
                            cx,
                        )
                    })
                }
            },
            cx,
        )
    }
}
