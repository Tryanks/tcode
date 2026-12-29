use crate::ui_prelude::*;
use std::rc::Rc;

use crate::overlay::DialogActions;
use crate::store::{StoreChange, TopicKind, WorkspaceStore};
use crate::time::humanize_ago;
use crate::widgets::choice::{Choice, ChoiceGroup};
use crate::widgets::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use agent::DualRole;
use gpui::{Role, Subscription};
use gpui_base::{PopoverState, StyledExt as _};

use tcode_core::collaboration::{
    Collaboration, CollaborationKind, CollaborationMember, ModelGuide, ModelRef, PlanTemplate,
    Templates,
};
use tcode_protocol::CommandResponse;

use crate::provider_card::profile_glyph;
use crate::provider_model_picker::{ModelOption, ModelSelected, ProviderModelPicker};

crate::tr_scope!("collaborations.");
fn model_name(store: &WorkspaceStore, model: &ModelRef) -> String {
    store
        .picker_models_for_profile(model.profile())
        .into_iter()
        .find(|row| row.id == model.model)
        .map_or_else(|| model.model.clone(), |row| row.name)
}

pub(crate) fn summary(store: &WorkspaceStore, collaboration: &Collaboration) -> String {
    let lead = model_name(store, &collaboration.lead);
    if let Some((_, executor)) = collaboration.dual_models() {
        return ts!(
            "summary_dual",
            lead = lead,
            executor = model_name(store, executor)
        );
    }
    match collaboration.members.len() {
        0 => ts!("summary_none", lead = lead),
        1 => ts!("summary_one", lead = lead),
        count => ts!("summary_many", lead = lead, count = count),
    }
}

fn model_pill(
    store: &WorkspaceStore,
    model: &ModelRef,
    lead: bool,
    compact: bool,
    cx: &App,
) -> gpui::Div {
    kids!(
        crate::material::badge_pill(lead, compact, cx)
            .pl(px(8.))
            .pr(px(10.)),
        profile_glyph(store, model.provider, model.profile_id.as_deref()),
        model_name(store, model)
    )
}

fn model_card(cx: &App) -> gpui::Div {
    v_flex()
        .w_full()
        .gap(cx.theme().tokens.spacing.sm)
        .p(px(10.))
        .rounded(crate::material::radius_card(cx))
        .border_1()
        .border_color(cx.theme().border)
}

fn guide_state(guide: Option<&ModelGuide>, now_secs: u64, compact: bool, cx: &App) -> gpui::Div {
    let line = div().flex_none().text_secondary(compact, cx);
    match guide {
        Some(guide) if !guide.text.trim().is_empty() => match guide.researched_at {
            Some(at) => line.text_color(cx.theme().success_foreground).child(t!(
                "guide.researched",
                ago = humanize_ago(now_secs.saturating_sub(at))
            )),
            None => line
                .text_color(cx.theme().success_foreground)
                .child(t!("guide.written")),
        },
        _ => line.child(t!("guide.none")),
    }
}

fn with_templates(
    store: &Entity<WorkspaceStore>,
    window: &mut Window,
    cx: &mut App,
    open: impl FnOnce(Entity<WorkspaceStore>, Templates, &mut Window, &mut App) + 'static,
) {
    use crate::WindowSpawnExt as _;
    let templates = store.update(cx, |store, cx| store.collaboration_templates(cx));
    let store = store.clone();
    window.spawn_then(cx, templates, |templates, window, cx| match templates {
        Ok(templates) => open(store, templates, window, cx),
        Err(error) => window.notify_error(error, cx),
    });
}

pub(crate) fn open_plan(
    store: &Entity<WorkspaceStore>,
    collaboration: Option<Collaboration>,
    window: &mut Window,
    cx: &mut App,
) {
    with_templates(store, window, cx, move |store, templates, window, cx| {
        PlanDialog::open(store, collaboration, templates, None, window, cx);
    });
}

pub(crate) fn open_swarm(store: &Entity<WorkspaceStore>, window: &mut Window, cx: &mut App) {
    with_templates(store, window, cx, PlanDialog::swarm);
}

pub(crate) fn swarm_row(
    compact: bool,
    cx: &App,
    open: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    kids!(
        crate::material::accessible_clickable(
            crate::material::group_row(cx),
            "collaboration-swarm",
            Role::Button,
            t!("templates.swarm"),
            cx,
        )
        .dbg("collaboration-swarm")
        .relative()
        .cursor_pointer(),
        crate::material::row_hover(px(0.), cx),
        crate::settings_rows::row_labels(
            t!("templates.swarm"),
            Some(t!("templates.swarm_hint").into()),
            Some(
                div()
                    .pl_2()
                    .child(crate::material::chip(t!("templates.section"), cx))
                    .into_any_element()
            ),
            compact,
            cx,
        ),
        crate::muted_icon(IconName::ChevronRight, cx)
    )
    .on_click(move |_, window, cx| open(window, cx))
    .into_any_element()
}

fn plan_name(plan: &PlanTemplate) -> String {
    if plan.name.trim().is_empty() {
        plan.id.clone()
    } else {
        plan.name.clone()
    }
}

type Leaving = Rc<dyn Fn(&mut App)>;

fn research(
    store: &Entity<WorkspaceStore>,
    model: ModelRef,
    lead: ModelRef,
    leaving: Option<Leaving>,
    window: &mut Window,
    cx: &mut App,
) {
    use crate::WindowSpawnExt as _;
    let request = {
        let store = store.read(cx);
        tcode_core::collaboration::research_prompt(
            &model,
            &model_name(store, &model),
            &store.provider_profile_display_name(model.profile()),
        )
    };
    let opened = store.update(cx, |store, cx| store.research_model(model, lead, cx));
    let store = store.clone();
    window.spawn_then(cx, opened, move |opened, window, cx| match opened {
        Ok(CommandResponse::SessionId(Some(thread_id))) => {
            if let Some(leaving) = &leaving {
                leaving(cx);
            }
            window.close_all_dialogs(cx);
            store.update(cx, |store, cx| {
                store.append_to_composer(thread_id.clone(), request, cx);
                store.show_thread(thread_id, cx);
            });
        }
        Ok(_) => {}
        Err(error) => window.notify_error(error.message, cx),
    });
}

pub struct CollaborationsPanel {
    store: Entity<WorkspaceStore>,
    templates: Option<Templates>,
    refreshing: bool,
    _subscriptions: Vec<Subscription>,
}

impl CollaborationsPanel {
    pub fn new(store: Entity<WorkspaceStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![cx.subscribe(&store, |_, _, change: &StoreChange, cx| {
            if matches!(change.topic, TopicKind::Settings | TopicKind::Providers) {
                cx.notify();
            }
        })];
        let mut panel = Self {
            store,
            templates: None,
            refreshing: false,
            _subscriptions: subscriptions,
        };
        panel.load_templates(window, cx);
        panel
    }

