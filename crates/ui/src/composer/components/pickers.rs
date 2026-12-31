use super::super::*;
use super::files::Picker;
use crate::widgets::progress::Progress;
use crate::widgets::{choice::Choice, choice::ChoiceGroup, tabs::TabBar, tabs::TabItem};
use gpui_base::slider::{SliderEvent, SliderState};

crate::tr_scope!("composer.");
#[derive(Clone)]
struct PickerCtx {
    store: Entity<WorkspaceStore>,
    session: Option<String>,
    popover: Option<Entity<PopoverState>>,
    compact: bool,
}

impl PickerCtx {
    fn with_popover(&self, popover: Entity<PopoverState>) -> Self {
        Self {
            popover: Some(popover),
            ..self.clone()
        }
    }

    fn store<'a>(&self, cx: &'a App) -> &'a WorkspaceStore {
        self.store.read(cx)
    }

    fn composer_state(&self, cx: &App) -> crate::store::ComposerState {
        self.store(cx)
            .composer_state_for(self.session.as_deref(), cx)
    }

    fn set(&self, option_id: &str, value: serde_json::Value, cx: &mut App) {
        let session = self.session.clone().unwrap_or_default();
        let id = option_id.to_owned();
        self.store.update(cx, |store, _| {
            store.set_active_option_for(session, id, Some(value))
        });
    }

    fn dismiss(&self, window: &mut Window, cx: &mut App) {
        if let Some(popover) = &self.popover {
            popover.update(cx, |state, cx| state.dismiss(window, cx));
        }
    }

    fn set_dismiss(
        &self,
        option_id: &str,
        value: serde_json::Value,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.set(option_id, value, cx);
        self.dismiss(window, cx);
    }
}

#[derive(Clone)]
struct ModelRow {
    model: Option<String>,
    name: String,
    provider: ProviderKind,
    profile_id: Option<String>,
    acp_agent_id: Option<String>,
    favorite: Option<bool>,
    collaboration: Option<(String, String)>,
}

#[derive(Clone)]
struct SelectedModel {
    model: Option<String>,
    provider: ProviderKind,
    profile_id: Option<String>,
    acp_agent_id: Option<String>,
    collaboration_id: Option<String>,
}

#[derive(Clone)]
struct ModelMarks {
    running: Option<SelectedModel>,
    pending: Option<SelectedModel>,
    note: Option<gpui::SharedString>,
}

impl ModelRow {
    fn collaboration_id(&self) -> Option<&str> {
        self.collaboration.as_ref().map(|(id, _)| id.as_str())
    }

    fn is_selected(&self, selected: &Option<SelectedModel>) -> bool {
        selected.as_ref().is_some_and(|selected| {
            if selected.collaboration_id.is_some() || self.collaboration.is_some() {
                return selected.collaboration_id.as_deref() == self.collaboration_id();
            }
            (self.model.is_none() || selected.model == self.model)
                && selected.provider == self.provider
                && selected.profile_id == self.profile_id
                && selected.acp_agent_id == self.acp_agent_id
        })
    }

    fn is_pending(&self, marks: &ModelMarks) -> bool {
        self.model.is_some() && self.is_selected(&marks.pending)
    }

    fn select(self, store: &mut WorkspaceStore, session_id: String) {
        if let Some((collaboration_id, _)) = self.collaboration {
            return store.set_active_collaboration_for(session_id, collaboration_id);
        }
        match self.acp_agent_id {
            Some(agent) => store.set_active_acp_agent_for(session_id, agent, self.model),
            None => {
                store.set_active_model_for(session_id, self.provider, self.model, self.profile_id)
            }
        }
    }
}

impl Composer {
    fn picker_ctx(&self) -> PickerCtx {
        PickerCtx {
            store: self.workspace_store.clone(),
            session: self.session_id.clone(),
            popover: None,
            compact: self.compact,
        }
    }

    fn picker_chip(&self, id: &'static str, interactive: bool) -> Button {
        Button::new(id)
            .motion(&self.button_motion())
            .dbg(id)
            .ghost()
            .chip()
            .touch(self.compact)
            .disabled(!interactive)
    }

    fn picker_popover(
        &self,
        id: impl Into<gpui::ElementId>,
        title: impl Into<gpui::SharedString>,
        trigger: crate::widgets::Button,
        cx: &mut App,
    ) -> crate::widgets::Popover {
        crate::material::overlay_popover(id, cx)
            .anchor(Anchor::BottomLeft)
            .bottom_sheet_if(self.compact, title)
            .trigger(trigger)
    }

    pub(in super::super) fn rail_for(
        &self,
        provider: ProviderKind,
        agent_id: Option<&str>,
        profile_id: Option<&str>,
        has_favorites: bool,
    ) -> PickerRail {
        if let Some(rail) = self.picker_rail.clone() {
            return rail;
        }
        if has_favorites {
            return PickerRail::Favorites;
        }
        thread_rail(provider, agent_id, profile_id)
    }

