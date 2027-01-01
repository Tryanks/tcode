use super::*;
use crate::control::ActivityDay;
use crate::scene::Decorate as _;
use crate::store::AgentChoice;
use crate::widgets::radio::{RadioList, RadioOption};
use std::rc::Rc;
use tcode_core::control::{AgentGrant, AgentScope, ModelGrant};
use tcode_core::settings::ChildApprovalMode;
use tcode_protocol::SettingsPatch;
use tcode_protocol::{ControlActivityEntry, ControlActivityFilter, ControlActivityPage};

crate::tr_scope!("control.");
const ACTIVITY_PAGE: u32 = 50;

#[derive(Clone, PartialEq)]
enum ActivityState {
    Loading,
    Failed(String),
    Empty,
    NoMatch,
    Entries,
}

pub(super) struct ControlSection {
    activity: Option<Result<ControlActivityPage, String>>,
    activity_task: Option<crate::session::Task<()>>,
    activity_requested: bool,
    activity_filter: ControlActivityFilter,
    activity_limit: u32,
    agent_search: std::collections::HashMap<String, (Model<InputState>, Subscription)>,
}

impl Default for ControlSection {
    fn default() -> Self {
        Self {
            activity: None,
            activity_task: None,
            activity_requested: false,
            activity_filter: ControlActivityFilter::default(),
            activity_limit: ACTIVITY_PAGE,
            agent_search: Default::default(),
        }
    }
}

const SEARCHED_FROM: usize = 9;

impl AgentChoice {
    fn items(&self) -> &[(String, String)] {
        if self.acp() {
            &self.acp_agents
        } else {
            &self.models
        }
    }

    fn acp(&self) -> bool {
        self.provider == agent::ProviderKind::Acp
    }

    fn whole(&self) -> AgentGrant {
        self.whole_grant()
    }

    fn only(&self, ids: Vec<String>) -> AgentGrant {
        if self.acp() {
            AgentGrant {
                profile_id: self.profile_id.clone(),
                models: ModelGrant::Every,
                acp_agents: ids,
            }
        } else {
            AgentGrant {
                profile_id: self.profile_id.clone(),
                models: ModelGrant::Only(ids),
                acp_agents: Vec::new(),
            }
        }
    }

    fn added<'a>(&self, grant: &'a AgentGrant) -> &'a [String] {
        match &grant.models {
            _ if self.acp() => &grant.acp_agents,
            ModelGrant::Only(models) => models,
            ModelGrant::Every => &[],
        }
    }

    fn every_model(&self, grant: &AgentGrant) -> bool {
        !self.acp() && grant.models == ModelGrant::Every
    }
}

fn held(scope: &AgentScope, choices: &[AgentChoice]) -> Vec<AgentGrant> {
    match scope {
        AgentScope::Every => choices.iter().map(AgentChoice::whole).collect(),
        AgentScope::Only(grants) => grants.clone(),
    }
}

fn settled(grants: Vec<AgentGrant>, choices: &[AgentChoice]) -> AgentScope {
    let choice = |grant: &AgentGrant| {
        choices
            .iter()
            .find(|choice| choice.profile_id == grant.profile_id)
    };
    let grants: Vec<AgentGrant> = grants
        .into_iter()
        .filter(|grant| {
            choice(grant)
                .is_none_or(|choice| choice.every_model(grant) || !choice.added(grant).is_empty())
        })
        .collect();
    let whole = choices.iter().all(|choice| {
        grants
            .iter()
            .find(|grant| grant.profile_id == choice.profile_id)
            .is_some_and(|grant| {
                if choice.acp() {
                    choice
                        .acp_agents
                        .iter()
                        .all(|(id, _)| grant.acp_agents.contains(id))
                } else {
                    grant.models == ModelGrant::Every
                }
            })
    });
    if whole {
        AgentScope::Every
    } else {
        AgentScope::Only(grants)
    }
}