    fn load_templates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let templates = self
            .store
            .update(cx, |store, cx| store.collaboration_templates(cx));
        cx.spawn_in(window, async move |this, cx| {
            let templates = templates.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(templates) = templates {
                    this.templates = Some(templates);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn refresh_templates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        cx.notify();
        let refreshed = self
            .store
            .update(cx, |store, cx| store.refresh_collaboration_templates(cx));
        cx.spawn_in_then(window, refreshed, move |this, refreshed, window, cx| {
            this.refreshing = false;
            match refreshed {
                Ok(_) => this.load_templates(window, cx),
                Err(error) => window.notify_error(error.message, cx),
            }
            cx.notify();
        });
    }

    fn plan_menu(
        &self,
        compact: bool,
        show_swarm: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let templates = self.templates.as_ref()?;
        if !templates
            .plans
            .iter()
            .any(|plan| show_swarm || plan.id != "swarm")
        {
            return None;
        }
        let panel = cx.entity();
        Some(
            crate::material::overlay_popover("collaboration-plans", cx)
                .anchor(gpui::Anchor::TopRight)
                .trigger(
                    Button::new_dbg("collaboration-from-template")
                        .ghost_outline_compact()
                        .aria_label(t!("templates.create"))
                        .child(menu_label(t!("templates.create"), cx)),
                )
                .content(move |_, window, cx| {
                    let popover = cx.entity();
                    let rows = panel
                        .read(cx)
                        .templates
                        .iter()
                        .flat_map(|t| &t.plans)
                        .filter(|plan| show_swarm || plan.id != "swarm")
                        .enumerate()
                        .map(|(index, plan)| {
                            let label = plan_name(plan);
                            let panel = panel.clone();
                            let plan = plan.clone();
                            let popover = popover.clone();
                            crate::material::accessible_clickable(
                                crate::material::menu_item_frame(
                                    compact,
                                    crate::material::ItemFill::Hover,
                                    cx,
                                ),
                                ("collaboration-plan", index),
                                Role::MenuItem,
                                label.clone(),
                                cx,
                            )
                            .dbg(format!("collaboration-plan-{}", plan.id))
                            .w_full()
                            .text_body(compact, cx)
                            .cursor_pointer()
                            .child(label)
                            .on_click(move |_, window, cx| {
                                popover.update(cx, |state, cx| state.dismiss(window, cx));
                                let panel = panel.read(cx);
                                if let Some(templates) = panel.templates.clone() {
                                    PlanDialog::open(
                                        panel.store.clone(),
                                        None,
                                        templates,
                                        Some(plan.clone()),
                                        window,
                                        cx,
                                    );
                                }
                            })
                        });
                    v_flex()
                        .w(crate::sizing::fit_viewport(
                            300.,
                            window.viewport_size().width,
                        ))
                        .p_1()
                        .gap_0p5()
                        .children(rows)
                })
                .into_any_element(),
        )
    }

    fn plans(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let collaborations = store.settings_ref().collaborations.clone();
        let rows: Vec<AnyElement> = collaborations
            .iter()
            .map(|collaboration| {
                let name = if collaboration.name.trim().is_empty() {
                    ts!("unnamed")
                } else {
                    collaboration.name.clone()
                };
                let store = self.store.read(cx);
                let flow = kids!(
                    h_flex().w_full().flex_wrap().gap_1p5().items_center(),
                    model_pill(store, &collaboration.lead, true, compact, cx),
                    (if collaboration.members.is_empty() {
                        crate::typography::secondary(t!("members.none_short"), compact, cx)
                            .into_any_element()
                    } else {
                        crate::muted_icon(IconName::ArrowRight, cx).into_any_element()
                    }),
                    ..collaboration
                        .members
                        .iter()
                        .map(|member| { model_pill(store, &member.model, false, compact, cx) })
                );
                let opened = collaboration.clone();
                kids!(
                    crate::material::accessible_clickable(
                        v_flex()
                            .w_full()
                            .px(px(crate::material::CARD_INSET))
                            .py(px(12.))
                            .gap_sm(cx),
                        ss!("collaboration-{}", collaboration.id),
                        Role::Button,
                        SharedString::from(name.clone()),
                        cx,
                    )
                    .dbg(format!("collaboration-row-{}", collaboration.id))
                    .cursor_pointer()
                    .relative(),
                    crate::material::row_hover(px(0.), cx),
                    kids!(
                        h_flex().w_full().gap_2().items_center(),
                        div()
                            .min_w_0()
                            .text_body(compact, cx)
                            .font_medium()
                            .child(fade_text(name)),
                        if collaboration.is_dual() => crate::material::chip(t!("kind.dual"), cx)
                    ),
                    flow
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    open_plan(&this.store, Some(opened.clone()), window, cx);
                }))
                .into_any_element()
            })
            .collect();
        let body = if rows.is_empty() {
            let panel = cx.entity();
            crate::material::group(cx)
                .child(swarm_row(compact, cx, move |window, cx| {
                    let panel = panel.read(cx);
                    let templates = panel.templates.clone().unwrap_or_else(Templates::bundled);
                    PlanDialog::swarm(panel.store.clone(), templates, window, cx);
                }))
                .into_any_element()
        } else {
            crate::material::grouped(rows, cx).into_any_element()
        };
        kids!(
            v_flex().w_full(),
            kids!(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .justify_end()
                    .items_end()
                    .gap_2(),
                crate::material::group_caption(t!("section"), cx).map(|title| if compact {
                    title.w_full()
                } else {
                    title.flex_1()
                }),
                ..self
                    .plan_menu(compact, !collaborations.is_empty(), cx)
                    .map(|menu| div().pb_1().child(menu)),
                div().pb_1().child(
                    Button::new_dbg("collaboration-new")
                        .outline_sm()
                        .icon(IconName::Plus)
                        .label(t!("new"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            open_plan(&this.store, None, window, cx);
                        })),
                )
            ),
            body,
            crate::settings_rows::footnote(t!("footnote"), compact, cx)
        )
        .into_any_element()
    }

    fn guides(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let settings = store.settings_ref();
        let mut models: Vec<(ModelRef, Option<ModelRef>)> = Vec::new();
        for collaboration in settings
            .collaborations
            .iter()
            .filter(|collaboration| !collaboration.is_dual())
        {
            for member in &collaboration.members {
                if !models.iter().any(|(model, _)| model == &member.model) {
                    models.push((member.model.clone(), Some(collaboration.lead.clone())));
                }
            }
        }
        for guide in &settings.model_guides {
            if !models.iter().any(|(model, _)| model == &guide.model) {
                models.push((guide.model.clone(), None));
            }
        }
        let now_secs = store.host_now_secs(cx);
        let rows: Vec<AnyElement> = models
            .iter()
            .enumerate()
            .map(|(index, (model, lead))| {
                let store = self.store.read(cx);
                let guide = store.settings_ref().model_guide(model).cloned();
                let name = model_name(store, model);
                let has = guide
                    .as_ref()
                    .is_some_and(|guide| !guide.text.trim().is_empty());
                let research_button = lead.clone().filter(|_| !has).map(|lead| {
                    let (store, model) = (self.store.clone(), model.clone());
                    Button::new(("collaboration-guide-research", index))
                        .outline_xs()
                        .icon(Icon::empty().path("icons/sparkles.svg"))
                        .label(t!("guide.research"))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            research(&store, model.clone(), lead.clone(), None, window, cx);
                        })
                });
                let (opened, opened_lead) = (model.clone(), lead.clone());
                let entity = self.store.clone();
                kids!(
                    crate::material::accessible_clickable(
                        crate::material::group_row(cx),
                        ("collaboration-guide", index),
                        Role::Button,
                        SharedString::from(name.clone()),
                        cx,
                    )
                    .dbg(format!("collaboration-guide-{index}"))
                    .cursor_pointer()
                    .relative()
                    .gap_2(),
                    crate::material::row_hover(px(0.), cx),
                    div()
                        .flex_none()
                        .text_body(compact, cx)
                        .child(profile_glyph(
                            store,
                            model.provider,
                            model.profile_id.as_deref(),
                        )),
                    div()
                        .grow_min()
                        .text_body(compact, cx)
                        .child(fade_text(name)),
                    guide_state(guide.as_ref(), now_secs, compact, cx),
                    ..research_button,
                    Button::new(("collaboration-guide-edit", index))
                        .dbg(format!("collaboration-guide-edit-{index}"))
                        .ghost_xs()
                        .icon(IconName::Pencil)
                        .label(t!("guide.edit"))
                        .on_click({
                            let (entity, model, lead) =
                                (self.store.clone(), model.clone(), lead.clone());
                            move |_, window, cx| {
                                cx.stop_propagation();
                                GuideDialog::open(
                                    entity.clone(),
                                    model.clone(),
                                    lead.clone(),
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        })
                )
                .on_click(move |_, window, cx| {
                    GuideDialog::open(
                        entity.clone(),
                        opened.clone(),
                        opened_lead.clone(),
                        None,
                        window,
                        cx,
                    );
                })
                .into_any_element()
            })
            .collect();
        let body = if rows.is_empty() {
            crate::material::group(cx)
                .child(crate::material::empty_row(t!("guide.empty"), cx))
                .into_any_element()
        } else {
            crate::material::grouped(rows, cx).into_any_element()
        };
        kids!(
            v_flex().w_full(),
            crate::material::group_caption(t!("guide.section"), cx),
            body,
            crate::settings_rows::footnote(t!("guide.footnote"), compact, cx,)
        )
        .into_any_element()
    }

    fn templates_group(&self, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (title, detail) = match &self.templates {
            Some(templates) => (
                ts!(
                    "templates.count",
                    plans = templates.plans.len(),
                    count = templates.roles.len()
                ),
                ts!("templates.updated", date = templates.updated_at.as_str()),
            ),
            None => (ts!("templates.loading"), String::new()),
        };
        kids!(
            v_flex().w_full(),
            crate::material::group_caption(t!("templates.section"), cx),
            crate::material::group(cx).child(kids!(
                crate::settings_rows::row_frame(compact, cx),
                crate::settings_rows::row_labels(
                    title,
                    (!detail.is_empty()).then(|| detail.into()),
                    None,
                    compact,
                    cx,
                ),
                Button::new_dbg("collaboration-templates-refresh")
                    .ghost_outline_compact()
                    .label(t!("templates.refresh"))
                    .loading(self.refreshing)
                    .disabled(self.refreshing)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.refresh_templates(window, cx);
                    }))
            ),),
            crate::settings_rows::footnote(t!("templates.footnote"), compact, cx,)
        )
    }
}