    pub(in super::super) fn render_model_picker(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<(gpui::SharedString, AnyElement)> {
        let store = self.workspace_store.read(cx);
        let composer_state = self.composer_state(cx);
        let active_model = composer_state.active_model.clone()?;
        let provider = active_model.provider;
        let current_model = active_model.model;
        let acp_agent_id = active_model.acp_agent_id;
        let active_profile = active_model.profile_id;
        let catalog = store.thread_models(provider, acp_agent_id.as_deref());
        let resolved = store.picker_models_for_profile(
            active_profile
                .as_deref()
                .unwrap_or_else(|| tcode_core::settings::Settings::builtin_profile_id(provider)),
        );
        let display = match current_model.as_deref() {
            None => rail_rows(
                store,
                &thread_rail(provider, acp_agent_id.as_deref(), active_profile.as_deref()),
                &[],
                &[],
            )
            .into_iter()
            .find(|row| row.model.is_none())
            .map(|row| row.name),
            Some(_) => None,
        }
        .unwrap_or_else(|| {
            current_model_name_resolved(&resolved, catalog, current_model.as_deref())
        });
        let active_collaboration = active_model
            .collaboration_id
            .as_deref()
            .and_then(|id| store.settings_ref().collaboration(id));
        let model: gpui::SharedString = display.into();
        let (display, working): (gpui::SharedString, _) = match active_collaboration {
            Some(collaboration) if !collaboration.name.trim().is_empty() => (
                collaboration.name.clone().into(),
                (composer_state.dual && !self.compact && !self.control_row_narrow.get())
                    .then_some(model),
            ),
            _ => (model, None),
        };
        let collaboration_id = active_collaboration.map(|collaboration| collaboration.id.clone());

        let query = self.model_search.read(cx).value().to_lowercase();
        let fav_profiles = native_enabled_profiles(store);
        let collaborations = &store.settings_ref().collaborations;
        let collaborations_rail = !collaborations.is_empty() || store.may_operate();
        let acp_rail_agents: Vec<(String, String)> = store
            .settings_installed_acp_agents()
            .into_iter()
            .filter(|agent| agent.enabled && agent.offered_for_new_sessions())
            .map(|agent| (agent.id.clone(), agent.name.clone()))
            .collect();
        let has_favorites = collaborations
            .iter()
            .any(|collaboration| collaboration.favorite)
            || fav_profiles.iter().any(|(id, _)| {
                store
                    .picker_models_for_profile(id)
                    .iter()
                    .any(|m| m.favorite)
            })
            || acp_rail_agents
                .iter()
                .any(|(id, _)| store.picker_models_for_acp(id).iter().any(|m| m.favorite));
        let rail = match active_collaboration {
            Some(collaboration) if self.picker_rail.is_none() && !collaboration.favorite => {
                PickerRail::Collaborations
            }
            _ => self.rail_for(
                provider,
                acp_agent_id.as_deref(),
                active_profile.as_deref(),
                has_favorites,
            ),
        };
        let all_rows: Rc<[ModelRow]> =
            rail_rows(store, &rail, &fav_profiles, &acp_rail_agents).into();
        let rows: Rc<[ModelRow]> = all_rows
            .iter()
            .filter(|r| query.is_empty() || r.name.to_lowercase().contains(&query))
            .cloned()
            .collect();
        let builtin_rail = matches!(&rail, PickerRail::Profile(id) if tcode_core::settings::Settings::is_builtin_profile_id(id));
        let loading =
            store.models_loading(provider) && builtin_rail && rows.is_empty() && query.is_empty();
        let unlisted = (builtin_rail && all_rows.is_empty())
            .then(|| store.models_error(provider))
            .flatten()
            .map(str::to_owned);

        let p = self.picker_ctx();
        let composer = cx.entity();
        let model_search = self.model_search.clone();
        let pending_restart = composer_state.model_pending_restart && !composer_state.dual;
        let mark = |model| SelectedModel {
            model,
            provider,
            profile_id: active_profile
                .clone()
                .filter(|id| !tcode_core::settings::Settings::is_builtin_profile_id(id)),
            acp_agent_id: acp_agent_id.clone(),
            collaboration_id: collaboration_id.clone(),
        };
        let running_model = composer_state.running_model.clone();
        let selected = ModelMarks {
            running: Some(mark(running_model.clone())),
            pending: current_model
                .clone()
                .filter(|model| !composer_state.dual && Some(model) != running_model.as_ref())
                .map(|model| mark(Some(model))),
            note: composer_state
                .model_unconfirmed
                .then(|| t!("option_sent", harness = provider.display_name()).into()),
        };
        let pending = selected.pending.is_some();

        let trigger = self
            .picker_chip("model-picker", self.interactive(cx))
            .full_min()
            .overflow_hidden()
            .child(kids!(
                h_flex().clip_min().gap_1p5().items_center().text_chip(cx),
                {
                    let (motion, key) = (self.motion.clone(), self.motion_key("model-glyph"));
                    let profile = (
                        provider,
                        active_profile.clone().unwrap_or_else(|| {
                            tcode_core::settings::Settings::builtin_profile_id(provider).to_owned()
                        }),
                    );
                    let store = self.workspace_store.clone();
                    crate::motion::Sampled::new(move |window, cx| {
                        motion.cross_fade_part(
                            key,
                            profile,
                            window,
                            cx,
                            move |(provider, profile_id), _, cx| {
                                profile_glyph(store.read(cx), *provider, Some(profile_id))
                                    .into_any_element()
                            },
                        )
                    })
                },
                {
                    let (motion, key) = (self.motion.clone(), self.motion_key("model-label"));
                    let display = display.clone();
                    div()
                        .clip_min()
                        .child(crate::motion::Sampled::new(move |window, cx| {
                            motion.cross_fade_part(key, display, window, cx, |display, _, _| {
                                fade_text(display.clone()).into_any_element()
                            })
                        }))
                },
                ..working.map(|working| {
                    let (motion, key) = (self.motion.clone(), self.motion_key("model-working"));
                    let mut label = div().clip_min().muted_fg(cx);
                    label.style().flex_shrink = Some(10000.);
                    label.child(crate::motion::Sampled::new(move |window, cx| {
                        motion.cross_fade_part(key, working, window, cx, |working, _, _| {
                            fade_text(format!("· {working}")).into_any_element()
                        })
                    }))
                }),
                folding_pending("model-chip-pending", pending, false, 6.),
                crate::muted_icon(IconName::ChevronDown, cx)
            ));

        let search_focus = (!crate::window_seam::is_mobile(cx))
            .then(|| self.model_search.read(cx).focus_handle(cx));
        let picker = self
            .picker_popover(
                ("model-picker-popover", self.model_picker_token),
                tr!("mobile.model"),
                trigger,
                cx,
            )
            .when_some(search_focus, |popover, focus| popover.track_focus(&focus))
            .default_open(self.model_picker_token > 0 && self.interactive(cx))
            .content(move |_state, _window, cx| {
                let p = p.with_popover(cx.entity());
                render_model_pane(
                    rows.clone(),
                    all_rows.clone(),
                    &selected,
                    rail.clone(),
                    collaborations_rail,
                    &acp_rail_agents,
                    pending_restart,
                    loading,
                    unlisted.clone(),
                    &model_search,
                    &composer,
                    &p,
                    cx,
                )
            });
        Some((display, picker.into_any_element()))
    }

    pub(in super::super) fn render_traits_picker(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<(gpui::SharedString, AnyElement)> {
        let composer = self.composer_state(cx);
        let spec = traits_spec(&composer);
        let states = OptionStates::of(&composer);
        if composer.conversation_read_only {
            let label = match effort_descriptor(&spec.options) {
                Some(OptionDescriptor::Select { id, options, .. }) => states
                    .shown_str(id)
                    .map(|value| select_value_label(options, value)),
                _ => None,
            }?;
            let label = gpui::SharedString::from(label);
            return Some((
                label.clone(),
                self.picker_chip("traits-chip", false)
                    .label(label)
                    .into_any_element(),
            ));
        }
        if spec.options.is_empty() {
            return None;
        }
        let mut chip_spec = spec.clone();
        if self.compact
            && let Some(effort) = effort_descriptor(&spec.options)
        {
            chip_spec.options = vec![effort.clone()];
        }
        let label = gpui::SharedString::from(traits_chip_label(&chip_spec, &states)?);
        let pending = states.any_pending(&chip_spec.options);
        let muted = cx.theme().muted_foreground;
        let pending_restart = composer.options_pending_restart;

        let trigger = self
            .picker_chip("traits-chip", self.interactive(cx))
            .child(kids!(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .text_chip(cx)
                    .text_color(muted),
                glided_label(
                    self.motion.scope(self.motion_key("traits-label")),
                    label.clone(),
                ),
                folding_pending("traits-chip-pending", pending, false, 6.),
                Icon::new(IconName::ChevronDown)
            ));

        let p = self.picker_ctx();
        let composer_entity = cx.entity();
        let picker = self
            .picker_popover("traits-popover", tr!("mobile.model"), trigger, cx)
            .content(move |_, window, cx| {
                let mut p = p.with_popover(cx.entity());
                p.compact = composer_entity.read(cx).compact;
                render_traits_pane(&spec, &states, pending_restart, &p, window, cx)
            });
        Some((label, picker.into_any_element()))
    }

    pub(in super::super) fn render_context_meter(&self, cx: &mut Context<Self>) -> AnyElement {
        let composer = self.composer_state(cx);
        let usage = composer.token_usage;
        let account_usage = composer.usage.clone();
        let provider = composer.provider;
        let window_editable = !composer.conversation_read_only
            && self.interactive(cx)
            && super::context_window::context_window_descriptor(&composer).is_some();
        let pct = usage.and_then(|u| context_meter::used_percentage(&u));
        let overloaded = pct.map(context_meter::is_overloaded).unwrap_or(false);
        let ring_color = if overloaded {
            cx.theme().danger
        } else {
            cx.theme().primary
        };
        let mut track = cx.theme().muted_foreground;
        track.a = 0.35;

        let trigger = Button::new("context-meter")
            .motion(&self.button_motion())
            .dbg("context-meter")
            .aria_label(t!("context_window_title"))
            .ghost()
            .with_size(px(BAR_ICON_SIZE))
            .square()
            .touch(self.compact)
            .disabled(!self.interactive(cx))
            .child(div().size(px(16.)).child({
                let motion = self.motion.scope(self.motion_key("context-ring"));
                crate::motion::Sampled::new(move |window, cx| {
                    let pct = motion.transition("pct", pct.unwrap_or(0.0), window, cx);
                    let color = motion.transition("color", ring_color, window, cx);
                    crate::widgets::ring::ring_canvas(pct, color, track).into_any_element()
                })
            }));

        let p = self.picker_ctx();
        self.picker_popover("context-popover", t!("context_window_title"), trigger, cx)
            .content(move |_, window, cx| {
                let compact = crate::window_seam::window_is_compact(window, cx);
                let edit_window = window_editable.then(|| (p.store.clone(), p.session.clone()));
                let host_now = p.store(cx).host_now_secs(cx);
                let limits_of =
                    (compact && p.store(cx).has_full_scope()).then(|| p.store(cx).host_key());
                render_context_meter_pane(
                    usage,
                    account_usage.clone(),
                    provider,
                    pct,
                    compact,
                    host_now,
                    edit_window,
                    limits_of,
                    window,
                    cx,
                )
            })
            .into_any_element()
    }

    pub(in super::super) fn render_permission_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let composer = self.composer_state(cx);
        let Some(control) = PermissionControl::from_composer(&composer) else {
            return permission_notice(&composer, cx);
        };
        let muted = cx.theme().muted_foreground;
        let label = control.shown_label();
        let pending = control.requested.is_some();
        let trigger = self
            .picker_chip("permission-chip", self.interactive(cx))
            .aria_label(tr!("permission.chip", value = label.clone()))
            .child(kids!(
                h_flex()
                    .clip_min()
                    .gap_1p5()
                    .items_center()
                    .text_chip(cx)
                    .text_color(muted),
                Icon::empty().path("icons/lock.svg"),
                fade_box(label),
                folding_pending("permission-chip-pending", pending, false, 6.),
                Icon::new(IconName::ChevronDown)
            ));
        let p = self.picker_ctx();
        let title = control.label.clone();
        self.picker_popover("permission-popover", title, trigger, cx)
            .content(move |_, _, cx| {
                render_permission_pane(&control, &p.with_popover(cx.entity()), cx)
            })
            .into_any_element()
    }

    pub(in super::super) fn render_attach_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let composer = cx.entity();
        let compact = self.compact;
        let host = cx.global::<crate::remote::ClientAttachment>().host();
        let (photos, files) = (host.supports_media_picker(), host.supports_file_picker());
        #[cfg(feature = "native-dialogs")]
        if !photos && !files {
            return crate::material::toolbar_icon_button(
                "attach-files",
                IconName::Plus,
                tr!("attach.attach_files"),
                compact,
            )
            .when(!compact, |button| button.with_size(px(BAR_ICON_SIZE)))
            .dbg("attach-files")
            .on_click(cx.listener(|composer, _, window, cx| composer.pick_paths(window, cx)))
            .into_any_element();
        }
        let trigger = crate::material::toolbar_icon_button(
            "attach-menu",
            IconName::Plus,
            tr!("attach.add"),
            compact,
        )
        .when(!compact, |button| button.with_size(px(BAR_ICON_SIZE)))
        .dbg("attach-menu");

        self.picker_popover("attach-popover", tr!("attach.add"), trigger, cx)
            .content(move |_, _window, cx| {
                let popover = cx.entity();
                let row = |id: &'static str,
                           icon: Icon,
                           label: std::borrow::Cow<'static, str>,
                           picker: Picker,
                           cx: &mut Context<PopoverState>| {
                    let composer = composer.clone();
                    let popover = popover.clone();
                    kids!(
                        crate::material::menu_item_frame(
                            true,
                            crate::material::ItemFill::Hover,
                            cx
                        )
                        .id_dbg(id)
                        .w_full()
                        .items_center()
                        .cursor_pointer()
                        .text_body(true, cx)
                        .muted_fg(cx),
                        icon,
                        fade_text(label)
                    )
                    .on_click(move |_, window, cx| {
                        popover.update(cx, |state, cx| state.dismiss(window, cx));
                        composer.update(cx, |composer, cx| {
                            composer.pick_attachments(picker, window, cx)
                        });
                    })
                };
                v_flex()
                    .w_full()
                    .p_1()
                    .gap_0p5()
                    .child_if(photos, || {
                        row(
                            "attach-photo-library",
                            Icon::empty().path("icons/image.svg"),
                            tr!("attach.photo_library"),
                            Picker::Library,
                            cx,
                        )
                    })
                    .child_if(files, || {
                        row(
                            "attach-files",
                            Icon::new(IconName::File),
                            tr!("attach.files"),
                            Picker::Files,
                            cx,
                        )
                    })
                    .into_any_element()
            })
            .into_any_element()
    }

