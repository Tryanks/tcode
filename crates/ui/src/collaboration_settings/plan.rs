use super::*;
use std::collections::{HashMap, HashSet};

use agent::{DualRole, InstructionChannel};
use gpui::EventEmitter;
use gpui_base::PopoverState;
use tcode_core::collaboration::{CollaborationMember, PlanTemplate};

use crate::provider_model_picker::{ModelOption, ModelSelected, ProviderModelPicker};
use crate::widgets::input::Input;
use crate::widgets::{Chevron, Collapsible};

pub(super) enum PlanEvent {
    Back,
    Reopen,
    Gone,
}

struct MemberDraft {
    id: String,
    model: ModelRef,
    mandate: Entity<TextareaState>,
    suggestion: String,
    efforts: Vec<String>,
    _typed: Subscription,
}

struct SeatDraft {
    model: Option<ModelRef>,
    effort: Option<String>,
    picker: Entity<ProviderModelPicker>,
}

#[derive(Clone, PartialEq)]
struct Snapshot {
    name: String,
    kind: CollaborationKind,
    lead: Option<ModelRef>,
    lead_effort: Option<String>,
    executor: Option<ModelRef>,
    executor_effort: Option<String>,
    lead_mandate: String,
    members: Vec<(ModelRef, String, Vec<String>)>,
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

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_owned()
}

const MODEL_COLUMN: f32 = 176.;
const EFFORT_COLUMN: f32 = 112.;
const GUIDE_COLUMN: f32 = 104.;

pub(super) struct PlanPage {
    store: Entity<WorkspaceStore>,
    id: String,
    origin: PlanTarget,
    saved: Option<Collaboration>,
    initial: Snapshot,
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
    open_members: HashSet<String>,
    guides: HashMap<ModelRef, Entity<GuideEditor>>,
    preview_open: bool,
    motion: crate::motion::owned::Owned,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PlanEvent> for PlanPage {}

fn typed<T: EventEmitter<InputEvent> + 'static>(
    input: &Entity<T>,
    cx: &mut Context<PlanPage>,
) -> Subscription {
    cx.subscribe(input, |_, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    })
}