impl Render for CollaborationsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let settings = self.store.read(cx).settings_ref();
        let needs_control = (!settings.control.enabled
            && settings
                .collaborations
                .iter()
                .any(|collaboration| !collaboration.is_dual()))
        .then(|| {
            crate::material::notice(crate::material::StatusTone::Warning, cx)
                .child(t!("needs_control"))
        });
        kids!(
            v_flex().w_full().gap(crate::material::section_gap(cx)),
            ..needs_control,
            self.plans(compact, cx),
            self.guides(compact, cx),
            self.templates_group(compact, cx)
        )
    }
}

struct MemberDraft {
    id: String,
    model: ModelRef,
    mandate: Entity<TextareaState>,
    suggestion: String,
    efforts: Vec<String>,
}

struct SeatDraft {
    model: Option<ModelRef>,
    effort: Option<String>,
    picker: Entity<ProviderModelPicker>,
}

fn menu_label(label: impl Into<SharedString>, cx: &App) -> gpui::Div {
    kids!(
        h_flex()
            .items_center()
            .gap_1()
            .text_secondary(false, cx)
            .fg(cx),
        label.into(),
        crate::muted_icon(IconName::ChevronDown, cx)
    )
}

struct Efforts {
    levels: Vec<(String, String)>,
    default: Option<String>,
}

fn effort_levels(store: &WorkspaceStore, model: &ModelRef) -> Option<Efforts> {
    let spec = store
        .profile_catalog(model.profile())
        .into_iter()
        .find(|spec| spec.id == model.model)?;
    spec.options.into_iter().find_map(|option| match option {
        agent::OptionDescriptor::Select {
            role: agent::OptionRole::Effort,
            options,
            default_value,
            ..
        } => Some(Efforts {
            levels: options
                .into_iter()
                .filter(|level| level.unavailable.is_none())
                .map(|level| (level.value, level.label))
                .collect(),
            default: default_value,
        }),
        _ => None,
    })
}

impl Efforts {
    fn held(&self, chosen: &[String]) -> Vec<String> {
        if chosen.is_empty() {
            self.default.iter().cloned().collect()
        } else {
            chosen.to_vec()
        }
    }
}

fn efforts_label(levels: &[(String, String)], efforts: &[String]) -> String {
    let held: Vec<usize> = levels
        .iter()
        .enumerate()
        .filter(|(_, (value, _))| efforts.contains(value))
        .map(|(index, _)| index)
        .collect();
    let label = |index: &usize| levels[*index].1.clone();
    match held.as_slice() {
        [] => ts!("members.effort_default"),
        [first, .., last] if last - first + 1 == held.len() => {
            format!("{} – {}", label(first), label(last))
        }
        held => held.iter().map(label).collect::<Vec<_>>().join(" / "),
    }
}

fn effort_popover(
    id: SharedString,
    label: SharedString,
    cx: &mut App,
    content: impl Fn(&mut Context<PopoverState>) -> gpui::Div + 'static,
) -> AnyElement {
    crate::material::overlay_popover(id.clone(), cx)
        .trigger(
            Button::new(ss!("{id}-trigger"))
                .dbg(id.to_string())
                .ghost()
                .outline_xs()
                .aria_label(label.clone())
                .child(menu_label(label, cx)),
        )
        .content(move |_, _, cx| content(cx))
        .into_any_element()
}

fn effort_row(
    row: usize,
    role: Role,
    label: &str,
    on: bool,
    cx: &App,
) -> crate::material::Clickable<gpui::Div> {
    kids!(
        crate::material::accessible_clickable(
            crate::material::menu_item_frame(false, crate::material::ItemFill::Hover, cx),
            ("collaboration-effort-row", row),
            role,
            label.to_owned(),
            cx,
        )
        .dbg(format!("collaboration-effort-row-{row}"))
        .aria_selected(on)
        .w_full()
        .items_center()
        .text_body(false, cx)
        .cursor_pointer(),
        div().grow_min().child(label.to_owned()),
        if on => Icon::new(IconName::Check)
    )
}

fn model_ref(option: &ModelOption) -> ModelRef {
    ModelRef {
        provider: option.provider,
        profile_id: option.profile_id.clone(),
        model: option.id.clone(),
    }
}