    pub(in super::super) fn has_overflow_controls(&self, cx: &App) -> bool {
        let composer = self.composer_state(cx);
        !traits_spec(&composer).options.is_empty()
            || PermissionControl::from_composer(&composer).is_some()
            || composer
                .provider
                .and_then(agent::permission_notice)
                .is_some()
    }

    pub(in super::super) fn render_overflow_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let trigger = crate::material::toolbar_icon_button(
            "overflow-controls",
            IconName::Ellipsis,
            t!("more_controls"),
            self.compact,
        )
        .when(!self.compact, |button| button.with_size(px(BAR_ICON_SIZE)))
        .disabled(!self.interactive(cx))
        .dbg("overflow-controls");

        let p = self.picker_ctx();
        self.picker_popover("overflow-popover", t!("more_controls"), trigger, cx)
            .content(move |_, window, cx| {
                render_overflow_pane(&p.with_popover(cx.entity()), window, cx)
            })
            .into_any_element()
    }
}

fn thread_rail(
    provider: ProviderKind,
    agent_id: Option<&str>,
    profile_id: Option<&str>,
) -> PickerRail {
    match agent_id {
        Some(id) => PickerRail::Acp(id.to_string()),
        None => PickerRail::Profile(profile_id.map(str::to_string).unwrap_or_else(|| {
            tcode_core::settings::Settings::builtin_profile_id(provider).to_string()
        })),
    }
}

fn collaboration_rows(store: &WorkspaceStore) -> Vec<ModelRow> {
    store
        .settings_ref()
        .collaborations
        .iter()
        .map(|collaboration| {
            let summary = crate::collaboration_settings::summary(store, collaboration);
            ModelRow {
                model: Some(collaboration.lead.model.clone()),
                name: if collaboration.name.trim().is_empty() {
                    tr_s!("collaborations.unnamed")
                } else {
                    collaboration.name.clone()
                },
                provider: collaboration.lead.provider,
                profile_id: collaboration.lead.profile_id.clone(),
                acp_agent_id: None,
                favorite: Some(collaboration.favorite),
                collaboration: Some((collaboration.id.clone(), summary)),
            }
        })
        .collect()
}

fn rail_rows(
    store: &WorkspaceStore,
    rail: &PickerRail,
    fav_profiles: &[(String, ProviderKind)],
    acp_agents: &[(String, String)],
) -> Vec<ModelRow> {
    match rail {
        PickerRail::Collaborations => collaboration_rows(store),
        PickerRail::Favorites => collaboration_rows(store)
            .into_iter()
            .filter(|row| row.favorite == Some(true))
            .chain(fav_profiles.iter().flat_map(|(id, kind)| {
                let is_builtin = tcode_core::settings::Settings::is_builtin_profile_id(id);
                let profile_id = (!is_builtin).then(|| id.clone());
                let kind = *kind;
                store
                    .picker_models_for_profile(id)
                    .into_iter()
                    .filter(|m| m.favorite)
                    .map(move |m| ModelRow {
                        model: Some(m.id),
                        name: m.name,
                        provider: kind,
                        profile_id: profile_id.clone(),
                        acp_agent_id: None,
                        favorite: Some(true),
                        collaboration: None,
                    })
            }))
            .chain(acp_agents.iter().flat_map(|(id, _)| {
                let agent_id = id.clone();
                store
                    .picker_models_for_acp(id)
                    .into_iter()
                    .filter(|m| m.favorite)
                    .map(move |m| ModelRow {
                        model: Some(m.id),
                        name: m.name,
                        provider: ProviderKind::Acp,
                        profile_id: None,
                        acp_agent_id: Some(agent_id.clone()),
                        favorite: Some(true),
                        collaboration: None,
                    })
            }))
            .collect(),
        PickerRail::Profile(id) => match store.provider_profile_kind(id) {
            Some(kind) => {
                let is_builtin = tcode_core::settings::Settings::is_builtin_profile_id(id);
                store
                    .picker_models_for_profile(id)
                    .into_iter()
                    .map(|m| ModelRow {
                        model: Some(m.id),
                        name: m.name,
                        provider: kind,
                        profile_id: (!is_builtin).then(|| id.clone()),
                        acp_agent_id: None,
                        favorite: Some(m.favorite),
                        collaboration: None,
                    })
                    .collect()
            }
            None => Vec::new(),
        },
        PickerRail::Acp(id) => {
            if store.acp_models(id).is_empty() {
                store
                    .installed_acp_agent(id)
                    .into_iter()
                    .map(|agent| ModelRow {
                        model: None,
                        name: agent.name,
                        provider: ProviderKind::Acp,
                        profile_id: None,
                        acp_agent_id: Some(agent.id),
                        favorite: None,
                        collaboration: None,
                    })
                    .collect()
            } else {
                store
                    .picker_models_for_acp(id)
                    .into_iter()
                    .map(|m| ModelRow {
                        model: Some(m.id),
                        name: m.name,
                        provider: ProviderKind::Acp,
                        profile_id: None,
                        acp_agent_id: Some(id.clone()),
                        favorite: Some(m.favorite),
                        collaboration: None,
                    })
                    .collect()
            }
        }
    }
}

fn traits_spec(composer: &crate::store::ComposerState) -> ModelSpec {
    let options = composer
        .active_option_descriptors
        .iter()
        .filter(|descriptor| {
            !composer.dual
                && !matches!(
                    descriptor_role(descriptor),
                    agent::OptionRole::Permission | agent::OptionRole::ContextWindow
                )
        })
        .cloned()
        .collect();
    ModelSpec {
        options,
        ..composer.active_model_spec.clone().unwrap_or(ModelSpec {
            id: String::new(),
            display_name: String::new(),
            is_default: false,
            options: Vec::new(),
            hears: false,
        })
    }
}

fn descriptor_role(descriptor: &OptionDescriptor) -> agent::OptionRole {
    descriptor.role()
}

