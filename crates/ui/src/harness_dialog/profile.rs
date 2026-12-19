use super::*;

impl HarnessDialog {
    pub(super) fn render_endpoint(
        &mut self,
        description: &HarnessDescription,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(endpoint) = description.endpoint.clone() else {
            return crate::empty();
        };
        let profile = self.shown_profile();
        let stored = self
            .stored_secrets(&profile, cx)
            .contains(&endpoint.key_env);
        let mut rows = vec![self.field_row(
            Field::BaseUrl,
            tr_s!("providers.third_party.base_url"),
            Some(endpoint.base_url_env.clone()),
            None,
            window,
            cx,
        )];
        rows.push(self.field_row(
            Field::ApiKey,
            tr_s!("providers.third_party.key"),
            Some(endpoint.key_env.clone()),
            Some(if stored {
                tr_s!("providers.harness.key_saved")
            } else {
                tr_s!("providers.third_party.key_hint")
            }),
            window,
            cx,
        ));
        if let Some(model_env) = endpoint.model_env.clone() {
            rows.push(self.field_row(
                Field::Model,
                tr_s!("providers.third_party.model"),
                Some(model_env),
                None,
                window,
                cx,
            ));
        }
        self.group(Some(tr_s!("providers.harness.endpoint")), rows, cx)
    }

    pub(super) fn render_identity(
        &mut self,
        profile_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shown_as = self
            .store
            .read(cx)
            .provider_profile_display_name(profile_id);
        let name = self.field_row(
            Field::Name,
            tr_s!("providers.harness.name"),
            Some(tr_s!("providers.harness.shown_as", name = shown_as)),
            None,
            window,
            cx,
        );
        let accent = self.render_accent(profile_id, window, cx);
        let color = self.row(tr_s!("providers.accent"), None, Some(accent), cx);
        self.group(Some(tr_s!("providers.harness.name")), vec![name, color], cx)
    }