fn taken(members: &[MemberDraft]) -> Vec<(agent::ProviderKind, String, Option<String>)> {
    members
        .iter()
        .map(|member| {
            let model = &member.model;
            (
                model.provider,
                model.model.clone(),
                model.profile_id.clone(),
            )
        })
        .collect()
}

pub(crate) struct PlanDialog {
    store: Entity<WorkspaceStore>,
    id: String,
    existing: bool,
    favorite: bool,
    name: Entity<InputState>,
    kind: CollaborationKind,
    lead: SeatDraft,
    executor: SeatDraft,
    executor_id: String,
    lead_mandate: Entity<TextareaState>,
    members: Vec<MemberDraft>,
    templates: Templates,
    member_picker: Entity<ProviderModelPicker>,
    suggestions: Vec<String>,
    _subscriptions: Vec<Subscription>,
}

impl PlanDialog {
    fn swarm(
        store: Entity<WorkspaceStore>,
        templates: Templates,
        window: &mut Window,
        cx: &mut App,
    ) {
        let swarm = |plan: &PlanTemplate| plan.id == "swarm";
        let plan = templates
            .plans
            .iter()
            .find(|plan| swarm(plan))
            .cloned()
            .or_else(|| Templates::bundled().plans.into_iter().find(swarm));
        Self::open(store, None, templates, plan, window, cx);
    }