fn effort_descriptor(descriptors: &[OptionDescriptor]) -> Option<&OptionDescriptor> {
    descriptors.iter().find(|descriptor| {
        matches!(
            descriptor,
            OptionDescriptor::Select {
                role: agent::OptionRole::Effort,
                ..
            }
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn render_model_pane(
    rows: Rc<[ModelRow]>,
    all_rows: Rc<[ModelRow]>,
    selected: &ModelMarks,
    rail: PickerRail,
    collaborations_rail: bool,
    acp_agents: &[(String, String)],
    pending_restart: bool,
    loading: bool,
    unlisted: Option<String>,
    model_search: &Entity<InputState>,
    composer: &Entity<Composer>,
    p: &PickerCtx,
    cx: &mut Context<PopoverState>,
) -> AnyElement {
    let compact = composer.read(cx).compact;

    let rail_icon = |id: gpui::SharedString,
                     label: gpui::SharedString,
                     icon: Icon,
                     active: bool,
                     target: PickerRail| {
        let composer = composer.clone();
        TabItem::new(id, label)
            .icon(icon)
            .selected(active)
            .on_click(move |_, _, cx| {
                let target = target.clone();
                composer.update(cx, |c, cx| {
                    c.picker_rail = Some(target);
                    cx.notify();
                });
            })
    };

    let mut rail_col = TabBar::new("model-provider-rail-tabs")
        .rail()
        .icon_only(true)
        .compact(compact)
        .aria_label(t!("model_sources"))
        .w_full()
        .item(rail_icon(
            "rail-fav".into(),
            t!("favorites").into(),
            Icon::new(IconName::Star),
            rail == PickerRail::Favorites,
            PickerRail::Favorites,
        ));
    if collaborations_rail {
        rail_col = rail_col.item(rail_icon(
            "rail-collaborations".into(),
            tr!("collaborations.rail").into(),
            Icon::empty().path("icons/users.svg"),
            rail == PickerRail::Collaborations,
            PickerRail::Collaborations,
        ));
    }
    let profiles = native_enabled_profiles(p.store(cx));
    for (id, kind) in profiles {
        let glyph = profile_glyph(p.store(cx), kind, Some(&id));
        let label = p.store(cx).provider_profile_display_name(&id);
        rail_col = rail_col.item(rail_icon(
            ss!("rail-profile-{id}"),
            label.into(),
            glyph,
            rail == PickerRail::Profile(id.clone()),
            PickerRail::Profile(id.clone()),
        ));
    }
    for (id, name) in acp_agents {
        rail_col = rail_col.item(rail_icon(
            ss!("rail-acp-{id}"),
            gpui::SharedString::from(name.clone()),
            crate::provider_card::provider_glyph(ProviderKind::Acp),
            rail == PickerRail::Acp(id.clone()),
            PickerRail::Acp(id.clone()),
        ));
    }
    let show_source = rail == PickerRail::Favorites;
    let lists_collaborations = rail == PickerRail::Collaborations;
    let writes_collaborations = lists_collaborations && p.store(cx).may_operate();
    let rail = div()
        .id("model-provider-rail")
        .flex_none()
        .w(px(if compact { 56. } else { 44. }))
        .h_full()
        .border_r_1()
        .border_color(cx.theme().border)
        .overflow_y_scroll_area()
        .child(div().w_full().py_2().px_1p5().child(rail_col));

    let query = model_search.read(cx).value();
    let swarm = (writes_collaborations
        && all_rows.is_empty()
        && tr!("collaborations.templates.swarm")
            .to_lowercase()
            .contains(&query.to_lowercase()))
    .then(|| p.clone());
    let current = query
        .is_empty()
        .then(|| {
            rows.iter()
                .position(|row| row.is_selected(&selected.running))
        })
        .flatten();
    let build_list = {
        let selected = selected.clone();
        let p = p.clone();
        move |rows: Rc<[ModelRow]>, current: Option<usize>| {
            let count = rows.len();
            let keys: Rc<[u64]> = rows.iter().map(model_row_key).collect();
            let leaving = {
                let (all_rows, selected, p) = (all_rows.clone(), selected.clone(), p.clone());
                move |key, _: &mut Window, cx: &mut App| {
                    let index = all_rows.iter().position(|row| model_row_key(row) == key)?;
                    Some(render_model_row(
                        &all_rows[index],
                        index,
                        &selected,
                        show_source,
                        &p,
                        cx,
                    ))
                }
            };
            let (selected, p) = (selected.clone(), p.clone());
            crate::scroll::VirtualList::measured("model-picker-rows", count, move |index, _, cx| {
                div()
                    .when(index + 1 < count, |row| row.pb_0p5())
                    .child(render_model_row(
                        &rows[index],
                        index,
                        &selected,
                        show_source,
                        &p,
                        cx,
                    ))
            })
            .reveal(current)
            .keyed(keys, crate::motion::KEYSTROKE, leaving)
            .grow_min_h()
            .px_1()
            .py_1()
            .into_any_element()
        }
    };
    let state = if !rows.is_empty() {
        2
    } else if loading {
        0
    } else {
        1
    };
    let shown_rows = rows.clone();
    let content = crate::motion::Sampled::new(move |window, cx| {
        let last = window.use_keyed_state("model-picker-last-rows", cx, |_, _| shown_rows.clone());
        if !shown_rows.is_empty() && !Rc::ptr_eq(last.read(cx), &shown_rows) {
            last.update(cx, |last, _| *last = shown_rows.clone());
        }
        let last = last.read(cx).clone();
        let fade = crate::motion::CrossFade::new("model-picker-states", state, 3, window, cx);
        let layers: Vec<(usize, AnyElement)> = (0..3)
            .filter(|layer| fade.shows(*layer))
            .map(|layer| {
                let content = match (layer, &swarm) {
                    (0, _) => {
                        crate::material::empty_row(t!("loading_models"), cx).into_any_element()
                    }
                    (1, Some(p)) => {
                        let p = p.clone();
                        crate::collaboration_settings::swarm_row(compact, cx, move |window, cx| {
                            p.dismiss(window, cx);
                            crate::collaboration_settings::open_swarm(&p.store, cx);
                        })
                    }
                    (1, None) => crate::material::empty_row(
                        match &unlisted {
                            Some(error) => t!("models_unlisted", error = error),
                            None if lists_collaborations => tr!("palette.no_matches"),
                            None => t!("no_models"),
                        },
                        cx,
                    )
                    .into_any_element(),
                    _ if state == 2 => build_list(shown_rows.clone(), current),
                    _ => build_list(last.clone(), None),
                };
                (
                    layer,
                    v_flex().size_full().child(content).into_any_element(),
                )
            })
            .collect();
        fade.fill()
            .render(layers)
            .grow_min_h()
            .w_full()
            .into_any_element()
    });
    let list = div()
        .id("model-picker-list")
        .role(Role::ListBox)
        .aria_label(t!("model_results"))
        .flex()
        .flex_col()
        .grow_min_h()
        .child(content)
        .into_any_element();

    let pane = kids!(
        v_flex().grow_min().min_h_0(),
        h_flex()
            .items_center()
            .gap_1()
            .px_3()
            .pt_2()
            .pb_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div().grow_min().child(
                    Input::new(model_search)
                        .placeholder(t!("search_models"))
                        .appearance(false),
                ),
            )
            .child_if(writes_collaborations, || {
                let p = p.clone();
                Button::new_dbg("collaboration-new")
                    .ghost_xs()
                    .touch(compact)
                    .icon(IconName::Plus)
                    .aria_tooltip(tr!("collaborations.new"))
                    .on_click(move |_, window, cx| {
                        p.dismiss(window, cx);
                        crate::collaboration_settings::open_plan(
                            &p.store,
                            crate::collaboration_settings::PlanTarget::Blank(
                                tcode_core::collaboration::CollaborationKind::Team,
                            ),
                            cx,
                        );
                    })
            }),
        list
    )
    .child_opt(selected.note.clone(), |note| {
        footer_note_bar(note, compact, cx)
    })
    .child(folding_note(
        "model-restart-note",
        pending_restart,
        move |cx| footer_note_bar(ts!("restart_note"), compact, cx).into_any_element(),
    ));

    let key_rows: Vec<ModelRow> = rows.iter().take(9).cloned().collect();
    let p_key = p.clone();

    let pane = kids!(
        h_flex()
            .key_context("ModelPicker")
            .when(!compact, |pane| pane.w(px(360.)))
            .when(compact, |pane| pane.w_full())
            .h(px(360.))
            .items_stretch()
            .rounded(crate::material::radius_card(cx))
            .overflow_hidden()
            .on_key_down(move |ev, window, cx| {
                if !ev.keystroke.modifiers.secondary(cx) {
                    return;
                }
                if let Ok(n) = ev.keystroke.key.parse::<usize>()
                    && n >= 1
                    && n <= key_rows.len()
                {
                    let row = key_rows[n - 1].clone();
                    p_key.store.update(cx, |store, _| {
                        row.select(store, p_key.session.clone().unwrap_or_default())
                    });
                    p_key.dismiss(window, cx);
                }
            }),
        rail,
        pane
    );
    if compact {
        return kids!(
            v_flex().w_full().min_h_0(),
            pane,
            render_compact_model_footer(p, cx)
        )
        .into_any_element();
    }
    pane.into_any_element()
}

fn render_compact_model_footer(p: &PickerCtx, cx: &mut Context<PopoverState>) -> impl IntoElement {
    let composer_state = p.composer_state(cx);
    let states = OptionStates::of(&composer_state);
    let effort = match effort_descriptor(&traits_spec(&composer_state).options) {
        Some(OptionDescriptor::Select { id, options, .. }) => {
            let mut label = ts!("effort");
            if states.pending(id).is_some() {
                label = format!("{label} · {}", tr!("permission.pending"));
            }
            Some((
                id.clone(),
                label,
                options.clone(),
                states.shown_str(id).map(str::to_owned),
            ))
        }
        _ => None,
    };

    let group = |label: gpui::SharedString, track: ChoiceGroup, cx: &mut Context<PopoverState>| {
        crate::material::section(Some(label), cx)
            .gap_sm(cx)
            .child(track)
    };

    let spacing = &cx.theme().tokens.spacing;
    let mut footer = v_flex()
        .flex_none()
        .w_full()
        .gap(spacing.md)
        .px(px(crate::material::COMPACT_PAGE_INSET))
        .pt(spacing.md);
    if let Some((effort_id, label, options, current)) = effort {
        let segments = options
            .iter()
            .map(|option| {
                let selected = current.as_deref() == Some(option.value.as_str());
                let (p, value, effort_id) = (p.clone(), option.value.clone(), effort_id.clone());
                Choice::new(ss!("compact-effort-{}", option.value), option.label.clone())
                    .selected(selected)
                    .on_select(move |_, cx| {
                        p.set(&effort_id, serde_json::Value::String(value.clone()), cx)
                    })
            })
            .collect::<Vec<_>>();
        let track = ChoiceGroup::new("compact-effort")
            .compact(true)
            .aria_label(label.clone())
            .choices(segments);
        footer = footer.child(group(label.into(), track, cx));
        if let Some(note) = states.unconfirmed_note(&effort_id) {
            footer = footer.child(crate::typography::secondary(note, true, cx));
        }
    }

    if let Some(control) = PermissionControl::from_composer(&composer_state) {
        let shown = control.requested.as_ref().or(control.current.as_ref());
        let segments = control
            .rows
            .iter()
            .map(|row| {
                let (p, id, value) = (p.clone(), control.id.clone(), row.value.clone());
                Choice::new(ss!("compact-permission-{}", row.value), row.label.clone())
                    .selected(shown == Some(&row.value))
                    .recommended(row.recommended)
                    .disabled(row.unavailable.is_some())
                    .on_select(move |_, cx| p.set(&id, value.clone(), cx))
            })
            .collect::<Vec<_>>();
        let track = ChoiceGroup::new("compact-permission")
            .compact(true)
            .aria_label(control.label.clone())
            .choices(segments);
        let label = match (control.requested.is_some(), control.apply_hint()) {
            (true, Some(hint)) => {
                format!("{} · {} · {hint}", control.label, tr!("permission.pending"))
            }
            (true, None) => format!("{} · {}", control.label, tr!("permission.pending")),
            (false, _) => control.label.clone(),
        };
        footer = footer.child(group(label.into(), track, cx));
        if let Some(note) = control.note.clone() {
            footer = footer.child(crate::typography::secondary(note, true, cx));
        }
    } else {
        footer = footer.child(permission_notice(&composer_state, cx));
    }
    footer
        .child(div().h(cx.theme().tokens.spacing.sm).flex_none())
        .id("compact-model-footer")
        .occlude()
        .border_t_1()
        .border_color(cx.theme().border)
}

#[allow(clippy::too_many_arguments)]
fn render_model_row(
    row: &ModelRow,
    index: usize,
    selected: &ModelMarks,
    show_source: bool,
    p: &PickerCtx,
    cx: &App,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let is_current = row.is_selected(&selected.running);
    let is_pending = row.is_pending(selected);
    let name = row.name.clone();
    let provider = row.provider;
    let favorite = row.favorite.zip(row.model.clone());
    let fav_collaboration = row.collaboration_id().map(str::to_owned);
    let edited = fav_collaboration
        .clone()
        .filter(|_| p.store(cx).may_operate());
    let compact = p.compact;

    let accessible_label = ts!("model_option", model = name.clone());
    kids!(crate::material::menu_item_frame(compact, crate::material::ItemFill::Hover, cx)
        .id(("model-row", index))
        .when(is_current, |row| row.dbg("model-row-current"))
        .role(Role::ListBoxOption)
        .aria_label(accessible_label)
        .aria_selected(is_current)
        .when(is_current, |row| row.aria_active_descendant())
        .flex_none()
        .w_full()
        .items_center()
        .cursor_pointer()
        .when(is_current, |row| row.bg(cx.theme().list_active))
        .on_click(clone_move!(selection = row, p => move |_, window, cx| {
            let selection = selection.clone();
            p.store.update(cx, |store, _| {
                selection.select(store, p.session.clone().unwrap_or_default())
            });
            p.dismiss(window, cx);
        })), v_flex()
                .grow_min()
                .child(
                    kids!(h_flex()
                        .gap_1p5()
                        .items_center()
                        .text_body(compact, cx), fade_box(name), if is_current => Icon::new(IconName::Check).text_color(cx.theme().primary), if is_pending => crate::typography::secondary(
                                tr!("permission.pending"),
                                compact,
                                cx,
                            )),
                )
                .child_if(show_source || row.collaboration.is_some(), || {
                    let store = p.store(cx);
                    let glyph = profile_glyph(store, row.provider, row.profile_id.as_deref());
                    let label = match (&row.collaboration, &row.acp_agent_id, &row.profile_id) {
                        (Some((_, summary)), _, _) => gpui::SharedString::from(summary.clone()),
                        (None, Some(id), _) => store
                            .installed_acp_agent(id)
                            .map(|agent| agent.name)
                            .unwrap_or_else(|| id.clone())
                            .into(),
                        (None, None, Some(id)) => store.provider_profile_display_name(id).into(),
                        (None, None, None) => {
                            gpui::SharedString::from(provider_label(row.provider))
                        }
                    };
                    kids!(h_flex()
                        .gap_1()
                        .items_center()
                        .text_secondary(compact, cx), glyph, fade_text(label))
                }), if index < 9 && !compact => crate::widgets::kbd::Kbd::new(gpui::Keystroke {
                    modifiers: gpui::Modifiers::secondary_key(cx),
                    key: (index + 1).to_string(),
                    key_char: None,
                })
                .outline())
        .child_opt(favorite, |(is_fav, fav_id)| {
            let fav_profile_id = row.profile_id.clone();
            let fav_acp_agent_id = row.acp_agent_id.clone();
            Button::new(("model-fav", index))
                .dbg(format!("model-fav-{index}"))
                .ghost_xs()
                .touch(compact)
                .aria_label(t_if!(is_fav, "remove_favorite", "add_favorite"))
                .icon(
                    Icon::new(if is_fav {
                        IconName::StarFill
                    } else {
                        IconName::Star
                    })
                    .text_color(if is_fav {
                        rgb(tcode_core::settings::builtin_provider_color(
                            ProviderKind::ClaudeCode,
                        )
                        .expect("Claude has a brand color"))
                        .into()
                    } else {
                        muted
                    }),
                )
                .on_click(clone_move!(p => move |_, _, cx| {
                    cx.stop_propagation();
                    let fav_id = fav_id.clone();
                    let fav_profile_id = fav_profile_id.clone();
                    let fav_acp_agent_id = fav_acp_agent_id.clone();
                    p.store.update(cx, |store, cx| match &fav_collaboration {
                        Some(id) => store.toggle_favorite_collaboration(id),
                        None => store.toggle_favorite_model(
                            provider,
                            fav_profile_id,
                            fav_acp_agent_id,
                            fav_id,
                            cx,
                        ),
                    });
                    if let Some(popover) = &p.popover {
                        popover.update(cx, |_, cx| cx.notify());
                    }
                }))
        })
        .child_opt(edited, |id| {
            Button::new(("collaboration-edit", index))
                .dbg(format!("collaboration-edit-{index}"))
                .ghost_xs()
                .touch(compact)
                .aria_tooltip(tr!("collaborations.dialog.edit"))
                .icon(Icon::new(IconName::Pencil).text_color(muted))
                .on_click(clone_move!(p => move |_, window, cx| {
                    cx.stop_propagation();
                    p.dismiss(window, cx);
                    crate::collaboration_settings::open_plan(
                        &p.store,
                        crate::collaboration_settings::PlanTarget::Existing(id.clone()),
                        cx,
                    );
                }))
        })
        .into_any_element()
}

struct PermissionRow {
    value: serde_json::Value,
    label: String,
    description: Option<String>,
    unavailable: Option<String>,
    recommended: bool,
}

struct PermissionControl {
    id: String,
    label: String,
    rows: Vec<PermissionRow>,
    current: Option<serde_json::Value>,
    requested: Option<serde_json::Value>,
    note: Option<gpui::SharedString>,
    apply: agent::ApplyTiming,
}

impl PermissionControl {
    fn from_composer(composer: &crate::store::ComposerState) -> Option<Self> {
        let descriptor = composer
            .active_option_descriptors
            .iter()
            .find(|descriptor| {
                matches!(
                    descriptor,
                    OptionDescriptor::Select {
                        role: agent::OptionRole::Permission,
                        ..
                    }
                )
            })
            .cloned()?;
        let (id, label, rows) = match &descriptor {
            OptionDescriptor::Select {
                id,
                label,
                options,
                recommended,
                ..
            } => {
                let rows = options
                    .iter()
                    .map(|option| {
                        let refused = option
                            .approval
                            .zip(composer.space_policy.as_ref())
                            .is_some_and(|(class, policy)| !policy.allows_class(class));
                        let (label, description) = crate::i18n::permission_option(id, option);
                        PermissionRow {
                            recommended: recommended.as_deref() == Some(option.value.as_str()),
                            description,
                            value: serde_json::Value::String(option.value.clone()),
                            label,
                            unavailable: option
                                .unavailable
                                .as_ref()
                                .map(|reason| {
                                    crate::i18n::translate_english("permission.unavailable", reason)
                                        .into_owned()
                                })
                                .or_else(|| {
                                    refused.then(|| tr_s!("space_policy.permission_unavailable"))
                                }),
                        }
                    })
                    .collect();
                (id.clone(), label.clone(), rows)
            }
            OptionDescriptor::Boolean { .. } => return None,
        };
        let states = OptionStates::of(composer);
        let current = states.running(&id).cloned();
        let requested = states.pending(&id).cloned();
        let apply = if descriptor.requires_restart(current.as_ref(), requested.as_ref()) {
            agent::ApplyTiming::Restart
        } else {
            descriptor.value_apply(requested.as_ref().or(current.as_ref()))
        };
        Some(Self {
            label: crate::i18n::translate_english(&format!("permission.controls.{id}"), &label)
                .into_owned(),
            current,
            requested,
            note: states.unconfirmed_note(&id).map(Into::into),
            id,
            rows,
            apply,
        })
    }

    fn row_label(&self, value: Option<&serde_json::Value>) -> Option<String> {
        self.rows
            .iter()
            .find(|row| Some(&row.value) == value)
            .map(|row| row.label.clone())
    }

    fn shown_label(&self) -> String {
        self.row_label(self.requested.as_ref().or(self.current.as_ref()))
            .unwrap_or_else(|| self.label.clone())
    }

    fn apply_hint(&self) -> Option<std::borrow::Cow<'static, str>> {
        match self.apply {
            agent::ApplyTiming::Live => None,
            agent::ApplyTiming::NextTurn => Some(tr!("permission.next_turn")),
            agent::ApplyTiming::Restart => Some(tr!("permission.restart")),
        }
    }
}

fn permission_notice(composer: &crate::store::ComposerState, cx: &App) -> AnyElement {
    let Some(notice) = composer.provider.and_then(agent::permission_notice) else {
        return crate::empty();
    };
    let notice: gpui::SharedString =
        crate::i18n::translate_english("permission.notice", notice).into();
    let muted = cx.theme().muted_foreground;
    kids!(
        h_flex()
            .id_dbg("permission-notice")
            .min_w_0()
            .px_2()
            .py_1()
            .gap_1p5()
            .items_center()
            .text_chip(cx)
            .text_color(muted),
        Icon::empty().path("icons/lock.svg").flex_none(),
        div().grow_min().child(notice)
    )
    .into_any_element()
}

fn render_permission_pane(
    control: &PermissionControl,
    p: &PickerCtx,
    cx: &mut Context<PopoverState>,
) -> AnyElement {
    let primary = cx.theme().primary;
    let compact = p.compact;
    let caption = |text: gpui::SharedString| crate::typography::secondary(text, compact, cx);
    let mut list = v_flex()
        .id("permission-menu")
        .role(Role::Menu)
        .aria_label(control.label.clone())
        .w_full()
        .p_1()
        .gap_0p5();
    for (index, option) in control.rows.iter().enumerate() {
        let effective = control.current.as_ref() == Some(&option.value);
        let pending = control.requested.as_ref() == Some(&option.value);
        let disabled = option.unavailable.is_some();
        let (p, value, id) = (p.clone(), option.value.clone(), control.id.clone());
        list = list.child(
            crate::material::menu_item_frame(
                compact,
                if disabled {
                    crate::material::ItemFill::Inert
                } else {
                    crate::material::ItemFill::highlight(effective, cx.theme().list_active)
                },
                cx,
            )
            .id(("permission-row", index))
            .dbg(format!("permission-row-{index}"))
            .role(Role::MenuItem)
            .aria_label(
                std::iter::once(option.label.as_str())
                    .chain(option.description.as_deref())
                    .chain(option.unavailable.as_deref())
                    .collect::<Vec<_>>()
                    .join(": "),
            )
            .aria_selected(effective)
            .when(effective, |row| row.aria_active_descendant())
            .w_full()
            .items_start()
            .when(disabled, |row| row.opacity(0.55))
            .when(!disabled, |row| {
                row.cursor_pointer()
                    .on_click(move |_, window, cx| p.set_dismiss(&id, value.clone(), window, cx))
            })
            .child(
                v_flex()
                    .grow_min()
                    .gap_0p5()
                    .child(
                        kids!(h_flex()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .text_body(compact, cx), fade_box(option.label.clone()), if option.recommended => crate::typography::secondary(
                                    fade_text(tr!("permission.recommended")),
                                    compact,
                                    cx,
                                ), if effective => Icon::new(IconName::Check).text_color(primary), folding_pending(
                                ss!("permission-row-pending-{index}"),
                                pending,
                                compact,
                                6.,
                            )),
                    )
                    .when_some(option.description.clone(), |column, description| {
                        column.child(caption(description.into()))
                    })
                    .when_some(option.unavailable.clone(), |column, reason| {
                        column.child(caption(reason.into()))
                    }),
            ),
        );
    }
    let mut pane = v_flex()
        .dbg("permission-pane")
        .w_full()
        .when(!compact, |pane| pane.w(px(280.)))
        .child(list);
    if let Some(note) = control.note.clone() {
        pane = pane.child(footer_note_bar(caption(note), compact, cx));
    }
    if let Some(hint) = control.apply_hint() {
        pane = pane.child(footer_note_bar(caption(hint.into()), compact, cx));
    }
    pane.into_any_element()
}

fn footer_note_bar(content: impl IntoElement, compact: bool, cx: &App) -> gpui::Div {
    div()
        .px_3()
        .py_1p5()
        .border_t_1()
        .border_color(cx.theme().border)
        .text_secondary(compact, cx)
        .child(content)
}

fn render_effort_slider(
    p: &PickerCtx,
    window: &mut Window,
    cx: &mut Context<PopoverState>,
) -> Option<AnyElement> {
    let composer_state = p.composer_state(cx);
    let states = OptionStates::of(&composer_state);
    let (effort_id, levels) = match effort_descriptor(&composer_state.active_option_descriptors)? {
        OptionDescriptor::Select { id, options, .. } => (id.clone(), options.clone()),
        OptionDescriptor::Boolean { .. } => return None,
    };
    if levels.len() < 2 {
        return None;
    }
    let current = states
        .shown_str(&effort_id)
        .and_then(|value| levels.iter().position(|level| level.value == value))?;
    let pending = states.pending(&effort_id).is_some();
    let note = states.unconfirmed_note(&effort_id);
    let key = levels
        .iter()
        .map(|level| level.value.as_str())
        .collect::<Vec<_>>()
        .join("|");
    let state = window.use_keyed_state(ss!("effort-slider-{key}"), cx, |_, cx| {
        let p = p.clone();
        let values: Vec<String> = levels.iter().map(|level| level.value.clone()).collect();
        let mut applied = current;
        cx.subscribe_self(move |_, event: &SliderEvent, cx| {
            let SliderEvent::Change(value) = event else {
                return;
            };
            let index = value.end().round() as usize;
            if index == applied {
                return;
            }
            let Some(value) = values.get(index) else {
                return;
            };
            applied = index;
            p.set(&effort_id, serde_json::Value::String(value.clone()), cx);
        })
        .detach();
        SliderState::new()
            .min(0.)
            .max((levels.len() - 1) as f32)
            .step(1.)
            .default_value(current as f32)
    });
    let shown = (state.read(cx).value().end().round() as usize).min(levels.len() - 1);
    let accent = crate::motion::step(
        ss!("effort-accent-{key}"),
        if shown == levels.len() - 1 {
            cx.theme().max_effort_accent()
        } else {
            cx.theme().primary
        },
        window,
        cx,
    );
    let level_label = crate::motion::cross_fade_part(
        ss!("effort-label-{key}"),
        levels[shown].label.clone(),
        window,
        cx,
        move |label, _, _| {
            div()
                .text_color(accent)
                .child(fade_text(label.clone()))
                .into_any_element()
        },
    );
    Some(
        kids!(
            v_flex().w_full(),
            kids!(
                h_flex()
                    .py(cx.theme().tokens.spacing.sm)
                    .justify_center()
                    .items_center()
                    .gap_1()
                    .text_body(false, cx),
                div().muted_fg(cx).child(fade_text(t!("effort"))),
                level_label,
                folding_pending("effort-slider-pending", pending, false, 4.)
            ),
            div()
                .h(px(32.))
                .px(px(6.))
                .py(px(2.))
                .flex()
                .items_center()
                .child(
                    crate::widgets::Slider::new(&state)
                        .accessibility_label(t!("effort"))
                        .fill(accent),
                )
        )
        .when_some(note, |slider, note| {
            slider.child(
                div()
                    .px_2()
                    .pb_1()
                    .text_center()
                    .text_secondary(false, cx)
                    .child(note),
            )
        })
        .into_any_element(),
    )
}

fn render_traits_pane(
    spec: &ModelSpec,
    states: &OptionStates,
    pending_restart: bool,
    p: &PickerCtx,
    window: &mut Window,
    cx: &mut Context<PopoverState>,
) -> AnyElement {
    let primary = cx.theme().primary;
    let compact = p.compact;
    let default_suffix = ts!("option_default");
    let section_note = |id: &str, cx: &mut Context<PopoverState>| {
        states.unconfirmed_note(id).map(|note| {
            div()
                .flex_none()
                .px_2()
                .pb_1()
                .text_secondary(compact, cx)
                .child(note)
                .into_any_element()
        })
    };

    let section_header = |label: &str, cx: &mut Context<PopoverState>| -> AnyElement {
        div()
            .flex_none()
            .px_2()
            .pt_2()
            .pb_1()
            .text_caption(cx)
            .child(fade_text(label.to_string()))
            .into_any_element()
    };

    let mut pane = v_flex().w_full().p_1().gap_0p5();

    let trait_row = |id: &str,
                     index: usize,
                     text: String,
                     flags: (bool, bool),
                     value: serde_json::Value,
                     cx: &mut Context<PopoverState>| {
        let (is_selected, is_pending) = flags;
        let (p, opt_id) = (p.clone(), id.to_owned());
        kids!(crate::material::menu_item_frame(compact, crate::material::ItemFill::Hover, cx)
            .id(ss!("trait-opt-{id}-{index}"))
            .flex_none()
            .w_full()
            .items_center()
            .cursor_pointer()
            .text_body(compact, cx), fade_flex(text), folding_pending(
                ss!("trait-opt-pending-{id}-{index}"),
                is_pending,
                compact,
                6.,
            ), if is_selected => Icon::new(IconName::Check).text_color(primary))
        .on_click(move |_, window, cx| p.set_dismiss(&opt_id, value.clone(), window, cx))
    };
    let fast = FastMode::of(spec);
    for descriptor in &spec.options {
        let fast_owned = fast
            .as_ref()
            .is_some_and(|fast| descriptor.id() == fast.option_id);
        match descriptor {
            OptionDescriptor::Select {
                id,
                label,
                options,
                default_value,
                role,
                ..
            } => {
                let options: Vec<agent::SelectOption> = if fast_owned {
                    options
                        .iter()
                        .filter(|choice| choice.speed.is_none())
                        .cloned()
                        .collect()
                } else {
                    options.clone()
                };
                if fast_owned && options.len() < 2 {
                    continue;
                }
                let options = &options;
                if *role == agent::OptionRole::Effort
                    && let Some(slider) = render_effort_slider(p, window, cx)
                {
                    pane = pane.child(slider);
                    continue;
                }
                pane = pane.child(section_header(label, cx));
                if let Some(note) = section_note(id, cx) {
                    pane = pane.child(note);
                }
                let running = states.running(id).and_then(serde_json::Value::as_str);
                let pending = states.pending(id).and_then(serde_json::Value::as_str);
                for (index, opt) in options.iter().enumerate() {
                    let is_default = default_value.as_deref() == Some(opt.value.as_str());
                    let mut text = opt.label.clone();
                    if is_default {
                        text.push_str(&default_suffix);
                    }
                    pane = pane.child(trait_row(
                        id,
                        index,
                        text,
                        (
                            running == Some(opt.value.as_str()),
                            pending == Some(opt.value.as_str()),
                        ),
                        serde_json::Value::String(opt.value.clone()),
                        cx,
                    ));
                }
            }
            OptionDescriptor::Boolean { id, label, .. } => {
                if fast_owned {
                    continue;
                }
                pane = pane.child(section_header(label, cx));
                if let Some(note) = section_note(id, cx) {
                    pane = pane.child(note);
                }
                let running = states.running(id).and_then(serde_json::Value::as_bool);
                let pending = states.pending(id).and_then(serde_json::Value::as_bool);
                for (index, (value, text)) in [(true, ts!("on")), (false, ts!("off"))]
                    .into_iter()
                    .enumerate()
                {
                    pane = pane.child(trait_row(
                        id,
                        index,
                        text,
                        (running == Some(value), pending == Some(value)),
                        serde_json::Value::Bool(value),
                        cx,
                    ));
                }
            }
        }
    }

    pane = pane.child(div().flex_none().child(folding_note(
        "traits-restart-note",
        pending_restart,
        move |cx| {
            div()
                .px_2()
                .py_1p5()
                .border_t_1()
                .border_color(cx.theme().border)
                .text_secondary(compact, cx)
                .child(t!("restart_note"))
                .into_any_element()
        },
    )));
    kids!(
        div()
            .relative()
            .w_full()
            .when(!compact, |pane| pane.w(px(280.))),
        div()
            .id("traits-options-scroll")
            .w_full()
            .max_h(px(360.))
            .overflow_y_scroll_area()
            .child(pane),
        render_fast_mode_bolt(
            fast.as_ref(),
            &states.shown_selections(&spec.options),
            p,
            cx,
        )
    )
    .into_any_element()
}

fn render_fast_mode_bolt(
    fast: Option<&FastMode>,
    selections: &[agent::OptionSelection],
    p: &PickerCtx,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let level = fast.map(|fast| fast.level(selections));
    let (path, color) = match level {
        None => ("icons/zap-off.svg", theme.muted_foreground),
        Some(FastLevel::Off) => ("icons/zap.svg", theme.muted_foreground),
        Some(FastLevel::Fast) => ("icons/zap-filled.svg", theme.fast_mode_accent()),
        Some(FastLevel::Ultra) => ("icons/zaps-filled.svg", theme.fast_mode_accent()),
    };
    let icon = Icon::empty().path(path).text_color(color);
    let wrapper = div()
        .absolute()
        .top_1()
        .right_1()
        .block_mouse_except_scroll();
    let Some((fast, level)) = fast.zip(level) else {
        let unsupported = t!("fast_mode_unsupported");
        return wrapper
            .child(
                crate::material::toolbar_icon_button(
                    "traits-fast-mode",
                    icon,
                    unsupported.clone(),
                    p.compact,
                )
                .dbg("traits-fast-mode")
                .unavailable(unsupported),
            )
            .into_any_element();
    };
    let (fast, p) = (fast.clone(), p.clone());
    wrapper
        .child(
            crate::material::toolbar_icon_button(
                "traits-fast-mode",
                icon,
                t!("fast_mode"),
                p.compact,
            )
            .dbg("traits-fast-mode")
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                p.set(&fast.option_id, fast.value(fast.next(level)), cx);
            }),
        )
        .into_any_element()
}