    pub(super) fn render_accent(
        &self,
        profile_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = self
            .store
            .read(cx)
            .provider_profile_settings(profile_id)
            .accent_color;
        let mut swatches = h_flex().gap_2().items_center().flex_wrap();
        for (index, preset) in ACCENT_PRESETS.iter().enumerate() {
            let hex = (*preset).to_string();
            let selected = current
                .as_deref()
                .is_some_and(|current| current.eq_ignore_ascii_case(preset));
            let value = u32::from_str_radix(preset.trim_start_matches('#'), 16).unwrap_or(0);
            let label: SharedString = tr_s!("providers.accent_select", color = hex.clone()).into();
            let profile = profile_id.to_owned();
            let border = crate::motion::step(
                ElementId::from(("accent-ring", index)),
                if selected {
                    cx.theme().foreground
                } else {
                    cx.theme().foreground.opacity(0.)
                },
                window,
                cx,
            );
            swatches = swatches.child(
                crate::material::accessible_clickable(
                    div(),
                    ("accent", index),
                    gpui::Role::RadioButton,
                    label.clone(),
                    cx,
                )
                .aria_toggled(if selected {
                    gpui::Toggled::True
                } else {
                    gpui::Toggled::False
                })
                .aria_selected(selected)
                .size(px(22.))
                .rounded_full()
                .cursor_pointer()
                .bg(rgb(value))
                .border_2()
                .border_color(border)
                .with_text_tooltip(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let color = (!selected).then(|| hex.clone());
                    this.update_profile(
                        profile.clone(),
                        ProfileSettingsPatch::SetAccentColor(color),
                        cx,
                    );
                })),
            );
        }
        swatches.into_any_element()
    }

    pub(super) fn render_models(
        &mut self,
        account: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let store = self.store.read(cx);
        let (owner, models) = match &self.harness {
            HarnessId::Native(_) => {
                let profile = account.unwrap_or_else(|| self.builtin_id());
                let settings = store.provider_profile_settings(profile);
                let models = store.provider_dialog_models(
                    profile,
                    &settings.custom_models,
                    &settings.hidden_models,
                );
                (profile, models)
            }
            HarnessId::Acp(id) => {
                let models = store.acp_dialog_models(id);
                if models.is_empty() {
                    return None;
                }
                (id.as_str(), models)
            }
        };
        let configured = account
            .filter(|_| self.is_endpoint_profile(cx))
            .map(|_| self.host_value(Field::Model, cx));
        let total = models.len();
        let folded = !self.models_open && total > MODELS_SHOWN + 1;
        let mut rows: Vec<AnyElement> = models
            .iter()
            .enumerate()
            .take(if folded { MODELS_SHOWN } else { total })
            .map(|(index, model)| {
                let removable = model.custom && configured.as_ref() != Some(&model.id);
                self.model_row(owner, index, model, removable, cx)
            })
            .collect();
        if folded {
            rows.push(
                Button::new("harness-models-more")
                    .ghost_sm()
                    .w_full()
                    .label(tr!(
                        "providers.harness.more_models",
                        count = total - MODELS_SHOWN
                    ))
                    .icon(IconName::ChevronDown)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.models_open = true;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if matches!(self.harness, HarnessId::Native(_))
            && (account.is_some() || self.page == Page::Overview)
        {
            let input = self.input(Field::CustomModel, window, cx);
            rows.push(
                kids!(
                    crate::material::group_row(cx),
                    div()
                        .grow_min()
                        .dbg("harness-field-CustomModel")
                        .child(Input::new(&input).placeholder(tr!("providers.harness.model_id"))),
                    Button::new("harness-add-model")
                        .outline_xs()
                        .icon(IconName::Plus)
                        .label(tr!("providers.models.add"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.add_custom_model(window, cx))
                        )
                )
                .into_any_element(),
            );
        }
        let caption = if account.is_none() && self.lists_accounts(cx) {
            ts!("default_account_models")
        } else {
            tr_s!("providers.models.title")
        };
        let group =
            v_flex()
                .w_full()
                .dbg("harness-models")
                .child(self.group(Some(caption), rows, cx));
        Some(
            group
                .children(crate::motion::fold_opt(
                    "slug-error",
                    self.slug_error.clone(),
                    window,
                    cx,
                    |error, _, cx| {
                        div()
                            .pt_1()
                            .pl(px(crate::material::CARD_INSET))
                            .text_secondary(false, cx)
                            .text_color(cx.theme().danger_foreground)
                            .child(error.clone())
                    },
                ))
                .into_any_element(),
        )
    }

    fn model_row(
        &self,
        owner: &str,
        index: usize,
        model: &ResolvedModel,
        removable: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let capabilities = model
            .capabilities
            .iter()
            .copied()
            .map(model_capability_label)
            .collect::<Vec<_>>()
            .join(" · ");
        let store = self.store.clone();
        let kind = self.kind();
        let (fav_profile, fav_agent) = match &self.harness {
            HarnessId::Native(_) => (Some(owner.to_owned()), None),
            HarnessId::Acp(id) => (None, Some(id.clone())),
        };
        let can_hide = matches!(self.harness, HarnessId::Native(_))
            || store.read(cx).supports_acp_model_visibility();
        let fav_id = model.id.clone();
        let hide_owner = owner.to_owned();
        let hide_id = model.id.clone();
        let remove_profile = owner.to_owned();
        let remove_id = model.id.clone();
        kids!(
            crate::material::group_row(cx),
            kids!(
                h_flex()
                    .grow_min()
                    .gap_1p5()
                    .items_center()
                    .text_body(false, cx),
                div()
                    .clip_min()
                    .when(model.hidden, |name| name.text_color(muted))
                    .child(fade_text(model.name.clone())),
                if !capabilities.is_empty() => div()
                    .id(("model-info", index))
                    .flex_none()
                    .child(Icon::new(IconName::Info).text_color(muted))
                    .with_text_tooltip(capabilities),
                if model.custom => crate::material::chip(tr_s!("providers.models.custom"), cx)
            ),
            if removable => Button::new(("model-remove", index))
                .ghost_xs()
                .icon(IconName::Delete)
                .tooltip(tr!("providers.models.remove"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let settings = this
                        .store
                        .read(cx)
                        .provider_profile_settings(&remove_profile);
                    let mut custom = settings.custom_models;
                    custom.retain(|id| *id != remove_id);
                    let mut hidden = settings.hidden_models;
                    hidden.retain(|id| *id != remove_id);
                    this.update_profile(
                        remove_profile.clone(),
                        ProfileSettingsPatch::SetCustomModels(custom),
                        cx,
                    );
                    this.update_profile(
                        remove_profile.clone(),
                        ProfileSettingsPatch::SetHiddenModels(hidden),
                        cx,
                    );
                })),
            Button::new_dbg(ss!("model-fav-{index}"))
                .ghost_xs()
                .icon(if model.favorite {
                    IconName::StarFill
                } else {
                    IconName::Star
                })
                .tooltip(if model.favorite {
                    tr!("providers.models.unfavorite")
                } else {
                    tr!("providers.models.favorite")
                })
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| {
                        store.toggle_favorite_model(
                            kind,
                            fav_profile.clone(),
                            fav_agent.clone(),
                            fav_id.clone(),
                            cx,
                        )
                    });
                }),
            if can_hide => div().flex_none().dbg(format!("model-shown-{index}")).child(
                Switch::new(("model-shown", index))
                    .checked(!model.hidden)
                    .aria_label(format!("{} · {}", model.name, t!("show_in_picker")))
                    .tooltip(t!("show_in_picker"))
                    .on_click(cx.listener(move |this, shown: &bool, _, cx| {
                        this.set_model_shown(&hide_owner, &hide_id, *shown, cx);
                    }))
            )
        )
        .into_any_element()
    }

    fn set_model_shown(&self, owner: &str, model: &str, shown: bool, cx: &mut App) {
        self.store.update(cx, |store, _| {
            let mut hidden_models = match &self.harness {
                HarnessId::Native(_) => store.provider_profile_settings(owner).hidden_models,
                HarnessId::Acp(id) => {
                    let Some(agent) = store.installed_acp_agent(id) else {
                        return;
                    };
                    agent.hidden_models
                }
            };
            hidden_models.retain(|id| id != model);
            if !shown {
                hidden_models.push(model.to_owned());
            }
            match &self.harness {
                HarnessId::Native(_) => {
                    store.update_profile_settings(
                        owner.to_owned(),
                        ProfileSettingsPatch::SetHiddenModels(hidden_models),
                    );
                    if store.hiding_models_drops_account_reads() {
                        store.reload_provider();
                    }
                }
                HarnessId::Acp(id) => store.update_acp_agent(
                    id.clone(),
                    tcode_core::acp::AcpAgentPatch::SetHiddenModels { hidden_models },
                ),
            }
        });
    }
}