    fn open(
        store: Entity<WorkspaceStore>,
        collaboration: Option<Collaboration>,
        templates: Templates,
        plan: Option<PlanTemplate>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let existing = collaboration.is_some();
        let dialog = cx.new(|cx| {
            let name = cx.new(|cx| {
                InputState::new(window, cx).default_value(
                    collaboration
                        .as_ref()
                        .map(|collaboration| collaboration.name.clone())
                        .or_else(|| plan.as_ref().map(plan_name))
                        .unwrap_or_default(),
                )
            });
            let (team, dual) = match collaboration.as_ref() {
                Some(collaboration) if collaboration.is_dual() => (None, Some(collaboration)),
                team => (team, None),
            };
            let lead_mandate = team
                .map(|team| team.lead_mandate.clone())
                .or_else(|| plan.as_ref().map(|plan| plan.lead.clone()))
                .unwrap_or_default();
            let lead_mandate = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 8)
                    .default_value(lead_mandate)
            });
            let executing = dual.and_then(|collaboration| collaboration.members.first());
            let mut seat = |role: DualRole, model: Option<ModelRef>| {
                let (popover, trigger, unchosen) = match role {
                    DualRole::Lead => (
                        "collaboration-lead-popover",
                        "collaboration-lead-pick",
                        t!("lead.pick"),
                    ),
                    DualRole::Executor => (
                        "collaboration-executor-popover",
                        "collaboration-executor-pick",
                        t!("dual.executor_pick"),
                    ),
                };
                let selected = model.as_ref().map(|model| {
                    (
                        model.provider,
                        model.model.clone(),
                        model.profile_id.clone(),
                    )
                });
                SeatDraft {
                    model,
                    effort: dual
                        .and_then(|collaboration| collaboration.dual_effort(role))
                        .map(str::to_owned),
                    picker: cx.new(|cx| {
                        ProviderModelPicker::selection(
                            store.clone(),
                            popover,
                            trigger,
                            selected,
                            cx,
                        )
                        .unchosen(unchosen)
                    }),
                }
            };
            let lead = seat(
                DualRole::Lead,
                collaboration
                    .as_ref()
                    .map(|collaboration| collaboration.lead.clone()),
            );
            let executor = seat(
                DualRole::Executor,
                executing.map(|executor| executor.model.clone()),
            );
            let member_picker = cx.new(|cx| {
                ProviderModelPicker::adding(
                    store.clone(),
                    "collaboration-member-popover",
                    "collaboration-member-add",
                    t!("members.add"),
                    cx,
                )
                .startable()
            });
            let subscriptions = vec![
                cx.subscribe(
                    &lead.picker,
                    |dialog: &mut PlanDialog, _, picked: &ModelSelected, cx| {
                        dialog.choose(DualRole::Lead, model_ref(&picked.0), cx);
                    },
                ),
                cx.subscribe(
                    &executor.picker,
                    |dialog: &mut PlanDialog, _, picked: &ModelSelected, cx| {
                        dialog.choose(DualRole::Executor, model_ref(&picked.0), cx);
                    },
                ),
                cx.subscribe_in(
                    &member_picker,
                    window,
                    |dialog: &mut PlanDialog, _, picked: &ModelSelected, window, cx| {
                        let model = model_ref(&picked.0);
                        if dialog.members.iter().any(|member| member.model == model) {
                            return;
                        }
                        let efforts = effort_levels(dialog.store.read(cx), &model)
                            .and_then(|efforts| efforts.default)
                            .into_iter()
                            .collect();
                        dialog.members.push(MemberDraft {
                            id: uuid::Uuid::new_v4().to_string(),
                            model,
                            mandate: cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 8)),
                            suggestion: String::new(),
                            efforts,
                        });
                        dialog.members_changed(window, cx);
                    },
                ),
                cx.subscribe(&store, |_, _, change: &StoreChange, cx| {
                    if matches!(change.topic, TopicKind::Settings | TopicKind::Providers) {
                        cx.notify();
                    }
                }),
            ];
            let members: Vec<MemberDraft> = team
                .into_iter()
                .flat_map(|collaboration| &collaboration.members)
                .map(|member| MemberDraft {
                    id: member.id.clone(),
                    model: member.model.clone(),
                    mandate: cx.new(|cx| {
                        TextareaState::new(window, cx)
                            .auto_grow(2, 8)
                            .default_value(member.mandate.clone())
                    }),
                    suggestion: String::new(),
                    efforts: member.efforts.clone(),
                })
                .collect();
            member_picker.update(cx, |picker, cx| picker.set_taken(taken(&members), cx));
            PlanDialog {
                kind: if dual.is_some() {
                    CollaborationKind::Dual
                } else {
                    CollaborationKind::Team
                },
                executor_id: executing.map_or_else(
                    || uuid::Uuid::new_v4().to_string(),
                    |executor| executor.id.clone(),
                ),
                lead,
                executor,
                store,
                id: collaboration.as_ref().map_or_else(
                    || uuid::Uuid::new_v4().to_string(),
                    |collaboration| collaboration.id.clone(),
                ),
                existing,
                favorite: collaboration
                    .as_ref()
                    .is_some_and(|collaboration| collaboration.favorite),
                name,
                lead_mandate,
                members,
                templates,
                member_picker,
                suggestions: plan
                    .into_iter()
                    .flat_map(|plan| plan.members)
                    .map(|member| member.mandate)
                    .collect(),
                _subscriptions: subscriptions,
            }
        });
        window.open_entity_dialog(cx, dialog, move |builder, dialog, _, cx| {
            builder
                .title(if existing {
                    ts!("dialog.edit")
                } else {
                    ts!("dialog.new")
                })
                .wide()
                .footer(Self::footer(&dialog, cx))
        });
    }

    fn seat(&self, role: DualRole) -> &SeatDraft {
        match role {
            DualRole::Lead => &self.lead,
            DualRole::Executor => &self.executor,
        }
    }

    fn seat_mut(&mut self, role: DualRole) -> &mut SeatDraft {
        match role {
            DualRole::Lead => &mut self.lead,
            DualRole::Executor => &mut self.executor,
        }
    }

    fn choose(&mut self, role: DualRole, model: ModelRef, cx: &mut Context<Self>) {
        let efforts = effort_levels(self.store.read(cx), &model);
        let seat = self.seat_mut(role);
        seat.effort = seat.effort.take().filter(|held| {
            efforts.is_some_and(|efforts| efforts.levels.iter().any(|(level, _)| level == held))
        });
        seat.model = Some(model);
        cx.notify();
    }

    fn ready(&self) -> bool {
        self.lead.model.is_some()
            && (self.kind == CollaborationKind::Team || self.executor.model.is_some())
    }

    fn members_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.members.len();
        for (index, member) in self.members.iter_mut().enumerate() {
            let suggestion = if count == 1 {
                self.suggestions.join("\n")
            } else {
                self.suggestions.get(index).cloned().unwrap_or_default()
            };
            if suggestion != member.suggestion
                && member.mandate.read(cx).value() == member.suggestion
            {
                member.mandate.update(cx, |input, cx| {
                    input.set_value(suggestion.clone(), window, cx)
                });
                member.suggestion = suggestion;
            }
        }
        let taken = taken(&self.members);
        self.member_picker
            .update(cx, |picker, cx| picker.set_taken(taken, cx));
        cx.notify();
    }

    fn footer(dialog: &Entity<Self>, cx: &App) -> impl IntoElement {
        let (existing, ready) = {
            let dialog = dialog.read(cx);
            (dialog.existing, dialog.ready())
        };
        let (removing, saving) = (dialog.clone(), dialog.clone());
        DialogActions::new()
            .leading(existing.then(|| {
                Button::new_dbg("collaboration-remove")
                    .ghost()
                    .danger()
                    .label(t!("remove"))
                    .on_click(move |_, window, cx| {
                        removing.update(cx, |dialog, cx| {
                            let id = dialog.id.clone();
                            dialog.store.update(cx, |store, _| {
                                store.patch_settings(
                                    tcode_protocol::SettingsPatch::RemoveCollaboration { id },
                                )
                            });
                        });
                        window.close_dialog(cx);
                    })
            }))
            .cancel("collaboration-cancel", tr!("sidebar.cancel"))
            .child(
                Button::new_dbg("collaboration-save")
                    .primary()
                    .disabled(!ready)
                    .label(t_if!(existing, "dialog.save", "dialog.create"))
                    .on_click(move |_, window, cx| {
                        saving.update(cx, |dialog, cx| dialog.save(cx));
                        window.close_dialog(cx);
                    }),
            )
    }

    fn save(&self, cx: &mut Context<Self>) {
        let Some(lead) = self.lead.model.clone() else {
            return;
        };
        let name = self.name.read(cx).value().trim().to_owned();
        let (lead_effort, lead_mandate, members) = match self.kind {
            CollaborationKind::Team => (
                None,
                self.lead_mandate.read(cx).value().trim().to_owned(),
                self.members
                    .iter()
                    .map(|member| CollaborationMember {
                        id: member.id.clone(),
                        model: member.model.clone(),
                        mandate: member.mandate.read(cx).value().trim().to_owned(),
                        efforts: match effort_levels(self.store.read(cx), &member.model) {
                            Some(efforts) => efforts.held(&member.efforts),
                            None => member.efforts.clone(),
                        },
                    })
                    .collect(),
            ),
            CollaborationKind::Dual => (
                self.lead.effort.clone(),
                String::new(),
                self.executor
                    .model
                    .iter()
                    .map(|model| CollaborationMember {
                        id: self.executor_id.clone(),
                        model: model.clone(),
                        mandate: String::new(),
                        efforts: self.executor.effort.iter().cloned().collect(),
                    })
                    .collect(),
            ),
        };
        let collaboration = Collaboration {
            id: self.id.clone(),
            name: if name.is_empty() {
                ts!("new_name")
            } else {
                name
            },
            kind: Some(self.kind),
            lead,
            lead_effort,
            lead_mandate,
            members,
            favorite: self.favorite,
        };
        self.store.update(cx, |store, _| {
            store.patch_settings(tcode_protocol::SettingsPatch::SaveCollaboration(
                collaboration,
            ))
        });
    }

    fn caption(
        &self,
        title: impl Into<SharedString>,
        hint: impl Into<SharedString>,
        cx: &App,
    ) -> gpui::Div {
        kids!(
            v_flex().grow_min().gap_0p5(),
            div().text_body(false, cx).font_medium().child(title.into()),
            crate::typography::secondary(hint.into(), false, cx)
        )
    }

    fn effort_menu(&self, index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let member = self.members.get(index)?;
        let efforts = Rc::new(effort_levels(self.store.read(cx), &member.model)?);
        if efforts.levels.is_empty() {
            return None;
        }
        let dialog = cx.entity();
        let label = t!(
            "members.effort",
            levels = efforts_label(&efforts.levels, &efforts.held(&member.efforts))
        );
        Some(effort_popover(
            ss!("collaboration-effort-{index}"),
            label.into(),
            cx,
            move |cx| {
                let popover = cx.entity();
                let held: Vec<String> = dialog
                    .read(cx)
                    .members
                    .get(index)
                    .map(|member| efforts.held(&member.efforts))
                    .unwrap_or_default();
                let rows: Vec<AnyElement> = efforts
                    .levels
                    .iter()
                    .enumerate()
                    .map(|(row, (value, label))| {
                        let on = held.contains(value);
                        let (dialog, popover) = (dialog.clone(), popover.clone());
                        let (efforts, value) = (efforts.clone(), value.clone());
                        let held = held.clone();
                        effort_row(row, Role::MenuItemCheckBox, label, on, cx)
                            .on_click(move |_, _, cx| {
                                dialog.update(cx, |dialog, cx| {
                                    let chosen: Vec<String> = efforts
                                        .levels
                                        .iter()
                                        .map(|(level, _)| level)
                                        .filter(|level| held.contains(level) != (**level == value))
                                        .cloned()
                                        .collect();
                                    if let Some(member) = dialog.members.get_mut(index)
                                        && !chosen.is_empty()
                                    {
                                        member.efforts = chosen;
                                    }
                                    cx.notify();
                                });
                                popover.update(cx, |_, cx| cx.notify());
                            })
                            .into_any_element()
                    })
                    .collect();
                kids!(
                    v_flex().w(px(240.)).p_1().gap_0p5(),
                    ..rows,
                    div()
                        .px_2()
                        .py_1p5()
                        .text_caption(cx)
                        .child(t!("members.effort_hint"))
                )
            },
        ))
    }

    fn seat_effort_menu(&self, role: DualRole, cx: &mut Context<Self>) -> Option<AnyElement> {
        let seat = self.seat(role);
        let levels = effort_levels(self.store.read(cx), seat.model.as_ref()?)?.levels;
        if levels.is_empty() {
            return None;
        }
        let dialog = cx.entity();
        let label = t!(
            "members.effort",
            levels = efforts_label(&levels, seat.effort.as_slice())
        );
        Some(effort_popover(
            match role {
                DualRole::Lead => "collaboration-effort-lead",
                DualRole::Executor => "collaboration-effort-executor",
            }
            .into(),
            label.into(),
            cx,
            move |cx| {
                let popover = cx.entity();
                let chosen = dialog.read(cx).seat(role).effort.clone();
                let rows = std::iter::once((None, ts!("dual.effort_default")))
                    .chain(
                        levels
                            .iter()
                            .map(|(value, label)| (Some(value.clone()), label.clone())),
                    )
                    .enumerate()
                    .map(|(row, (value, label))| {
                        let (dialog, popover) = (dialog.clone(), popover.clone());
                        effort_row(row, Role::MenuItemRadio, &label, chosen == value, cx).on_click(
                            move |_, window, cx| {
                                dialog.update(cx, |dialog, cx| {
                                    dialog.seat_mut(role).effort.clone_from(&value);
                                    cx.notify();
                                });
                                popover.update(cx, |state, cx| state.dismiss(window, cx));
                            },
                        )
                    });
                v_flex().w(px(240.)).p_1().gap_0p5().children(rows)
            },
        ))
    }

    fn seat_card(&self, role: DualRole, cx: &mut Context<Self>) -> AnyElement {
        let (id, title, description) = match role {
            DualRole::Lead => (
                "collaboration-seat-lead",
                t!("lead.title"),
                t!("dual.lead_description"),
            ),
            DualRole::Executor => (
                "collaboration-seat-executor",
                t!("dual.executor_title"),
                t!("dual.executor_description"),
            ),
        };
        kids!(
            model_card(cx).dbg(id),
            self.caption(title, description, cx),
            kids!(
                h_flex().w_full().flex_wrap().gap_2().items_center(),
                self.seat(role).picker.clone(),
                ..self.seat_effort_menu(role, cx)
            )
        )
        .into_any_element()
    }

    fn kind_choice(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let choice = |id: &'static str, kind, label, cx: &mut Context<Self>| {
            let dialog = cx.entity();
            Choice::new(id, label)
                .selected(self.kind == kind)
                .on_select(move |_, cx| {
                    dialog.update(cx, |dialog, cx| {
                        dialog.kind = kind;
                        cx.notify();
                    });
                })
        };
        let choices = [
            choice(
                "collaboration-kind-team",
                CollaborationKind::Team,
                t!("kind.team"),
                cx,
            ),
            choice(
                "collaboration-kind-dual",
                CollaborationKind::Dual,
                t!("kind.dual"),
                cx,
            ),
        ];
        kids!(
            v_flex().w_full().gap(cx.theme().tokens.spacing.xs),
            div()
                .text_body(false, cx)
                .font_medium()
                .child(t!("kind.label")),
            h_flex().child(
                ChoiceGroup::new("collaboration-kind")
                    .compact(compact)
                    .aria_label(t!("kind.label"))
                    .choices(choices)
            ),
            crate::typography::secondary(
                t_if!(
                    self.kind == CollaborationKind::Dual,
                    "kind.dual_hint",
                    "kind.team_hint"
                ),
                false,
                cx,
            )
        )
        .into_any_element()
    }

    fn template_menu(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let dialog = cx.entity();
        let roles = self.templates.roles.clone();
        let id = ss!("collaboration-template-{index}");
        crate::material::overlay_popover(id.clone(), cx)
            .anchor(gpui::Anchor::TopRight)
            .trigger(
                Button::new(ss!("{id}-trigger"))
                    .ghost()
                    .outline_xs()
                    .aria_label(t!("members.template"))
                    .child(menu_label(t!("members.template"), cx)),
            )
            .content(move |_, _, cx| {
                let popover = cx.entity();
                let row = |row: usize, label: String, muted: bool, text: String| {
                    let (dialog, popover) = (dialog.clone(), popover.clone());
                    crate::material::accessible_clickable(
                        crate::material::menu_item_frame(
                            false,
                            crate::material::ItemFill::Hover,
                            cx,
                        ),
                        ("collaboration-template-row", row),
                        Role::MenuItem,
                        label.clone(),
                        cx,
                    )
                    .w_full()
                    .text_body(false, cx)
                    .when(muted, |row| row.muted_fg(cx))
                    .cursor_pointer()
                    .child(label)
                    .on_click(move |_, window, cx| {
                        dialog.update(cx, |dialog, cx| {
                            if let Some(member) = dialog.members.get(index) {
                                let text = text.clone();
                                member
                                    .mandate
                                    .update(cx, |input, cx| input.set_value(text, window, cx));
                            }
                        });
                        popover.update(cx, |state, cx| state.dismiss(window, cx));
                    })
                    .into_any_element()
                };
                let mut rows: Vec<AnyElement> = roles
                    .iter()
                    .enumerate()
                    .map(|(n, role)| row(n, role.name.clone(), false, role.mandate.clone()))
                    .collect();
                rows.push(row(
                    roles.len(),
                    ts!("members.template_none"),
                    true,
                    String::new(),
                ));
                v_flex().w(px(220.)).p_1().gap_0p5().children(rows)
            })
            .into_any_element()
    }

    fn team_lead(&self, cx: &mut Context<Self>) -> AnyElement {
        kids!(
            v_flex().w_full().gap(cx.theme().tokens.spacing.sm),
            self.caption(t!("lead.title"), t!("lead.description"), cx),
            h_flex().child(self.lead.picker.clone()),
            div()
                .text_body(false, cx)
                .font_medium()
                .child(t!("lead.instructions")),
            Textarea::new(&self.lead_mandate).placeholder(t!("lead.mandate_placeholder"))
        )
        .into_any_element()
    }

    fn team_members(&self, cx: &mut Context<Self>) -> AnyElement {
        let spacing = cx.theme().tokens.spacing;
        let now_secs = self.store.read(cx).host_now_secs(cx);
        let cards: Vec<AnyElement> = self
            .members
            .iter()
            .enumerate()
            .map(|(index, member)| {
                let store = self.store.read(cx);
                let guide = store.settings_ref().model_guide(&member.model).cloned();
                let (entity, model, lead) = (
                    self.store.clone(),
                    member.model.clone(),
                    self.lead.model.clone(),
                );
                let saving: Leaving = {
                    let dialog = cx.entity();
                    Rc::new(move |cx: &mut App| dialog.update(cx, |dialog, cx| dialog.save(cx)))
                };
                kids!(
                    model_card(cx).dbg(format!("collaboration-member-{index}")),
                    kids!(
                        kids!(
                            h_flex().w_full().gap_2().items_center(),
                            model_pill(store, &member.model, false, false, cx),
                            ..self.effort_menu(index, cx)
                        )
                        .spacer(),
                        self.template_menu(index, cx),
                        Button::new(("collaboration-member-remove", index))
                            .dbg(format!("collaboration-member-remove-{index}"))
                            .ghost_xs()
                            .icon(IconName::Close)
                            .tooltip(t!("members.remove"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if index < this.members.len() {
                                    this.members.remove(index);
                                }
                                this.members_changed(window, cx);
                            }))
                    ),
                    Textarea::new(&member.mandate).placeholder(t!("members.mandate_placeholder")),
                    kids!(
                        h_flex().w_full().gap_2().items_center(),
                        div()
                            .flex_none()
                            .text_secondary(false, cx)
                            .child(t!("guide.label")),
                        guide_state(guide.as_ref(), now_secs, false, cx)
                    )
                    .spacer()
                    .child(
                        Button::new(("collaboration-member-guide", index))
                            .ghost_xs()
                            .icon(IconName::Pencil)
                            .label(t!("guide.edit"))
                            .on_click(move |_, window, cx| {
                                GuideDialog::open(
                                    entity.clone(),
                                    model.clone(),
                                    lead.clone(),
                                    Some(saving.clone()),
                                    window,
                                    cx,
                                );
                            }),
                    )
                )
                .into_any_element()
            })
            .collect();
        let none = cards.is_empty().then(|| {
            v_flex()
                .w_full()
                .gap(spacing.sm)
                .p(px(10.))
                .rounded(crate::material::radius_card(cx))
                .border_1()
                .border_dashed()
                .border_color(cx.theme().border)
                .text_secondary(false, cx)
                .child(t_if!(
                    self.suggestions.is_empty(),
                    "members.none",
                    "members.suggestions"
                ))
                .children(self.suggestions.iter().cloned())
        });
        kids!(
            v_flex().w_full().gap(spacing.sm),
            kids!(
                h_flex().w_full().gap_2().items_end(),
                self.caption(t!("members.title"), t!("members.description"), cx),
                self.member_picker.clone()
            ),
            ..cards,
            ..none
        )
        .into_any_element()
    }
}