fn render_overflow_pane(
    p: &PickerCtx,
    window: &mut Window,
    cx: &mut Context<PopoverState>,
) -> AnyElement {
    let composer = p.composer_state(cx);
    let spec = traits_spec(&composer);
    let traits = (!spec.options.is_empty()).then(|| {
        render_traits_pane(
            &spec,
            &OptionStates::of(&composer),
            composer.options_pending_restart,
            p,
            window,
            cx,
        )
    });
    let permission = match PermissionControl::from_composer(&composer) {
        Some(control) => kids!(
            v_flex().w_full(),
            div()
                .flex_none()
                .px_3()
                .pt_3()
                .text_caption(cx)
                .child(fade_text(control.label.clone())),
            render_permission_pane(&control, p, cx)
        )
        .into_any_element(),
        None => permission_notice(&composer, cx),
    };
    let divided = traits.is_some();
    kids!(
        v_flex()
            .dbg("overflow-pane")
            .w_full()
            .when(!p.compact, |pane| pane.w(px(280.))),
        ..traits,
        div()
            .w_full()
            .when(divided, |section| {
                section.border_t_1().border_color(cx.theme().border)
            })
            .child(permission)
    )
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_context_meter_pane(
    usage: Option<TokenUsage>,
    account_usage: Option<tcode_core::usage::ProviderUsage>,
    provider: Option<ProviderKind>,
    pct: Option<f32>,
    compact: bool,
    host_now: u64,
    edit_window: Option<(Entity<WorkspaceStore>, Option<String>)>,
    limits_of: Option<crate::store::HostKey>,
    window: &mut Window,
    cx: &mut Context<PopoverState>,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let overloaded = pct.map(context_meter::is_overloaded).unwrap_or(false);
    let glide = |id: &str| ss!("context-pane-{id}");
    crate::time::redraw_each_minute(glide("minutes"), window, cx);
    let bar_color = if overloaded {
        cx.theme().danger
    } else {
        cx.theme().primary
    };
    let mut pane = v_flex()
        .dbg("context-pane")
        .w_full()
        .when(!compact, |pane| pane.w(px(256.)).p_3())
        .gap_2();

    let used = usage.as_ref().and_then(context_meter::used_tokens);
    let max = usage.and_then(|u| u.context_window);
    let pct_label = context_meter::format_percentage(pct);
    let stat: AnyElement = match max {
        Some(max) => h_flex()
            .gap_1()
            .text_meta_mono(compact, cx)
            .when_some(pct_label, |row, label| kids!(row, label, "·"))
            .child(format!(
                "{}/{}",
                context_meter::format_tokens(used),
                context_meter::format_tokens(Some(max))
            ))
            .into_any_element(),
        _ => crate::typography::meta_mono(context_meter::format_tokens(used), compact, cx)
            .into_any_element(),
    };
    pane = pane.child(kids!(
        h_flex().w_full().justify_between().items_center().gap_3(),
        h_flex()
            .gap_1()
            .items_center()
            .child(crate::typography::caption(
                fade_text(t!("context_window_title")),
                cx,
            ))
            .when_some(edit_window, |title, (store, session_id)| {
                let popover = cx.entity();
                let label = ts!("context_window_edit");
                title.child(
                    Button::new_dbg("context-window-edit")
                        .ghost_xs()
                        .touch(compact)
                        .aria_tooltip(label)
                        .icon(Icon::empty().path("icons/pencil.svg"))
                        .on_click(move |_, window, cx| {
                            popover.update(cx, |state, cx| state.dismiss(window, cx));
                            super::context_window::open(
                                store.clone(),
                                session_id.clone(),
                                window,
                                cx,
                            );
                        }),
                )
            }),
        stat
    ));

    if let Some(shown) = crate::motion::shown(glide("bar"), pct.map(|_| ()), window, cx) {
        pane = pane.child(
            shown.fold(
                Progress::new(glide("context"))
                    .small()
                    .color(bar_color)
                    .when(overloaded, |bar| {
                        bar.track(crate::material::StatusTone::Danger.subtle(cx))
                    })
                    .value(pct.unwrap_or_default()),
            ),
        );
    }

    let freshness = match usage.map(|u| u.freshness) {
        Some(agent::ContextFreshness::Current) if used.is_some() => "composer.context_latest",
        Some(agent::ContextFreshness::LastKnown) => "composer.context_last_known",
        Some(agent::ContextFreshness::Compacting) => "chat.context_compacting",
        _ => "composer.context_updating",
    };
    pane = pane.child(crate::typography::secondary(tr!(freshness), compact, cx));

    if let Some(shown) = crate::motion::shown(
        glide("total"),
        usage.and_then(|u| u.total_processed_tokens),
        window,
        cx,
    ) {
        let total = shown.value;
        pane = pane.child(shown.fold(kids!(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .text_secondary(compact, cx),
                fade_text(t!("total_processed")),
                context_meter::format_tokens(Some(total))
            )));
    }

    if let Some(provider) = provider {
        pane = pane.child(div().pt_1().text_secondary(compact, cx).child(t!(
            "compacts_automatically",
            provider = provider_label(provider)
        )));
    }

    if let Some(shown) = crate::motion::shown(
        glide("account"),
        account_usage.filter(|a| a.error.is_some() || !a.windows.is_empty()),
        window,
        cx,
    ) {
        let account = shown.value.clone();
        let mut section = v_flex().w_full().gap_2();
        section = section.child(crate::material::faded_hairline(cx));
        let trailing = account
            .plan
            .as_deref()
            .map(crate::usage::plan_label)
            .unwrap_or_else(|| {
                let ago = crate::time::humanize_ago(host_now.saturating_sub(account.fetched_at));
                tr_s!("usage.updated", when = ago)
            });
        section = section.child(kids!(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_3()
                .text_caption(cx),
            fade_text(tr!("usage.title")),
            fade_text(trailing)
        ));
        if let Some(unavailable) =
            crate::motion::shown_if(glide("unavailable"), account.error.is_some(), window, cx)
        {
            section = section.child(unavailable.fold(crate::typography::secondary(
                tr!("usage.unavailable"),
                compact,
                cx,
            )));
        }
        let now = host_now;
        for (index, limit) in account.windows.iter().enumerate() {
            section = section.child(
                kids!(
                    v_flex().w_full().gap_xxs(cx),
                    kids!(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .text_secondary(compact, cx),
                        div()
                            .text_color(muted)
                            .child(fade_text(crate::usage::window_label(limit))),
                        div()
                            .mono(cx)
                            .text_color(muted)
                            .child(crate::usage::amount_label(limit, cx))
                    ),
                    crate::usage::window_bar(glide(&format!("limit-{index}")), limit, now, cx)
                )
                .when_some(crate::usage::timing_label(limit, now, cx), |col, label| {
                    col.child(crate::typography::secondary(label, compact, cx))
                }),
            );
        }
        pane = pane.child(shown.fold(section));
    }

    if let Some(host) = limits_of {
        let popover = cx.entity();
        pane = pane.child(crate::material::faded_hairline(cx)).child(kids!(
            crate::material::accessible_clickable(
                h_flex(),
                "context-all-limits",
                gpui::Role::Button,
                tr!("usage.all_limits"),
                cx,
            )
            .dbg("context-all-limits")
            .w_full()
            .min_h(px(crate::material::TOUCH_TARGET))
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_body(compact, cx)
            .on_click(move |_, window, cx| {
                popover.update(cx, |state, cx| state.dismiss(window, cx));
                crate::shell::open_limits(host.clone(), cx);
            }),
            div().flex_1().child(fade_text(tr!("usage.all_limits"))),
            crate::muted_icon(IconName::ChevronRight, cx)
        ));
    }

    pane.into_any_element()
}

fn native_enabled_profiles(store: &WorkspaceStore) -> Vec<(String, ProviderKind)> {
    let profiles = store.enabled_profiles();
    ProviderKind::NATIVE
        .into_iter()
        .flat_map(|kind| {
            profiles
                .iter()
                .filter(move |profile| profile.kind == kind)
                .map(|profile| (profile.id.clone(), profile.kind))
        })
        .collect()
}

fn folding_pending(
    id: impl Into<gpui::ElementId>,
    pending: bool,
    compact: bool,
    gap: f32,
) -> crate::motion::Sampled {
    folding_suffix(id, pending, px(gap), move |cx| {
        div()
            .flex_none()
            .text_secondary(compact, cx)
            .child(fade_text(tr!("permission.pending")))
            .into_any_element()
    })
}

fn folding_note(
    id: impl Into<gpui::ElementId>,
    present: bool,
    build: impl FnOnce(&mut App) -> AnyElement + 'static,
) -> crate::motion::Sampled {
    crate::motion::sampled_fold_if(id, present, move |_, cx| build(cx))
}

fn model_row_key(row: &ModelRow) -> u64 {
    crate::hash_key(&(
        &row.model,
        &row.profile_id,
        &row.acp_agent_id,
        row.provider,
        row.collaboration_id(),
    ))
}

fn folding_suffix(
    id: impl Into<gpui::ElementId>,
    present: bool,
    gap: gpui::Pixels,
    build: impl FnOnce(&mut App) -> AnyElement + 'static,
) -> crate::motion::Sampled {
    let id = id.into();
    crate::motion::Sampled::new(move |window, cx| {
        match crate::motion::shown_if(id, present, window, cx) {
            Some(shown) => shown.fold_across_gap(gap, build(cx)),
            None => gpui::Empty.into_any_element(),
        }
    })
}

fn glided_label(
    motion: crate::motion::owned::Owned,
    label: gpui::SharedString,
) -> impl IntoElement {
    crate::motion::Sampled::new(move |window, cx| {
        let key = crate::hash_key(&label);
        let glide = motion.glide_state("glide");
        let text = motion.cross_fade_part("text", label, window, cx, |label, _, _| {
            fade_text(label.clone()).into_any_element()
        });
        crate::motion::SizeGlide::new(&glide, text)
            .axes(crate::motion::GlideAxes::Width)
            .on_change(key)
            .into_any_element()
    })
}