impl PlanPage {
    pub(super) fn new(
        store: Entity<WorkspaceStore>,
        target: PlanTarget,
        templates: Templates,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let collaboration = match &target {
            PlanTarget::Existing(id) => store.read(cx).settings_ref().collaboration(id).cloned(),
            PlanTarget::Blank(_) | PlanTarget::Template(_) => None,
        };
        let plan = match &target {
            PlanTarget::Template(id) => {
                let named = |plan: &PlanTemplate| &plan.id == id;
                templates
                    .plans
                    .iter()
                    .find(|plan| named(plan))
                    .cloned()
                    .or_else(|| Templates::bundled().plans.into_iter().find(named))
            }
            PlanTarget::Existing(_) | PlanTarget::Blank(_) => None,
        };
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
                .auto_grow(4, 12)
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
                    ProviderModelPicker::selection(store.clone(), popover, trigger, selected, cx)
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
                |page: &mut Self, _, picked: &ModelSelected, cx| {
                    page.choose(DualRole::Lead, model_ref(&picked.0), cx);
                },
            ),
            cx.subscribe(
                &executor.picker,
                |page: &mut Self, _, picked: &ModelSelected, cx| {
                    page.choose(DualRole::Executor, model_ref(&picked.0), cx);
                },
            ),
            cx.subscribe_in(
                &member_picker,
                window,
                |page: &mut Self, _, picked: &ModelSelected, window, cx| {
                    let model = model_ref(&picked.0);
                    if page.members.iter().any(|member| member.model == model) {
                        return;
                    }
                    let efforts = effort_levels(page.store.read(cx), &model)
                        .and_then(|efforts| efforts.default)
                        .into_iter()
                        .collect();
                    let member = Self::member(
                        uuid::Uuid::new_v4().to_string(),
                        model,
                        String::new(),
                        efforts,
                        window,
                        cx,
                    );
                    page.open_members.insert(member.id.clone());
                    page.members.push(member);
                    page.members_changed(window, cx);
                },
            ),
            cx.subscribe(&store, |page: &mut Self, _, change: &StoreChange, cx| {
                if change.topic == TopicKind::Settings {
                    page.follow(cx);
                }
                if matches!(change.topic, TopicKind::Settings | TopicKind::Providers) {
                    cx.notify();
                }
            }),
            typed(&name, cx),
            typed(&lead_mandate, cx),
        ];
        let members: Vec<MemberDraft> = team
            .into_iter()
            .flat_map(|collaboration| &collaboration.members)
            .map(|member| {
                Self::member(
                    member.id.clone(),
                    member.model.clone(),
                    member.mandate.clone(),
                    member.efforts.clone(),
                    window,
                    cx,
                )
            })
            .collect();
        member_picker.update(cx, |picker, cx| picker.set_taken(taken(&members), cx));
        let mut page = Self {
            kind: match (&target, dual) {
                (_, Some(_)) => CollaborationKind::Dual,
                (PlanTarget::Blank(kind), None) => *kind,
                _ => CollaborationKind::Team,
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
            origin: target,
            initial: Snapshot {
                name: String::new(),
                kind: CollaborationKind::Team,
                lead: None,
                lead_effort: None,
                executor: None,
                executor_effort: None,
                lead_mandate: String::new(),
                members: Vec::new(),
            },
            saved: collaboration,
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
            open_members: HashSet::new(),
            guides: HashMap::new(),
            preview_open: false,
            motion: Default::default(),
            _subscriptions: subscriptions,
        };
        page.initial = page.snapshot(cx);
        page
    }

    fn member(
        id: String,
        model: ModelRef,
        mandate: String,
        efforts: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MemberDraft {
        let mandate = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 10)
                .default_value(mandate)
        });
        MemberDraft {
            id,
            model,
            _typed: typed(&mandate, cx),
            mandate,
            suggestion: String::new(),
            efforts,
        }
    }

    pub(super) fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn created(&self) -> bool {
        self.saved.is_some()
    }

    pub(super) fn set_templates(&mut self, templates: Templates, cx: &mut Context<Self>) {
        self.templates = templates;
        cx.notify();
    }

    pub(super) fn title(&self, cx: &App) -> String {
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            ts!("new_name")
        } else {
            name
        }
    }

    pub(super) fn kind(&self) -> CollaborationKind {
        self.kind
    }

    fn snapshot(&self, cx: &App) -> Snapshot {
        Snapshot {
            name: self.name.read(cx).value().trim().to_owned(),
            kind: self.kind,
            lead: self.lead.model.clone(),
            lead_effort: self.lead.effort.clone(),
            executor: self.executor.model.clone(),
            executor_effort: self.executor.effort.clone(),
            lead_mandate: self.lead_mandate.read(cx).value().trim().to_owned(),
            members: self
                .members
                .iter()
                .map(|member| {
                    (
                        member.model.clone(),
                        member.mandate.read(cx).value().trim().to_owned(),
                        member.efforts.clone(),
                    )
                })
                .collect(),
        }
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.snapshot(cx) != self.initial
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let Some(saved) = &self.saved else {
            return;
        };
        let stored = self
            .store
            .read(cx)
            .settings_ref()
            .collaboration(&self.id)
            .cloned();
        if stored.as_ref() == Some(saved) {
            return;
        }
        if !self.dirty(cx) {
            cx.emit(match stored {
                Some(_) => PlanEvent::Reopen,
                None => PlanEvent::Gone,
            });
            return;
        }
        self.saved = stored;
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

    pub(super) fn ready(&self) -> bool {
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

    fn draft(&self, cx: &App) -> Option<Collaboration> {
        let lead = self.lead.model.clone()?;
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
        Some(Collaboration {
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
            favorite: self
                .store
                .read(cx)
                .settings_ref()
                .collaboration(&self.id)
                .is_some_and(|stored| stored.favorite),
        })
    }

    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        if !self.ready() {
            return;
        }
        let Some(collaboration) = self.draft(cx) else {
            return;
        };
        self.store.update(cx, |store, _| {
            store.patch_settings(tcode_protocol::SettingsPatch::SaveCollaboration(
                collaboration.clone(),
            ))
        });
        self.origin = PlanTarget::Existing(self.id.clone());
        self.saved = Some(collaboration);
        self.initial = self.snapshot(cx);
        cx.notify();
    }

    pub(super) fn revert(&mut self, cx: &mut Context<Self>) {
        cx.emit(if self.created() {
            PlanEvent::Reopen
        } else {
            PlanEvent::Gone
        });
    }

    pub(super) fn origin(&self) -> PlanTarget {
        self.origin.clone()
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        let id = self.id.clone();
        self.store.update(cx, |store, _| {
            store.patch_settings(tcode_protocol::SettingsPatch::RemoveCollaboration { id })
        });
        self.saved = None;
        cx.emit(PlanEvent::Gone);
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
        let page = cx.entity();
        let label = efforts_label(&efforts.levels, &efforts.held(&member.efforts));
        Some(effort_popover(
            ss!("collaboration-effort-{index}"),
            label.into(),
            cx,
            move |cx| {
                let popover = cx.entity();
                let held: Vec<String> = page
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
                        let (page, popover) = (page.clone(), popover.clone());
                        let (efforts, value) = (efforts.clone(), value.clone());
                        let held = held.clone();
                        effort_row(row, Role::MenuItemCheckBox, label, on, cx)
                            .on_click(move |_, _, cx| {
                                page.update(cx, |page, cx| {
                                    let chosen: Vec<String> = efforts
                                        .levels
                                        .iter()
                                        .map(|(level, _)| level)
                                        .filter(|level| held.contains(level) != (**level == value))
                                        .cloned()
                                        .collect();
                                    if let Some(member) = page.members.get_mut(index)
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
        let page = cx.entity();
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
                let chosen = page.read(cx).seat(role).effort.clone();
                let rows = std::iter::once((None, ts!("dual.effort_default")))
                    .chain(
                        levels
                            .iter()
                            .map(|(value, label)| (Some(value.clone()), label.clone())),
                    )
                    .enumerate()
                    .map(|(row, (value, label))| {
                        let (page, popover) = (page.clone(), popover.clone());
                        effort_row(row, Role::MenuItemRadio, &label, chosen == value, cx).on_click(
                            move |_, window, cx| {
                                page.update(cx, |page, cx| {
                                    page.seat_mut(role).effort.clone_from(&value);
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

    fn seat_card(&self, role: DualRole, cx: &mut Context<Self>) -> gpui::Div {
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
            v_flex()
                .min_w_0()
                .gap(cx.theme().tokens.spacing.sm)
                .p(px(crate::material::CARD_INSET))
                .dbg(id),
            self.caption(title, description, cx),
            kids!(
                h_flex().w_full().flex_wrap().gap_2().items_center(),
                self.seat(role).picker.clone(),
                ..self.seat_effort_menu(role, cx)
            )
        )
    }

    fn seats(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let lead = self.seat_card(DualRole::Lead, cx);
        let executor = self.seat_card(DualRole::Executor, cx);
        let pair = if compact {
            crate::material::grouped(
                vec![
                    lead.w_full().into_any_element(),
                    executor.w_full().into_any_element(),
                ],
                cx,
            )
            .into_any_element()
        } else {
            kids!(
                crate::material::group(cx),
                kids!(
                    h_flex().w_full().items_center(),
                    lead.flex_1(),
                    crate::muted_icon(IconName::ArrowRightLeft, cx),
                    executor.flex_1()
                )
            )
            .into_any_element()
        };
        kids!(
            v_flex().w_full(),
            pair,
            crate::settings_rows::footnote(t!("kind.dual_hint"), compact, cx)
        )
        .into_any_element()
    }

    fn role_menu(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let page = cx.entity();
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
                let mut rows: Vec<AnyElement> = roles
                    .iter()
                    .map(|role| (role.name.clone(), role.mandate.clone()))
                    .chain([(ts!("members.template_none"), String::new())])
                    .enumerate()
                    .map(|(row, (label, text))| {
                        let (page, popover) = (page.clone(), popover.clone());
                        menu_row(("collaboration-template-row", row), label, false, cx)
                            .on_click(move |_, window, cx| {
                                page.update(cx, |page, cx| {
                                    if let Some(member) = page.members.get(index) {
                                        let text = text.clone();
                                        member.mandate.update(cx, |input, cx| {
                                            input.set_value(text, window, cx)
                                        });
                                    }
                                    cx.notify();
                                });
                                popover.update(cx, |state, cx| state.dismiss(window, cx));
                            })
                            .into_any_element()
                    })
                    .collect();
                if let Some(last) = rows.pop() {
                    rows.push(div().w_full().muted_fg(cx).child(last).into_any_element());
                }
                v_flex().w(px(220.)).p_1().gap_0p5().children(rows)
            })
            .into_any_element()
    }

    fn plan_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.templates.plans.is_empty() {
            return None;
        }
        let page = cx.entity();
        let plans = self.templates.plans.clone();
        Some(
            crate::material::overlay_popover("collaboration-plan-template", cx)
                .anchor(gpui::Anchor::TopRight)
                .trigger(
                    Button::new_dbg("collaboration-plan-template-trigger")
                        .ghost()
                        .outline_xs()
                        .aria_label(t!("templates.plan"))
                        .child(menu_label(t!("templates.plan"), cx)),
                )
                .content(move |_, _, cx| {
                    let popover = cx.entity();
                    let rows = plans.iter().enumerate().map(|(row, plan)| {
                        let (page, popover, plan) = (page.clone(), popover.clone(), plan.clone());
                        menu_row(
                            ("collaboration-plan-template-row", row),
                            plan_name(&plan),
                            false,
                            cx,
                        )
                        .dbg(format!("collaboration-plan-template-{}", plan.id))
                        .on_click(move |_, window, cx| {
                            page.update(cx, |page, cx| page.apply_plan(&plan, window, cx));
                            popover.update(cx, |state, cx| state.dismiss(window, cx));
                        })
                    });
                    v_flex().w(px(220.)).p_1().gap_0p5().children(rows)
                })
                .into_any_element(),
        )
    }

    fn apply_plan(&mut self, plan: &PlanTemplate, window: &mut Window, cx: &mut Context<Self>) {
        let lead = plan.lead.clone();
        self.lead_mandate
            .update(cx, |input, cx| input.set_value(lead, window, cx));
        self.suggestions = plan
            .members
            .iter()
            .map(|member| member.mandate.clone())
            .collect();
        self.members_changed(window, cx);
    }

    fn team_lead(&self, cx: &mut Context<Self>) -> AnyElement {
        kids!(
            v_flex().w_full().gap(cx.theme().tokens.spacing.sm),
            self.caption(t!("lead.title"), t!("lead.description"), cx),
            h_flex().child(self.lead.picker.clone()),
            kids!(
                h_flex().w_full().gap_2().items_center(),
                div()
                    .grow_min()
                    .text_body(false, cx)
                    .font_medium()
                    .child(t!("lead.instructions")),
                ..self.plan_menu(cx)
            ),
            Textarea::new(&self.lead_mandate).placeholder(t!("lead.mandate_placeholder"))
        )
        .into_any_element()
    }

    fn ensure_guides(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lead = self.lead.model.clone();
        for member in &self.members {
            if !self.open_members.contains(&member.id) {
                continue;
            }
            let editor = self.guides.entry(member.model.clone()).or_insert_with(|| {
                let (store, model, lead) = (self.store.clone(), member.model.clone(), lead.clone());
                cx.new(|cx| GuideEditor::new(store, model, lead, window, cx))
            });
            if editor.read(cx).lead != lead {
                let lead = lead.clone();
                editor.update(cx, |editor, cx| {
                    editor.lead = lead;
                    cx.notify();
                });
            }
        }
    }

    fn member_row(
        &self,
        index: usize,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let member = &self.members[index];
        let spacing = cx.theme().tokens.spacing;
        let open = self.open_members.contains(&member.id);
        let chevron = Chevron::owned_icon(
            &self.motion,
            ss!("collaboration-member-chevron-{}", member.id),
            open,
            window,
            cx,
        )
        .text_color(cx.theme().muted_foreground);
        let folding = self.motion.shown_if(
            ss!("collaboration-member-body-{}", member.id),
            open,
            window,
            cx,
        );
        let store = self.store.read(cx);
        let guide = store.settings_ref().model_guide(&member.model).cloned();
        let now_secs = store.host_now_secs(cx);
        let summary = first_line(&member.mandate.read(cx).value());
        let id = member.id.clone();
        let toggle = kids!(
            crate::material::accessible_clickable(
                h_flex().grow_min().gap_2().items_center().py(px(10.)),
                ("collaboration-member-toggle", index),
                Role::Button,
                SharedString::from(model_name(store, &member.model)),
                cx,
            )
            .dbg(format!("collaboration-member-toggle-{index}"))
            .cursor_pointer(),
            chevron,
            div()
                .flex_none()
                .when(!compact, |cell| cell.w(px(MODEL_COLUMN)))
                .child(h_flex().child(model_pill(store, &member.model, false, compact, cx))),
            if !compact => div()
                .grow_min()
                .text_secondary(false, cx)
                .child(fade_text(summary))
        )
        .on_click(cx.listener(move |page, _, _, cx| {
            if !page.open_members.remove(&id) {
                page.open_members.insert(id.clone());
            }
            cx.notify();
        }));
        let effort = h_flex()
            .flex_none()
            .when(!compact, |cell| cell.w(px(EFFORT_COLUMN)))
            .children(self.effort_menu(index, cx));
        let state = (!compact).then(|| {
            h_flex().flex_none().w(px(GUIDE_COLUMN)).child(guide_state(
                guide.as_ref(),
                now_secs,
                false,
                cx,
            ))
        });
        let editor = self.guides.get(&member.model).cloned();
        let body = folding.map(|folding| {
            folding.fold(kids!(
                v_flex()
                    .w_full()
                    .pl(px(crate::material::CARD_INSET + 22.))
                    .pr(px(crate::material::CARD_INSET))
                    .pb(spacing.md)
                    .gap(spacing.sm),
                kids!(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .text_secondary(compact, cx)
                        .fg(cx),
                    div()
                        .grow_min()
                        .text_body(false, cx)
                        .font_medium()
                        .child(t!("members.mandate")),
                    self.role_menu(index, cx),
                    Button::new(("collaboration-member-remove", index))
                        .dbg(format!("collaboration-member-remove-{index}"))
                        .ghost_xs()
                        .icon(IconName::Trash)
                        .label(t!("members.remove"))
                        .on_click(cx.listener(move |page, _, window, cx| {
                            if index < page.members.len() {
                                let member = page.members.remove(index);
                                page.open_members.remove(&member.id);
                            }
                            page.members_changed(window, cx);
                        }))
                ),
                Textarea::new(&member.mandate).placeholder(t!("members.mandate_placeholder")),
                kids!(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .pt(spacing.xs),
                    div()
                        .flex_none()
                        .text_body(false, cx)
                        .font_medium()
                        .child(t!("guide.title")),
                    crate::typography::secondary(t!("guide.shared"), false, cx)
                ),
                ..editor
            ))
        });
        kids!(
            v_flex()
                .w_full()
                .dbg(format!("collaboration-member-{index}")),
            kids!(
                h_flex()
                    .w_full()
                    .px(px(crate::material::CARD_INSET))
                    .gap_2()
                    .items_center(),
                toggle,
                effort,
                ..state
            ),
            ..body
        )
        .into_any_element()
    }

    fn team_members(
        &self,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let spacing = cx.theme().tokens.spacing;
        let rows: Vec<AnyElement> = (0..self.members.len())
            .map(|index| self.member_row(index, compact, window, cx))
            .collect();
        let table = if rows.is_empty() {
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
                .into_any_element()
        } else {
            let column = |label: std::borrow::Cow<'static, str>, width: Option<f32>| {
                div()
                    .text_caption(cx)
                    .map(|cell| match width {
                        Some(width) => cell.flex_none().w(px(width)),
                        None => cell.grow_min(),
                    })
                    .child(label)
            };
            let header = (!compact).then(|| {
                kids!(
                    h_flex()
                        .w_full()
                        .px(px(crate::material::CARD_INSET))
                        .pt(px(10.))
                        .pb(px(2.))
                        .gap_2()
                        .items_center(),
                    div().flex_none().w(px(16.)),
                    column(t!("members.column_model"), Some(MODEL_COLUMN)),
                    column(t!("members.column_mandate"), None),
                    column(t!("members.column_effort"), Some(EFFORT_COLUMN)),
                    column(t!("members.column_guide"), Some(GUIDE_COLUMN))
                )
                .into_any_element()
            });
            let mut group = crate::material::group(cx).children(header);
            let last = rows.len().saturating_sub(1);
            for (index, row) in rows.into_iter().enumerate() {
                group = group.child(row);
                if index != last {
                    group = group.child(crate::material::row_hairline(
                        px(crate::material::CARD_INSET),
                        cx,
                    ));
                }
            }
            group.into_any_element()
        };
        kids!(
            v_flex().w_full().gap(spacing.sm),
            kids!(
                h_flex().w_full().gap_2().items_end(),
                self.caption(t!("members.title"), t!("members.description"), cx),
                self.member_picker.clone()
            ),
            table
        )
        .into_any_element()
    }

    fn briefs(&self, cx: &App) -> Vec<(SharedString, Option<String>)> {
        match self.kind {
            CollaborationKind::Dual => [DualRole::Lead, DualRole::Executor]
                .into_iter()
                .map(|role| {
                    (
                        match role {
                            DualRole::Lead => t!("lead.title"),
                            DualRole::Executor => t!("dual.executor_title"),
                        }
                        .into(),
                        Some(tcode_core::dual::brief(role).to_owned()),
                    )
                })
                .collect(),
            CollaborationKind::Team => {
                let Some(draft) = self.draft(cx) else {
                    return Vec::new();
                };
                let store = self.store.read(cx);
                let channel = match draft.lead.provider.caps().instruction_channel {
                    InstructionChannel::SessionAppend => t!("channel_system"),
                    InstructionChannel::DeveloperContext => t!("channel_developer_context"),
                    InstructionChannel::PerPromptUserBlock => t!("channel_per_turn_block"),
                    InstructionChannel::None => {
                        return vec![(t!("preview.no_channel").into(), None)];
                    }
                };
                let text = tcode_core::collaboration::brief(
                    &draft,
                    |model| {
                        (
                            model_name(store, model),
                            store.provider_profile_display_name(model.profile()),
                        )
                    },
                    |model| {
                        store
                            .settings_ref()
                            .model_guide(model)
                            .map(|guide| guide.text.clone())
                    },
                );
                vec![(channel.into(), Some(text))]
            }
        }
    }

    fn preview(&self, compact: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let spacing = cx.theme().tokens.spacing;
        let open = self.preview_open;
        let title = t_if!(
            self.kind == CollaborationKind::Dual,
            "preview.dual_title",
            "preview.title"
        );
        let toggle = kids!(
            crate::material::accessible_clickable(
                h_flex().w_full().gap_2().items_center().py(spacing.xs),
                "collaboration-preview",
                Role::Button,
                title.clone(),
                cx,
            )
            .dbg("collaboration-preview")
            .cursor_pointer(),
            Chevron::owned_icon(
                &self.motion,
                "collaboration-preview-chevron",
                open,
                window,
                cx
            )
            .text_color(cx.theme().muted_foreground),
            div().text_body(false, cx).font_medium().child(title)
        )
        .on_click(cx.listener(|page, _, _, cx| {
            page.preview_open = !page.preview_open;
            cx.notify();
        }));
        let briefs = if open { self.briefs(cx) } else { Vec::new() };
        let body = self
            .motion
            .fold_if("collaboration-preview-body", open, window, cx, |_, cx| {
                let blocks = briefs.iter().enumerate().map(|(index, (label, text))| {
                    kids!(
                        v_flex().w_full().gap_0p5(),
                        crate::typography::caption(fade_text(label.clone()), cx),
                        if let Some(text) = text.as_deref() => crate::chat::components::disclosure::disclosure_body(
                            &format!("collaboration-preview-{index}"),
                            text,
                            cx,
                        )
                    )
                });
                kids!(
                    v_flex().w_full().gap(spacing.sm).pt(spacing.xs),
                    crate::typography::secondary(
                        t_if!(briefs.is_empty(), "preview.pick_lead", "preview.hint"),
                        compact,
                        cx,
                    ),
                    ..blocks
                )
            });
        kids!(v_flex().w_full(), toggle, ..body).into_any_element()
    }

    fn more_menu(&self, compact: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let converts = self
            .store
            .read(cx)
            .host_takes(tcode_protocol::BuildVersion::takes_dual);
        let created = self.created();
        if !converts && !created {
            return None;
        }
        let page = cx.entity();
        let other = match self.kind {
            CollaborationKind::Team => CollaborationKind::Dual,
            CollaborationKind::Dual => CollaborationKind::Team,
        };
        Some(
            crate::material::overlay_popover("collaboration-more", cx)
                .anchor(gpui::Anchor::TopRight)
                .trigger(
                    Button::new_dbg("collaboration-more-trigger")
                        .ghost_sm()
                        .touch(compact)
                        .icon(IconName::Ellipsis)
                        .aria_tooltip(t!("more")),
                )
                .content(move |_, _, cx| {
                    let popover = cx.entity();
                    let convert = converts.then(|| {
                        let (page, popover) = (page.clone(), popover.clone());
                        menu_row(
                            "collaboration-convert",
                            t_if!(
                                other == CollaborationKind::Dual,
                                "kind.to_dual",
                                "kind.to_team"
                            ),
                            false,
                            cx,
                        )
                        .dbg("collaboration-convert")
                        .on_click(move |_, window, cx| {
                            page.update(cx, |page, cx| {
                                page.kind = other;
                                cx.notify();
                            });
                            popover.update(cx, |state, cx| state.dismiss(window, cx));
                        })
                    });
                    let remove = created.then(|| {
                        let (page, popover) = (page.clone(), popover.clone());
                        menu_row("collaboration-remove", t!("remove"), false, cx)
                            .dbg("collaboration-remove")
                            .text_color(cx.theme().danger)
                            .on_click(move |_, window, cx| {
                                popover.update(cx, |state, cx| state.dismiss(window, cx));
                                let page = page.clone();
                                let name = page.read(cx).title(cx);
                                window.confirm_dialog(
                                    cx,
                                    crate::overlay::ConfirmSpec::new(
                                        ts!("remove_title", name = name),
                                        ts!("remove_description"),
                                        ts!("remove"),
                                        move |_, cx| {
                                            page.update(cx, |page, cx| page.remove(cx));
                                            true
                                        },
                                    )
                                    .danger(),
                                );
                            })
                    });
                    v_flex()
                        .w(px(220.))
                        .p_1()
                        .gap_0p5()
                        .children(convert)
                        .children(remove)
                })
                .into_any_element(),
        )
    }

    fn header(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let dirty = self.dirty(cx);
        let back = (!compact).then(|| {
            crate::typography::secondary(
                Button::new_dbg("collaboration-back")
                    .ghost_xs()
                    .icon(IconName::ChevronLeft)
                    .label(t!("title"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PlanEvent::Back))),
                false,
                cx,
            )
        });
        let favorite = self.saved.as_ref().map(|_| {
            let favorite = self
                .store
                .read(cx)
                .settings_ref()
                .collaboration(&self.id)
                .is_some_and(|stored| stored.favorite);
            let (store, id) = (self.store.clone(), self.id.clone());
            Button::new_dbg("collaboration-favorite")
                .ghost_sm()
                .touch(compact)
                .icon(if favorite {
                    IconName::StarFill
                } else {
                    IconName::Star
                })
                .aria_tooltip(tr!(if favorite {
                    "composer.remove_favorite"
                } else {
                    "composer.add_favorite"
                }))
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, _| store.toggle_favorite_collaboration(&id));
                })
        });
        let start = {
            let button = Button::new_dbg("collaboration-start")
                .outline_sm()
                .touch(compact)
                .label(t!("start"));
            if self.created() && !dirty {
                let (store, id) = (self.store.clone(), self.id.clone());
                button.on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| {
                        store.start_draft_with_collaboration(id.clone(), cx)
                    });
                })
            } else {
                button.unavailable(t!("start_unsaved"))
            }
        };
        kids!(
            v_flex().w_full().gap_1().items_start(),
            ..back,
            kids!(
                h_flex().w_full().gap_2().items_center(),
                if !compact => div()
                    .min_w_0()
                    .child(crate::typography::title(fade_text(self.title(cx)), cx)),
                div().flex_none().child(crate::material::chip(
                    t_if!(
                        self.kind == CollaborationKind::Dual,
                        "kind.dual",
                        "kind.team"
                    ),
                    cx,
                ))
            )
            .spacer()
            .children(favorite)
            .child(start)
            .children(self.more_menu(compact, cx))
        )
        .into_any_element()
    }

    fn needs_control(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.kind == CollaborationKind::Dual
            || self.store.read(cx).settings_ref().control.enabled
        {
            return None;
        }
        let store = self.store.clone();
        Some(
            kids!(
                crate::material::notice(crate::material::StatusTone::Warning, cx).items_center(),
                div().grow_min().child(t!("needs_control")),
                Button::new_dbg("collaboration-enable-control")
                    .outline_sm()
                    .label(t!("enable_control"))
                    .on_click(move |_, _, cx| {
                        store.update(cx, |store, cx| {
                            store.patch_settings(tcode_protocol::SettingsPatch::ControlEnabled(
                                true,
                            ));
                            store.local_settings_changed(cx);
                        });
                    })
            )
            .into_any_element(),
        )
    }
}

impl Render for PlanPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let spacing = cx.theme().tokens.spacing;
        let compact = crate::window_seam::window_is_compact(window, cx);
        self.ensure_guides(window, cx);
        let name = kids!(
            v_flex().w_full().gap(spacing.xs),
            div()
                .text_body(false, cx)
                .font_medium()
                .child(t!("dialog.name")),
            Input::new(&self.name).placeholder(t!("name_placeholder"))
        );
        let body = match self.kind {
            CollaborationKind::Team => {
                vec![self.team_lead(cx), self.team_members(compact, window, cx)]
            }
            CollaborationKind::Dual => vec![self.seats(compact, cx)],
        };
        kids!(
            v_flex()
                .w_full()
                .gap(spacing.lg)
                .text_body(compact, cx)
                .dbg("collaboration-page"),
            self.header(compact, cx),
            ..self.needs_control(cx),
            name,
            ..body,
            self.preview(compact, window, cx)
        )
    }
}