fn agent_pill(
    id: SmolStr,
    label: String,
    every: bool,
    compact: bool,
    remove: impl Fn(&mut ClientUi) + 'static,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let remove_label = ts!("agents.remove", name = label.as_str()).into();
    crate::material::removable_pill(
        id,
        label,
        remove_label,
        (every, compact),
        remove,
        window,
        cx,
    )
}

impl ControlSection {
    pub(super) fn hidden(&mut self) {
        self.activity_requested = false;
    }
}

impl SettingsPage {
    fn refresh_control_activity(&mut self, cx: &mut ModelCx<Self>) {
        self.control.activity_requested = true;
        let (limit, filter) = (
            self.control.activity_limit,
            self.control.activity_filter.clone(),
        );
        let query = self
            .store
            .update(cx, |store, cx| store.control_activity(limit, filter, cx));
        self.control.activity_task = Some(cx.spawn(async move |this, cx| {
            let result = query.await;
            let _ = this.update(cx, |this, cx| {
                this.control.activity = Some(result);
                this.control.activity_task = None;
                cx.changed();
            });
        }));
        cx.changed();
    }

    fn filter_control_activity(
        &mut self,
        change: impl FnOnce(&mut ControlActivityFilter),
        cx: &mut ModelCx<Self>,
    ) {
        change(&mut self.control.activity_filter);
        self.control.activity_limit = ACTIVITY_PAGE;
        self.refresh_control_activity(cx);
    }

    pub(super) fn render_control(
        &mut self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        if !self.control.activity_requested {
            self.refresh_control_activity(cx);
        }
        let settings = self.store.read(cx).settings();
        let control = settings.control.clone();
        let compact = self.window_state.read(cx).compact;

        let enabled = self.bool_setting(
            ("control-enabled", "reset-control-enabled"),
            (
                t!("settings.enabled"),
                t_if!(
                    control.enabled,
                    "settings.enabled_description",
                    "settings.enabled_off_description"
                ),
            ),
            (control.enabled, true),
            cx,
            SettingsPatch::ControlEnabled,
        );
        let machines = self.bool_setting(
            ("control-machines", "reset-control-machines"),
            (t!("settings.machines"), t!("settings.machines_description")),
            (control.machines, true),
            cx,
            SettingsPatch::ControlMachines,
        );
        let lists_plugins = !self.store.read(cx).tcode_plugins().is_empty();
        let visualize = (!lists_plugins).then(|| {
            self.bool_setting(
                ("visualize-enabled", "reset-visualize-enabled"),
                (
                    t!("settings.visualize_enabled"),
                    t_if!(
                        settings.visualize.enabled,
                        "settings.visualize_enabled_description",
                        "settings.visualize_enabled_off_description"
                    ),
                ),
                (settings.visualize.enabled, true),
                cx,
                SettingsPatch::VisualizeEnabled,
            )
        });

        let dim = crate::motion::step(
            "control-dim",
            if control.enabled { 1. } else { 0.5 },
            window,
            cx,
        );
        let below = kids!(
            vstack().gap(crate::material::section_gap(cx)),
            self.control_agents_group(compact, window, cx),
            self.subagent_group(compact, cx),
            self.control_activity_group(compact, window, cx)
        );

        kids!(
            vstack().gap(crate::material::section_gap(cx)),
            kids!(
                crate::material::group(cx),
                enabled,
                block().opacity(dim).child(machines),
                ..visualize
            ),
            below.opacity(dim)
        )
    }

