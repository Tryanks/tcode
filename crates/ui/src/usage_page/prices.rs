use super::*;
use crate::overlay::DialogActions;
use crate::widgets::input::{Input, InputState};

pub(super) fn open(
    store: Model<WorkspaceStore>,
    model: String,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let price = store
        .read(cx)
        .settings_ref()
        .usage_prices_per_million_usd
        .get(&model)
        .copied();
    let editor = cx.model(|cx| PriceEditor {
        store,
        model,
        fields: [
            price.map(|p| p.input),
            price.map(|p| p.output),
            price.and_then(|p| p.cache_read),
            price.and_then(|p| p.cache_write),
        ]
        .map(|value| {
            cx.model(|cx| {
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
                .on_activate(move |_, window, cx| {
                    if button.update(cx, |editor, cx| editor.save(cx)) {
                        window.close_dialog(cx);
                    }
                }),
        )
        .leading(price.map(|_| {
            Button::new("usage-price-delete")
                .ghost()
                .label(t!("remove"))
                .on_activate(move |_, window, cx| {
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
    store: Model<WorkspaceStore>,
    model: String,
    fields: [Model<InputState>; 4],
    invalid: bool,
}

impl PriceEditor {
    fn patch(&self, usd_per_million: Option<UsagePrice>, cx: &mut ModelCx<Self>) {
        self.store.update(cx, |store, _| {
            if store.can_manage_host() && store.host_takes(BuildVersion::takes_usage_reports) {
                store.patch_settings(tcode_protocol::SettingsPatch::UsagePrice {
                    model: self.model.clone(),
                    usd_per_million,
                });
            }
        });
    }

    fn price(&self, cx: &ClientUi) -> Option<UsagePrice> {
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

    fn save(&mut self, cx: &mut ModelCx<Self>) -> bool {
        let Some(price) = self.price(cx) else {
            self.invalid = true;
            cx.changed();
            return false;
        };
        self.patch(Some(price), cx);
        true
    }
}

impl Component for PriceEditor {
    fn view(&mut self, _: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let labels = [
            ts!("input"),
            ts!("output"),
            ts!("read_optional"),
            ts!("write_optional"),
        ];
        let fields = self.fields.iter().zip(labels).map(|(input, label)| {
            kids!(
                vstack().gap(4.0),
                crate::typography::caption(label, cx),
                Input::new(input)
            )
        });
        kids!(vstack().gap(8.0).fill_width(),
            fade_text(self.model.clone()), crate::typography::caption(t!("unit"),cx),
            ..fields,
            if self.invalid => block().ink(cx.theme().danger).child(t!("invalid"))
        )
    }
}