impl Render for PlanDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let spacing = cx.theme().tokens.spacing;

        let name = kids!(
            v_flex().w_full().gap(spacing.xs),
            div()
                .text_body(false, cx)
                .font_medium()
                .child(t!("dialog.name")),
            Input::new(&self.name).placeholder(t!("name_placeholder"))
        );

        let kind = self
            .store
            .read(cx)
            .host_takes(tcode_protocol::BuildVersion::takes_dual)
            .then(|| self.kind_choice(crate::window_seam::window_is_compact(window, cx), cx));
        let models = match self.kind {
            CollaborationKind::Team => vec![self.team_lead(cx), self.team_members(cx)],
            CollaborationKind::Dual => vec![
                kids!(
                    v_flex().w_full().gap(spacing.sm),
                    self.seat_card(DualRole::Lead, cx),
                    self.seat_card(DualRole::Executor, cx)
                )
                .into_any_element(),
            ],
        };

        div()
            .id_dbg("collaboration-dialog-body")
            .size_full()
            .overflow_y_scroll_area()
            .child(kids!(
                v_flex().w_full().gap(spacing.lg),
                name,
                ..kind,
                ..models
            ))
    }
}

pub(crate) struct GuideDialog {
    store: Entity<WorkspaceStore>,
    model: ModelRef,
    lead: Option<ModelRef>,
    leaving: Option<Leaving>,
    text: Entity<TextareaState>,
    written: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl GuideDialog {
    fn open(
        store: Entity<WorkspaceStore>,
        model: ModelRef,
        lead: Option<ModelRef>,
        leaving: Option<Leaving>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let title = ts!("guide.dialog", model = model_name(store.read(cx), &model));
        let dialog = cx.new(|cx| {
            let stored = store
                .read(cx)
                .settings_ref()
                .model_guide(&model)
                .map(|guide| guide.text.clone())
                .unwrap_or_default();
            let text = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(6, 16)
                    .default_value(stored)
            });
            let subscriptions = vec![
                cx.subscribe(&text, |this: &mut GuideDialog, input, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        let value = input.read(cx).value().to_string();
                        this.commit(value, cx);
                    }
                }),
                cx.subscribe_in(
                    &store,
                    window,
                    |this: &mut GuideDialog, _, change: &StoreChange, window, cx| {
                        if change.topic == TopicKind::Settings {
                            this.follow(window, cx);
                            cx.notify();
                        }
                    },
                ),
            ];
            GuideDialog {
                store,
                model,
                lead,
                leaving,
                text,
                written: None,
                _subscriptions: subscriptions,
            }
        });
        window.open_entity_dialog(cx, dialog, move |builder, dialog, _, cx| {
            builder
                .title(title.clone())
                .wide()
                .footer(Self::footer(&dialog, cx))
        });
    }

    fn stored(&self, cx: &App) -> Option<ModelGuide> {
        self.store
            .read(cx)
            .settings_ref()
            .model_guide(&self.model)
            .cloned()
    }

    fn commit(&mut self, value: String, cx: &mut Context<Self>) {
        let stored = self.stored(cx);
        let held = stored
            .as_ref()
            .map(|guide| guide.text.clone())
            .unwrap_or_default();
        if self.written.as_ref().unwrap_or(&held) == &value {
            return;
        }
        self.written = Some(value.clone());
        let guide = ModelGuide {
            model: self.model.clone(),
            text: value,
            thread_id: stored.as_ref().and_then(|guide| guide.thread_id.clone()),
            researched_at: stored.as_ref().and_then(|guide| guide.researched_at),
        };
        self.store.update(cx, |store, _| {
            store.patch_settings(tcode_protocol::SettingsPatch::ModelGuide(guide))
        });
    }

    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let held = self.stored(cx).map(|guide| guide.text).unwrap_or_default();
        let input = self.text.read(cx);
        if input.value() == held || gpui::Focusable::focus_handle(input, cx).is_focused(window) {
            return;
        }
        self.written = Some(held.clone());
        self.text
            .update(cx, |input, cx| input.set_value(held, window, cx));
    }

    fn footer(dialog: &Entity<Self>, cx: &App) -> impl IntoElement {
        let this = dialog.read(cx);
        let store = this.store.read(cx);
        let guide = store.settings_ref().model_guide(&this.model).cloned();
        let has = guide
            .as_ref()
            .is_some_and(|guide| !guide.text.trim().is_empty());
        let research_button = this.lead.clone().map(|lead| {
            let (entity, model) = (this.store.clone(), this.model.clone());
            let leaving = this.leaving.clone();
            let on = model_name(store, &lead);
            kids!(
                h_flex().gap_2().items_center(),
                Button::new_dbg("collaboration-guide-research")
                    .outline()
                    .icon(Icon::empty().path("icons/sparkles.svg"))
                    .label(t_if!(has, "guide.research_again", "guide.research"))
                    .on_click(move |_, window, cx| {
                        research(
                            &entity,
                            model.clone(),
                            lead.clone(),
                            leaving.clone(),
                            window,
                            cx,
                        );
                    }),
                crate::typography::secondary(t!("guide.on_lead", model = on), false, cx,)
            )
        });
        DialogActions::new().leading(research_button).child(
            Button::new("collaboration-guide-done")
                .primary()
                .label(t!("guide.done"))
                .on_click(|_, window, cx| window.close_dialog(cx)),
        )
    }
}