    fn control_agents_group(
        &mut self,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let store = self.store.read(cx);
        let scope = store.settings_ref().control.agents.clone();
        let choices: Rc<[AgentChoice]> = store.agent_choices().into();
        let grants: Rc<[AgentGrant]> = held(&scope, &choices).into();
        let page = cx.owner();
        let set = {
            let (choices, grants, page) = (choices.clone(), grants.clone(), page.clone());
            move |profile_id: &str, grant: Option<AgentGrant>, cx: &mut ClientUi| {
                let mut grants: Vec<AgentGrant> = grants.to_vec();
                match (
                    grants
                        .iter()
                        .position(|other| other.profile_id == profile_id),
                    grant,
                ) {
                    (Some(position), Some(grant)) => grants[position] = grant,
                    (Some(position), None) => {
                        grants.remove(position);
                    }
                    (None, Some(grant)) => grants.push(grant),
                    (None, None) => {}
                }
                let scope = settled(grants, &choices);
                page.update(cx, |page, cx| {
                    page.dispatch_settings(
                        move |store| store.patch_settings(SettingsPatch::ControlAgents(scope)),
                        cx,
                    )
                })
            }
        };
        let reset = self.reset_patch(
            "reset-control-agents",
            !scope.is_every(),
            SettingsPatch::ControlAgents(AgentScope::Every),
            cx,
        );
        for choice in choices.iter() {
            if choice.items().len() >= SEARCHED_FROM
                && !self.control.agent_search.contains_key(&choice.profile_id)
            {
                let search = cx.model(|cx| InputState::new(window, cx));
                let typed = cx.subscribe(&search, |_, _, event, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.changed();
                    }
                });
                self.control
                    .agent_search
                    .insert(choice.profile_id.clone(), (search, typed));
            }
        }
        let rows: Vec<Widget> = choices
            .iter()
            .map(|choice| {
                let grant = grants
                    .iter()
                    .find(|grant| grant.profile_id == choice.profile_id)
                    .cloned();
                let every = grant
                    .as_ref()
                    .is_some_and(|grant| choice.every_model(grant));
                let added: Vec<String> = grant
                    .as_ref()
                    .map(|grant| choice.added(grant).to_vec())
                    .unwrap_or_default();
                let glyph = crate::provider_card::profile_glyph(
                    self.store.read(cx),
                    choice.provider,
                    Some(&choice.profile_id),
                );
                let mut pills: Vec<Widget> = Vec::new();
                if every {
                    let (set, profile_id) = (set.clone(), choice.profile_id.clone());
                    pills.push(agent_pill(
                        ss!("control-agent-{}-every", choice.profile_id),
                        ts!("agents.every_model"),
                        true,
                        compact,
                        move |cx| set(&profile_id, None, cx),
                        window,
                        cx,
                    ));
                }
                for id in &added {
                    let name = choice
                        .items()
                        .iter()
                        .find(|(item, _)| item == id)
                        .map_or_else(|| id.clone(), |(_, name)| name.clone());
                    let rest: Vec<String> =
                        added.iter().filter(|other| *other != id).cloned().collect();
                    let (set, choice) = (set.clone(), choice.clone());
                    pills.push(agent_pill(
                        ss!("control-agent-{}-{id}", choice.profile_id),
                        name,
                        false,
                        compact,
                        move |cx| set(&choice.profile_id, Some(choice.only(rest.clone())), cx),
                        window,
                        cx,
                    ));
                }
                let listed = if pills.is_empty() {
                    block()
                        .pad_top(cx.theme().tokens.spacing.xs)
                        .text_secondary(compact, cx)
                        .child(t!("agents.none"))
                        .widget()
                } else {
                    crate::scene::hstack()
                        .fill_width()
                        .flex_wrap()
                        .gap(8.0)
                        .pad_top(cx.theme().tokens.spacing.sm)
                        .children(pills)
                        .widget()
                };
                let selector = format!("control-agent-{}", choice.profile_id);
                kids!(
                    vstack()
                        .test_id(move || selector.clone())
                        .fill_width()
                        .pad_x(crate::material::CARD_INSET)
                        .pad_y(10.),
                    kids!(
                        crate::scene::hstack().fill_width().gap(8.0).items_center(),
                        block().fixed().text_body(compact, cx).child(glyph),
                        block()
                            .grow_min()
                            .text_body(compact, cx)
                            .child(fade_text(choice.name.clone())),
                        self.control_agent_add(choice, every, set.clone(), cx)
                    ),
                    listed
                )
                .widget()
            })
            .collect();
        kids!(
            vstack(),
            kids!(
                crate::scene::hstack().items_center(),
                crate::material::group_caption(t!("agents.section"), cx),
                reset
            ),
            crate::material::grouped(rows, cx),
            crate::settings_rows::footnote(t!("agents.footnote"), compact, cx,)
        )
        .widget()
    }

    fn control_agent_add(
        &self,
        choice: &AgentChoice,
        every: bool,
        set: impl Fn(&str, Option<AgentGrant>, &mut ClientUi) + Clone + 'static,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let profile_id = choice.profile_id.clone();
        let add_key = if choice.acp() {
            "control.agents.add_agents"
        } else {
            "control.agents.add"
        };
        let trigger = Button::new_dbg(format!("control-agent-add-{profile_id}"))
            .ghost()
            .outline()
            .xsmall()
            .icon(IconName::Plus)
            .aria_label(crate::tr!(add_key, name = choice.name.as_str()))
            .tooltip(if every {
                t!("agents.every_model_held")
            } else {
                crate::tr!(add_key, name = choice.name.as_str())
            })
            .disabled(every);
        if every {
            return trigger.widget();
        }
        let (choice, store) = (choice.clone(), self.store.clone());
        let search = self
            .control
            .agent_search
            .get(&profile_id)
            .map(|(search, _)| search.clone());
        crate::material::overlay_popover(ss!("control-agent-add-popover-{profile_id}"), cx)
            .anchor(crate::scene::Anchor::TopRight)
            .trigger(trigger)
            .content(move |_, window, cx| {
                let grant = held(
                    &store.read(cx).settings_ref().control.agents,
                    std::slice::from_ref(&choice),
                )
                .into_iter()
                .find(|grant| grant.profile_id == choice.profile_id);
                let added: Vec<String> = grant
                    .as_ref()
                    .map(|grant| choice.added(grant).to_vec())
                    .unwrap_or_default();
                let left: Vec<(String, String)> = choice
                    .items()
                    .iter()
                    .filter(|(id, _)| !added.contains(id))
                    .cloned()
                    .collect();
                let query = search
                    .as_ref()
                    .map(|search| search.read(cx).value().to_lowercase())
                    .unwrap_or_default();
                let popover = cx.owner();
                let row = |index: usize,
                           label: String,
                           detail: Option<String>,
                           accent: bool,
                           then_close: bool,
                           next: AgentGrant| {
                    let (set, popover, profile_id) =
                        (set.clone(), popover.clone(), choice.profile_id.clone());
                    kids!(crate::material::accessible_clickable(
                        crate::material::menu_item_frame(
                            false,
                            crate::material::ItemFill::Hover,
                            cx,
                        ),
                        ("control-agent-add-row", index),
                        Role::MenuItem,
                        label.clone(),
                        cx,
                    )
                    .test_id(move || format!("control-agent-add-row-{index}"))
                    .fixed()
                    .fill_width()
                    .items_center()
                    .text_body(false, cx)
                    .pointer()
                    .when(accent, |row| row.ink(cx.theme().primary)), kids!(vstack()
                            .grow_min(), block().clip().child(fade_text(label)), ..detail.map(|detail| {
                                block()
                                    .clip()
                                    .text_meta_mono(false, cx)
                                    .child(fade_text(detail))
                            })), if !then_close => crate::muted_icon(IconName::Plus, cx))
                    .on_activate(move |_, window, cx| {
                        set(&profile_id, Some(next.clone()), cx);
                        popover.update(cx, |state, cx| {
                            if then_close {
                                state.dismiss(window, cx);
                            } else {
                                cx.changed();
                            }
                        });
                    })
                    .widget()
                };
                let mut head = Vec::new();
                if !choice.acp() {
                    head.push(row(
                        0,
                        ts!("agents.use_every_model"),
                        Some(ts!("agents.use_every_model_description")),
                        true,
                        true,
                        choice.whole(),
                    ));
                }
                if !left.is_empty() {
                    let all = added
                        .iter()
                        .cloned()
                        .chain(left.iter().map(|(id, _)| id.clone()))
                        .collect();
                    head.push(row(
                        1,
                        ts!("agents.add_all", count = left.len()),
                        None,
                        false,
                        false,
                        choice.only(all),
                    ));
                }
                let matching: Vec<Widget> = left
                    .iter()
                    .filter(|(_, name)| query.is_empty() || name.to_lowercase().contains(&query))
                    .enumerate()
                    .map(|(index, (id, name))| {
                        let mut ids = added.clone();
                        ids.push(id.clone());
                        row(
                            index + 2,
                            name.clone(),
                            (!choice.acp()).then(|| id.clone()),
                            false,
                            false,
                            choice.only(ids),
                        )
                    })
                    .collect();
                let none = matching.is_empty().then(|| {
                    crate::material::empty_row(
                        if left.is_empty() {
                            t!("agents.all_added")
                        } else {
                            t_if!(choice.acp(), "agents.no_match_agent", "agents.no_match")
                        },
                        cx,
                    )
                });
                kids!(vstack()
                    .width(crate::sizing::fit_viewport(
                        280.,
                        window.viewport_size().width,
                    )), ..search.as_ref().map(|search| {
                        block()
                            .pad_x(12.0)
                            .pad_top(8.0)
                            .pad_bottom(4.0)
                            .border_bottom(1.)
                            .border_color(cx.theme().border)
                            .child(
                                Input::new(search)
                                    .placeholder(t_if!(
                                        choice.acp(),
                                        "agents.search_agents",
                                        "agents.search"
                                    ))
                                    .appearance(false),
                            )
                    }), vstack().pad(4.0).gap(2.0).children(head), crate::material::faded_hairline(cx), kids!(vstack()
                            .id("control-agent-add-list")
                            .max_height(crate::sizing::fit_viewport(
                                260.,
                                window.viewport_size().height,
                            ))
                            .overflow_y_scroll()
                            .pad(4.0)
                            .gap(2.0), ..matching, ..none))
                    .widget()
            })
            .widget()
    }

    fn subagent_group(
        &mut self,
        compact: bool,
        cx: &mut ModelCx<Self>,
    ) -> impl crate::scene::IntoWidget {
        let subagents = self.store.read(cx).settings().subagents;
        let options = [
            (
                ChildApprovalMode::Orchestrator,
                "child-approval-orchestrator",
                "control.subagents.child_approval.orchestrator",
                "control.subagents.child_approval.orchestrator_description",
            ),
            (
                ChildApprovalMode::Auto,
                "child-approval-auto",
                "control.subagents.child_approval.auto",
                "control.subagents.child_approval.auto_description",
            ),
            (
                ChildApprovalMode::AlwaysAllow,
                "child-approval-always-allow",
                "control.subagents.child_approval.always_allow",
                "control.subagents.child_approval.always_allow_description",
            ),
            (
                ChildApprovalMode::Manual,
                "child-approval-manual",
                "control.subagents.child_approval.manual",
                "control.subagents.child_approval.manual_description",
            ),
        ]
        .into_iter()
        .map(|(mode, id, label, description)| {
            let page = cx.owner();
            RadioOption::new(id, tr!(label))
                .description(tr!(description))
                .when(mode == ChildApprovalMode::default(), |option| {
                    option.badge(crate::material::chip(t!("preset.default_badge"), cx))
                })
                .selected(mode == subagents.child_approval)
                .on_select(move |_, cx| {
                    page.update(cx, |page, cx| {
                        page.dispatch_settings(
                            move |store| {
                                store.patch_settings(SettingsPatch::OrchestrateChildApproval(mode))
                            },
                            cx,
                        )
                    })
                })
        })
        .collect::<Vec<_>>();
        let worktrees = self.bool_setting(
            ("child-worktrees", "reset-child-worktrees"),
            (
                t!("subagents.child_worktrees.title"),
                t!("subagents.child_worktrees.description"),
            ),
            (subagents.child_worktrees, false),
            cx,
            SettingsPatch::OrchestrateChildWorktrees,
        );
        kids!(
            vstack(),
            crate::material::group_caption(t!("subagents.section"), cx),
            kids!(
                crate::material::group(cx),
                crate::settings_rows::row_frame(compact, cx).child(
                    crate::settings_rows::row_labels(
                        t!("subagents.child_approval.title"),
                        None,
                        None,
                        compact,
                        cx,
                    ),
                ),
                RadioList::new("child-approval")
                    .compact(compact)
                    .options(options),
                crate::material::row_hairline(crate::material::CARD_INSET, cx,),
                worktrees
            ),
            crate::settings_rows::footnote(t!("subagents.footnote"), compact, cx,)
        )
    }

    fn control_activity_group(
        &self,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let state = match &self.control.activity {
            None => ActivityState::Loading,
            Some(Err(error)) => ActivityState::Failed(error.clone()),
            Some(Ok(page)) if !page.entries.is_empty() => ActivityState::Entries,
            Some(Ok(page)) if page.threads.is_empty() => ActivityState::Empty,
            Some(Ok(_)) => ActivityState::NoMatch,
        };
        let refresh = Button::new_dbg("control-activity-refresh")
            .ghost_xs()
            .icon(IconName::RefreshCw)
            .label(t!("settings.activity_refresh"))
            .disabled(self.control.activity_task.is_some())
            .on_activate(cx.handler(|this, _, _, cx| this.refresh_control_activity(cx)));
        let body = crate::motion::cross_fade(
            "control-activity",
            state,
            window,
            cx,
            |state, window, cx| {
                vstack()
                    .fill_width()
                    .children(self.control_activity_state(state.clone(), compact, window, cx))
                    .widget()
            },
        );
        kids!(
            vstack(),
            kids!(
                crate::scene::hstack().fill_width().items_end(),
                crate::material::group_caption(t!("settings.activity"), cx).grow(),
                block().pad_bottom(4.0).child(refresh)
            ),
            ..self.control_activity_filters(compact, cx),
            body,
            ..self.control_activity_more(cx),
            crate::settings_rows::footnote(t!("settings.activity_footnote"), compact, cx,)
        )
        .widget()
    }

    fn control_activity_filters(&self, compact: bool, cx: &mut ModelCx<Self>) -> Option<Widget> {
        let Some(Ok(page)) = &self.control.activity else {
            return None;
        };
        if page.threads.is_empty() {
            return None;
        }
        let filter = &self.control.activity_filter;
        let select = |key: &'static str, value, label: String, selected: bool| SelectRowOption {
            value,
            id: ss!("control-activity-{key}-{label}"),
            label: label.into(),
            description: None,
            selected,
        };
        let mut threads = vec![select(
            "thread",
            None,
            ts!("settings.activity_all_threads"),
            filter.thread_id.is_none(),
        )];
        threads.extend(page.threads.iter().map(|thread| {
            let title = if thread.title.is_empty() {
                ts!("settings.deleted_thread")
            } else {
                thread.title.clone()
            };
            let selected = filter.thread_id.as_ref() == Some(&thread.id);
            select("thread", Some(thread.id.clone()), title, selected)
        }));
        let mut kinds = vec![select(
            "kind",
            None,
            ts!("settings.activity_all_kinds"),
            filter.action.is_none(),
        )];
        kinds.extend(page.actions.iter().map(|action| {
            let selected = filter.action.as_ref() == Some(action);
            select(
                "kind",
                Some(action.clone()),
                crate::control::action_label(action),
                selected,
            )
        }));
        let selected = |options: &[SelectRowOption<Option<String>>]| -> SmolStr {
            options
                .iter()
                .find(|option| option.selected)
                .or(options.first())
                .map(|option| option.label.clone())
                .unwrap_or_default()
        };
        let row = |id: &'static str,
                   title: SmolStr,
                   options: Vec<SelectRowOption<Option<String>>>,
                   on_select: fn(&mut ControlActivityFilter, Option<String>)| {
            let page = cx.owner();
            crate::settings_rows::SelectRow::new(
                id,
                title,
                selected(&options),
                options,
                move |val, _, cx| {
                    page.update(cx, |page, cx| {
                        page.filter_control_activity(|f| on_select(f, val), cx)
                    })
                },
            )
            .render_with(
                crate::settings_rows::flip_row(&self.motion, id, compact),
                cx,
            )
        };
        let thread_row = row(
            "control-activity-thread",
            ts!("settings.activity_thread").into(),
            threads,
            |filter, val| filter.thread_id = val,
        );
        let kind_row = row(
            "control-activity-kind",
            ts!("settings.activity_kind").into(),
            kinds,
            |filter, val| filter.action = val,
        );
        Some(
            kids!(
                crate::material::group(cx).margin_bottom(12.0),
                thread_row,
                crate::material::row_hairline(crate::material::CARD_INSET, cx,),
                kind_row
            )
            .widget(),
        )
    }

    fn control_activity_more(&self, cx: &mut ModelCx<Self>) -> Option<Widget> {
        let Some(Ok(page)) = &self.control.activity else {
            return None;
        };
        (page.total as usize > page.entries.len()).then(|| {
            block()
                .pad_top(8.0)
                .horizontal()
                .justify_center()
                .child(
                    Button::new_dbg("control-activity-more")
                        .ghost_sm()
                        .label(t!("settings.activity_more"))
                        .disabled(self.control.activity_task.is_some())
                        .on_activate(cx.handler(|this, _, _, cx| {
                            this.control.activity_limit += ACTIVITY_PAGE;
                            this.refresh_control_activity(cx);
                        })),
                )
                .widget()
        })
    }

    fn control_activity_state(
        &self,
        state: ActivityState,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Vec<Widget> {
        let entries = match state.clone() {
            ActivityState::Loading => {
                return vec![
                    crate::material::group(cx)
                        .child(crate::material::empty_row(
                            t!("settings.activity_loading"),
                            cx,
                        ))
                        .widget(),
                ];
            }
            ActivityState::Failed(error) => {
                let row = crate::settings_rows::flip_row(
                    &self.motion,
                    "control-activity-failed",
                    compact,
                );
                let layout = row.row(
                    block()
                        .grow()
                        .text_secondary(compact, cx)
                        .child(t!("settings.activity_failed", error = error)),
                    Button::new("control-activity-retry")
                        .ghost_xs()
                        .label(t!("settings.activity_retry"))
                        .on_activate(
                            cx.handler(|this, _, _, cx| this.refresh_control_activity(cx)),
                        ),
                    cx,
                );
                return vec![
                    crate::material::group(cx)
                        .child(row.render(layout))
                        .widget(),
                ];
            }
            ActivityState::Entries => match &self.control.activity {
                Some(Ok(page)) if !page.entries.is_empty() => page.entries.clone(),
                _ => return Vec::new(),
            },
            ActivityState::Empty | ActivityState::NoMatch => {
                let message = t_if!(
                    state == ActivityState::Empty,
                    "settings.activity_empty",
                    "settings.activity_no_match"
                );
                return vec![
                    crate::material::group(cx)
                        .child(crate::material::empty_row(message, cx))
                        .widget(),
                ];
            }
        };
        let now =
            chrono::DateTime::from_timestamp_millis(self.store.read(cx).host_now_millis(cx) as i64)
                .unwrap_or_default()
                .with_timezone(&chrono::Local);
        let mut days: Vec<(ActivityDay, Vec<ControlActivityEntry>)> = Vec::new();
        for entry in entries {
            let day = ActivityDay::of(entry.at, &now);
            match days.last_mut() {
                Some((last, list)) if *last == day => list.push(entry),
                _ => days.push((day, vec![entry])),
            }
        }
        let held: std::collections::HashSet<String> = self
            .store
            .read(cx)
            .flat_sessions()
            .into_iter()
            .map(|meta| meta.id)
            .collect();
        let now_secs = self.store.read(cx).host_now_secs(cx);
        let store = self.store.clone();
        let mut groups = Vec::new();
        for (day, entries) in days {
            let mut seen = std::collections::HashMap::<String, usize>::new();
            let entries: Vec<(SmolStr, ControlActivityEntry)> = entries
                .into_iter()
                .map(|entry| {
                    let identity = format!(
                        "{}-{}-{}-{}-{}",
                        entry.at,
                        entry.target_thread_id,
                        entry.action.actor_thread_id,
                        entry.action.action,
                        entry.action.detail.as_deref().unwrap_or_default()
                    );
                    let count = seen.entry(identity.clone()).or_default();
                    *count += 1;
                    (ss!("{identity}-{count}"), entry)
                })
                .collect();
            let list = crate::settings_rows::grouped_keyed(
                ss!("control-activity-{day:?}"),
                entries,
                window,
                cx,
                |key, entry, _, cx| {
                    activity_row(
                        key,
                        entry,
                        held.contains(&entry.target_thread_id).then_some(&store),
                        now_secs,
                        compact,
                        cx,
                    )
                },
            );
            groups.push(
                kids!(
                    vstack().gap(4.0),
                    block()
                        .pad_left(crate::material::CARD_INSET)
                        .text_secondary(compact, cx)
                        .child(fade_text(day.label())),
                    crate::material::group(cx).child(list)
                )
                .widget(),
            );
        }
        vec![vstack().gap(12.0).children(groups).widget()]
    }
}