pub(super) struct SaveBar {
    page: Entity<PlanPage>,
    _observed: Subscription,
}

impl SaveBar {
    pub(super) fn new(page: Entity<PlanPage>, cx: &mut Context<Self>) -> Self {
        Self {
            _observed: cx.observe(&page, |_, _, cx| cx.notify()),
            page,
        }
    }
}

impl Render for SaveBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let spacing = cx.theme().tokens.spacing;
        let (created, dirty, ready) = {
            let page = self.page.read(cx);
            (page.created(), page.dirty(cx), page.ready())
        };
        let (reverting, saving) = (self.page.clone(), self.page.clone());
        let bar = kids!(
            h_flex()
                .w(px(crate::settings_rows::CONTENT_MAX_WIDTH))
                .max_w_full()
                .gap_2()
                .items_center()
                .text_body(compact, cx),
            div().grow_min().text_secondary(compact, cx).child(t_if!(
                created,
                "unsaved",
                "uncreated"
            )),
            Button::new_dbg("collaboration-revert")
                .ghost()
                .touch(compact)
                .label(t_if!(created, "revert", "discard"))
                .on_click(move |_, _, cx| reverting.update(cx, |page, cx| page.revert(cx))),
            Button::new_dbg("collaboration-save")
                .primary()
                .touch(compact)
                .disabled(!ready)
                .label(t_if!(created, "dialog.save", "dialog.create"))
                .on_click(move |_, _, cx| saving.update(cx, |page, cx| page.save(cx)))
        );
        Collapsible::new("collaboration-save-bar", dirty || !created)
            .w_full()
            .flex_none()
            .content(
                h_flex()
                    .w_full()
                    .justify_center()
                    .px(if compact {
                        px(crate::material::COMPACT_PAGE_INSET)
                    } else {
                        spacing.xl
                    })
                    .py(spacing.sm)
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(bar),
            )
    }
}
