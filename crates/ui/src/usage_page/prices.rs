use super::*;
use crate::overlay::DialogActions;
use crate::widgets::input::{Input, InputState};

pub(super) fn open(
    store: Entity<WorkspaceStore>,
    model: String,
    window: &mut Window,
    cx: &mut App,
) {
    let price = store
        .read(cx)
        .settings_ref()
        .usage_prices_per_million_usd
        .get(&model)
        .copied();
    let editor = cx.new(|cx| PriceEditor {
        store,
        model,
        fields: [
            price.map(|p| p.input),
            price.map(|p| p.output),
            price.and_then(|p| p.cache_read),
            price.and_then(|p| p.cache_write),
        ]
        .map(|value| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value.map(|v| v.to_string()).unwrap_or_default())
            })
        }),
        invalid: false,
    });
    window.open_dialog(cx, move |dialog, _, _| {
        let content = editor.clone();
        let save = editor.clone();
        let button = editor.clone();
        let delete = editor.clone();
        let actions = DialogActions::cancel_primary(
            "usage-price-cancel",
            tr!("settings.cancel"),
            Button::new("usage-price-save")
                .primary()
                .label(t!("save"))
                .on_click(move |_, window, cx| {
                    if button.update(cx, |editor, cx| editor.save(cx)) {
                        window.close_dialog(cx);
                    }
                }),
        )
        .leading(price.map(|_| {
            Button::new("usage-price-delete")
                .ghost()
                .label(t!("remove"))
                .on_click(move |_, window, cx| {
                    delete.update(cx, |editor, cx| editor.patch(None, cx));
                    window.close_dialog(cx);
                })
        }));
        dialog
            .title(t!("price"))
            .content(move |body, _, _| body.child(content.clone()))
            .on_ok(move |_, _, cx| save.update(cx, |editor, cx| editor.save(cx)))
            .footer(actions)
    });
}

struct PriceEditor {
    store: Entity<WorkspaceStore>,
    model: String,
    fields: [Entity<InputState>; 4],
    invalid: bool,
}

impl PriceEditor {
    fn patch(&self, usd_per_million: Option<UsagePrice>, cx: &mut Context<Self>) {
        self.store.update(cx, |store, _| {
            if store.can_manage_host() && store.host_takes(BuildVersion::takes_usage_reports) {
                store.patch_settings(tcode_protocol::SettingsPatch::UsagePrice {
                    model: self.model.clone(),
                    usd_per_million,
                });
            }
        });
    }

    fn price(&self, cx: &App) -> Option<UsagePrice> {
        let [input, output, read, write] =
            self.fields.each_ref().map(|field| field.read(cx).value());
        let optional = |value: &str| {
            (!value.trim().is_empty())
                .then(|| value.trim().parse())
                .transpose()
                .ok()
        };
        let price = UsagePrice {
            input: input.trim().parse().ok()?,
            output: output.trim().parse().ok()?,
            cache_read: optional(&read)?,
            cache_write: optional(&write)?,
        };
        price.is_valid().then_some(price)
    }

    fn save(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(price) = self.price(cx) else {
            self.invalid = true;
            cx.notify();
            return false;
        };
        self.patch(Some(price), cx);
        true
    }
}

impl Render for PriceEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let labels = [
            ts!("input"),
            ts!("output"),
            ts!("read_optional"),
            ts!("write_optional"),
        ];
        let fields = self.fields.iter().zip(labels).map(|(input, label)| {
            kids!(
                v_flex().gap_1(),
                crate::typography::caption(label, cx),
                Input::new(input)
            )
        });
        kids!(v_flex().gap_2().w_full(),
            fade_text(self.model.clone()), crate::typography::caption(t!("unit"),cx),
            ..fields,
            if self.invalid => div().text_color(cx.theme().danger).child(t!("invalid"))
        )
    }
}