fn activity_row(
    key: &SmolStr,
    entry: &ControlActivityEntry,
    target_held: Option<&Model<crate::store::WorkspaceStore>>,
    now_secs: u64,
    compact: bool,
    cx: &ClientUi,
) -> Widget {
    let action = crate::control::action_label(&entry.action.action);
    let own = entry.action.actor_thread_id == entry.target_thread_id;
    let target = if entry.target_title.is_empty() {
        ts!("settings.deleted_thread")
    } else {
        entry.target_title.clone()
    };
    let mut first = crate::scene::hstack()
        .full_min()
        .gap(8.0)
        .text_body(compact, cx)
        .child(block().fixed().child(fade_text(action)));
    if !own {
        first = first.child(block().grow_clip().font_medium().child(fade_text(target)));
    } else {
        first = first.spacer();
    }
    first = first.child(block().fixed().text_secondary(compact, cx).child(fade_text(
        humanize_ago(now_secs.saturating_sub(entry.at / 1000)),
    )));
    let actor = crate::machines::actor_label(
        &entry.action.actor_title,
        entry.action.actor_machine.as_deref(),
        cx,
    );
    let by = if own {
        t!("settings.activity_self", actor = actor.as_str())
    } else {
        t!("settings.activity_by", actor = actor.as_str())
    }
    .into_owned();
    let detail = entry
        .action
        .detail
        .as_deref()
        .filter(|detail| !detail.is_empty())
        .filter(|_| crate::control::action_detail_readable(&entry.action.action));
    let second = crate::scene::hstack()
        .full_min()
        .gap(8.0)
        .text_secondary(compact, cx)
        .child(fade_box(match detail {
            Some(detail) => format!("{by} · {detail}"),
            None => by,
        }));
    let body = kids!(vstack().grow_min().gap(2.0), first, second);
    let selector = format!("control-activity-row-{key}");
    if let Some(store) = target_held.cloned() {
        let thread_id = entry.target_thread_id.clone();
        kids!(
            crate::material::accessible_clickable(
                crate::material::group_row(cx),
                ss!("control-activity-open-{key}"),
                Role::Button,
                SmolStr::from(entry.target_title.clone()),
                cx,
            )
            .test_id(move || selector.clone())
            .pointer(),
            crate::material::row_hover(0., cx),
            body
        )
        .on_activate(move |_, window, cx| {
            crate::shell::open_thread(&store, thread_id.clone(), window, cx)
        })
        .widget()
    } else {
        crate::material::group_row(cx)
            .test_id(move || selector.clone())
            .child(body)
            .widget()
    }
}