impl Render for GuideDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let guide = self.stored(cx);
        let now_secs = self.store.read(cx).host_now_secs(cx);
        let thread = guide.as_ref().and_then(|guide| guide.thread_id.clone());
        let store = self.store.clone();
        let thread_link = thread.map(|thread_id| {
            Button::new("collaboration-guide-thread")
                .ghost_xs()
                .label(t!("guide.open_thread"))
                .on_click(move |_, window, cx| {
                    window.close_all_dialogs(cx);
                    crate::shell::open_thread(&store, thread_id.clone(), window, cx);
                })
        });
        kids!(
            v_flex().w_full().gap_sm(cx),
            crate::typography::secondary(t!("guide.hint"), false, cx),
            Textarea::new(&self.text).placeholder(t!("guide.placeholder")),
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(guide_state(guide.as_ref(), now_secs, false, cx))
                .spacer()
                .children(thread_link)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_client::{ScriptedHost, add_root_view};
    use crate::test_frames::{click, draw_settled, resize, resize_desktop};
    use agent::{ModelSpec, OptionDescriptor, OptionRole, ProviderKind, SelectOption};
    use gpui::TestAppContext;
    use tcode_protocol::{
        Command, ProvidersStatus, Query, QueryResponse, ServerEvent, SettingsPatch, Topic,
    };

    fn host_with_models(cx: &mut TestAppContext) -> ScriptedHost {
        let host = ScriptedHost::local(cx);
        let model = |id: &str| ModelSpec {
            id: id.into(),
            display_name: id.into(),
            is_default: false,
            options: vec![OptionDescriptor::Select {
                id: "effort".into(),
                label: "Effort".into(),
                options: ["low", "high"]
                    .map(|level| SelectOption::new(level, level))
                    .to_vec(),
                default_value: Some("low".into()),
                role: OptionRole::Effort,
                apply: Default::default(),
                recommended: None,
                permissive: None,
                minimum: None,
            }],
            hears: false,
        };
        host.push(
            Topic::Providers,
            ServerEvent::ProvidersReplaced(Box::new(ProvidersStatus {
                model_catalogs: [(
                    ProviderKind::ClaudeCode,
                    vec![model("strong"), model("fast")],
                )]
                .into(),
                ..Default::default()
            })),
        );
        host
    }

    fn saved_collaborations(host: &ScriptedHost) -> Vec<Collaboration> {
        host.commands()
            .into_iter()
            .filter_map(|(_, command)| match command {
                Command::PatchSettings {
                    patch: SettingsPatch::SaveCollaboration(saved),
                } => Some(saved),
                _ => None,
            })
            .collect()
    }

    #[gpui::test]
    fn team_templates_are_opt_in_and_suggest_assignments_for_the_chosen_models(
        cx: &mut TestAppContext,
    ) {
        let host = host_with_models(cx);
        cx.run_until_parked();
        let store = host.store.clone();
        let (_panel, cx) = add_root_view(cx, move |window, cx| {
            cx.new(|cx| CollaborationsPanel::new(store, window, cx))
        });
        cx.update(|_, cx| cx.set_reduce_motion(true));
        resize(cx, 1200., 1200.);
        click(cx, "collaboration-new");
        let mut templates = Templates::bundled();
        templates.plans.push(PlanTemplate {
            id: "docs".into(),
            name: "Documentation review".into(),
            lead: "Check the docs.".into(),
            members: Vec::new(),
        });
        for (id, query) in host.queries() {
            if matches!(query, Query::CollaborationTemplates) {
                host.reply_query(
                    id,
                    Ok(QueryResponse::CollaborationTemplates(templates.clone())),
                );
            }
        }
        draw_settled(cx);
        click(cx, "collaboration-lead-pick");
        click(cx, "settings-model-option-0");
        click(cx, "collaboration-save");

        let [blank]: [Collaboration; 1] = saved_collaborations(&host)
            .try_into()
            .expect("saved a blank team");
        assert!(blank.lead_mandate.is_empty());
        assert!(blank.members.is_empty());

        click(cx, "collaboration-from-template");
        click(cx, "collaboration-plan-docs");
        click(cx, "collaboration-lead-pick");
        click(cx, "settings-model-option-0");
        click(cx, "collaboration-save");
        let [docs]: [Collaboration; 1] = saved_collaborations(&host)
            .try_into()
            .expect("saved a team from a repository template");
        assert_eq!(docs.name, "Documentation review");

        let plan = templates.plans.iter().find(|p| p.id == "swarm").unwrap();
        for count in [1, 2] {
            if count == 1 {
                click(cx, "collaboration-swarm");
            } else {
                assert!(cx.debug_bounds("collaboration-swarm").is_none());
                click(cx, "collaboration-from-template");
                click(cx, "collaboration-plan-swarm");
            }
            click(cx, "collaboration-lead-pick");
            click(cx, "settings-model-option-0");
            click(cx, "collaboration-member-add");
            for _ in 0..count {
                click(cx, "settings-model-option-0");
            }
            click(cx, "collaboration-member-add");
            click(cx, "collaboration-save");
            let saved = saved_collaborations(&host);
            assert_eq!(saved.len(), 1, "save with {count} collaborators");
            let team = &saved[0];
            assert_eq!(team.name, "Swarm");
            assert_eq!(team.lead_mandate, plan.lead);
            assert_eq!(team.members.len(), count);
            if count == 1 {
                assert_eq!(
                    team.members[0].mandate,
                    format!("{}\n{}", plan.members[0].mandate, plan.members[1].mandate)
                );
                host.seed_settings(tcode_core::settings::Settings {
                    collaborations: saved,
                    ..Default::default()
                });
                draw_settled(cx);
            } else {
                assert_eq!(team.members[0].mandate, plan.members[0].mandate);
                assert_eq!(team.members[1].mandate, plan.members[1].mandate);
            }
        }
    }

    #[gpui::test]
    fn a_scheme_made_dual_keeps_both_kinds_while_open_and_saves_two_models(
        cx: &mut TestAppContext,
    ) {
        let host = host_with_models(cx);
        let scheme = |value| serde_json::from_value::<Collaboration>(value).unwrap();
        let team = scheme(serde_json::json!({
            "id": "scheme", "name": "Scheme",
            "lead": {"provider": "claude_code", "model": "strong"},
            "lead_mandate": "Decide.",
            "members": [{"id": "m1", "provider": "claude_code", "model": "strong"}],
        }));
        host.seed_settings(tcode_core::settings::Settings {
            collaborations: vec![team],
            ..Default::default()
        });
        cx.run_until_parked();

        let store = host.store.clone();
        let (_panel, cx) = add_root_view(cx, move |window, cx| {
            cx.new(|cx| CollaborationsPanel::new(store, window, cx))
        });
        cx.update(|_, cx| cx.set_reduce_motion(true));
        resize_desktop(cx);
        click(cx, "collaboration-row-scheme");
        for (id, query) in host.queries() {
            if matches!(query, Query::CollaborationTemplates) {
                host.reply_query(
                    id,
                    Ok(QueryResponse::CollaborationTemplates(Templates::bundled())),
                );
            }
        }
        draw_settled(cx);

        click(cx, "collaboration-kind-dual");
        click(cx, "collaboration-executor-pick");
        click(cx, "settings-model-option-1");
        click(cx, "collaboration-effort-executor");
        click(cx, "collaboration-effort-row-1");
        click(cx, "collaboration-effort-executor");
        click(cx, "collaboration-effort-row-2");
        click(cx, "collaboration-kind-team");
        assert!(cx.debug_bounds("collaboration-member-0").is_some());
        click(cx, "collaboration-kind-dual");
        click(cx, "collaboration-save");

        let saved = saved_collaborations(&host);
        let executor = saved[0].members[0].id.clone();
        assert_eq!(
            saved,
            [scheme(serde_json::json!({
                "id": "scheme", "name": "Scheme", "kind": "dual",
                "lead": {"provider": "claude_code", "model": "strong"},
                "members": [{
                    "id": executor,
                    "provider": "claude_code", "model": "fast", "efforts": ["high"],
                }],
            }))]
        );
    }
}
