use crate::ui_prelude::*;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::store::{StoreChange, TopicKind, WorkspaceStore};
use crate::time::humanize_ago;
use crate::widgets::Chevron;
use crate::widgets::input::{InputEvent, InputState, Textarea, TextareaState};
use crate::window_state::{Destination, WindowState};
use gpui::{EventEmitter, Role, Subscription};
use gpui_base::StyledExt as _;

use tcode_core::collaboration::{
    Collaboration, CollaborationKind, ModelGuide, ModelRef, PlanTemplate, Templates,
};
use tcode_protocol::CommandResponse;

use crate::provider_card::profile_glyph;

crate::tr_scope!("collaborations.");

mod guide;
mod plan;

use guide::GuideEditor;
use plan::{PlanEvent, PlanPage, SaveBar};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PlanTarget {
    Existing(String),
    Blank(CollaborationKind),
    Template(String),
}

const SWARM: &str = "swarm";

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

fn guide_models(store: &WorkspaceStore) -> Vec<(ModelRef, Option<ModelRef>)> {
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
    models
}

fn plan_name(plan: &PlanTemplate) -> String {
    if plan.name.trim().is_empty() {
        plan.id.clone()
    } else {
        plan.name.clone()
    }
}

fn plan_hint(plan: &PlanTemplate) -> Option<SharedString> {
    (plan.id == SWARM).then(|| t!("templates.swarm_hint").into())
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

fn menu_row(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    compact: bool,
    cx: &App,
) -> crate::material::Clickable<gpui::Div> {
    let label = label.into();
    crate::material::accessible_clickable(
        crate::material::menu_item_frame(compact, crate::material::ItemFill::Hover, cx),
        id,
        Role::MenuItem,
        label.clone(),
        cx,
    )
    .w_full()
    .text_body(compact, cx)
    .cursor_pointer()
    .child(label)
}

fn starter_row(
    selector: &'static str,
    title: impl Into<SharedString>,
    hint: Option<SharedString>,
    template: bool,
    compact: bool,
    cx: &App,
    open: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let title = title.into();
    kids!(
        crate::material::accessible_clickable(
            crate::material::group_row(cx),
            selector,
            Role::Button,
            title.clone(),
            cx,
        )
        .dbg(selector)
        .relative()
        .cursor_pointer(),
        crate::material::row_hover(px(0.), cx),
        crate::settings_rows::row_labels(
            title,
            hint,
            template.then(|| {
                div()
                    .pl_2()
                    .child(crate::material::chip(t!("templates.section"), cx))
                    .into_any_element()
            }),
            compact,
            cx,
        ),
        crate::muted_icon(IconName::ChevronRight, cx)
    )
    .on_click(move |_, window, cx| open(window, cx))
    .into_any_element()
}

pub(crate) fn swarm_row(
    compact: bool,
    cx: &App,
    open: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    starter_row(
        "collaboration-swarm",
        t!("templates.swarm"),
        Some(t!("templates.swarm_hint").into()),
        true,
        compact,
        cx,
        open,
    )
}

pub(crate) fn open_plan(store: &Entity<WorkspaceStore>, target: PlanTarget, cx: &mut App) {
    crate::shell::open_collaboration(store.read(cx).host_key(), target, cx);
}

pub(crate) fn open_swarm(store: &Entity<WorkspaceStore>, cx: &mut App) {
    open_plan(store, PlanTarget::Template(SWARM.into()), cx);
}

fn research(
    store: &Entity<WorkspaceStore>,
    model: ModelRef,
    lead: ModelRef,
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
            store.update(cx, |store, cx| {
                store.append_to_composer(thread_id.clone(), request, cx);
                store.show_thread(thread_id, cx);
            });
        }
        Ok(_) => {}
        Err(error) => window.notify_error(error.message, cx),
    });
}

pub(crate) enum PanelEvent {
    Navigated,
}

enum Shown {
    List,
    Plan(Entity<PlanPage>),
    Guides,
}

struct Held {
    page: Entity<PlanPage>,
    bar: Entity<SaveBar>,
    _events: Subscription,
}

pub struct CollaborationsPanel {
    store: Entity<WorkspaceStore>,
    window_state: Entity<WindowState>,
    templates: Option<Templates>,
    shown: Shown,
    held: Vec<Held>,
    guides: HashMap<ModelRef, Entity<GuideEditor>>,
    open_guides: HashSet<ModelRef>,
    requested: Option<PlanTarget>,
    motion: crate::motion::owned::Owned,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for CollaborationsPanel {}

impl CollaborationsPanel {
    pub fn new(
        store: Entity<WorkspaceStore>,
        window_state: Entity<WindowState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![cx.subscribe(&store, |_, _, change: &StoreChange, cx| {
            if matches!(change.topic, TopicKind::Settings | TopicKind::Providers) {
                cx.notify();
            }
        })];
        let mut panel = Self {
            store,
            window_state,
            templates: None,
            shown: Shown::List,
            held: Vec::new(),
            guides: HashMap::new(),
            open_guides: HashSet::new(),
            requested: None,
            motion: Default::default(),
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
                    for held in &this.held {
                        let templates = templates.clone();
                        held.page
                            .update(cx, |page, cx| page.set_templates(templates, cx));
                    }
                    this.templates = Some(templates);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn refresh_templates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let refreshed = self
            .store
            .update(cx, |store, cx| store.refresh_collaboration_templates(cx));
        cx.spawn_in_then(
            window,
            refreshed,
            move |this, refreshed, window, cx| match refreshed {
                Ok(_) => this.load_templates(window, cx),
                Err(error) => window.notify_error(error.message, cx),
            },
        );
    }

    fn templates(&self) -> Templates {
        self.templates.clone().unwrap_or_else(Templates::bundled)
    }

    pub(crate) fn request(&mut self, target: PlanTarget, cx: &mut Context<Self>) {
        self.requested = Some(target);
        cx.notify();
    }

    pub(crate) fn showing_page(&self) -> bool {
        !matches!(self.shown, Shown::List)
    }

    pub(crate) fn page_title(&self, cx: &App) -> Option<SharedString> {
        match &self.shown {
            Shown::List => None,
            Shown::Plan(page) => Some(page.read(cx).title(cx).into()),
            Shown::Guides => Some(t!("guide.title").into()),
        }
    }

    pub(crate) fn footer(&self) -> Option<gpui::AnyView> {
        let Shown::Plan(page) = &self.shown else {
            return None;
        };
        self.held
            .iter()
            .find(|held| &held.page == page)
            .map(|held| held.bar.clone().into())
    }

    fn hold(
        &mut self,
        target: PlanTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<PlanPage> {
        let (store, templates) = (self.store.clone(), self.templates());
        let page = cx.new(|cx| PlanPage::new(store, target, templates, window, cx));
        let events = cx.subscribe_in(
            &page,
            window,
            |panel, page, event: &PlanEvent, window, cx| match event {
                PlanEvent::Back => panel.leave(cx),
                PlanEvent::Reopen => panel.reopen(page, window, cx),
                PlanEvent::Gone => {
                    let shown = matches!(&panel.shown, Shown::Plan(shown) if shown == page);
                    panel.held.retain(|held| &held.page != page);
                    if shown {
                        panel.leave(cx);
                    }
                    cx.notify();
                }
            },
        );
        self.held.push(Held {
            bar: cx.new(|cx| SaveBar::new(page.clone(), cx)),
            page: page.clone(),
            _events: events,
        });
        page
    }

    fn open(&mut self, target: PlanTarget, window: &mut Window, cx: &mut Context<Self>) {
        let held = match &target {
            PlanTarget::Existing(id) => self
                .held
                .iter()
                .find(|held| held.page.read(cx).id() == id)
                .map(|held| held.page.clone()),
            PlanTarget::Blank(_) | PlanTarget::Template(_) => None,
        };
        let page = held.unwrap_or_else(|| self.hold(target, window, cx));
        self.show(Shown::Plan(page), cx);
    }

    fn reopen(&mut self, page: &Entity<PlanPage>, window: &mut Window, cx: &mut Context<Self>) {
        let shown = matches!(&self.shown, Shown::Plan(shown) if shown == page);
        let target = page.read(cx).origin();
        self.held.retain(|held| &held.page != page);
        let fresh = self.hold(target, window, cx);
        if shown {
            self.shown = Shown::Plan(fresh);
        } else {
            self.prune(cx);
        }
        cx.notify();
    }

    fn show(&mut self, shown: Shown, cx: &mut Context<Self>) {
        self.shown = shown;
        self.prune(cx);
        self.window_state.update(cx, |state, cx| {
            if state.compact {
                state.go(Destination::SettingsCollaboration, cx);
            }
        });
        cx.emit(PanelEvent::Navigated);
        cx.notify();
    }

    pub(crate) fn leave(&mut self, cx: &mut Context<Self>) {
        if !self.showing_page() {
            return;
        }
        self.shown = Shown::List;
        self.prune(cx);
        self.window_state.update(cx, |state, cx| {
            if state.compact && state.destination() == Destination::SettingsCollaboration {
                state.back(cx);
            }
        });
        cx.emit(PanelEvent::Navigated);
        cx.notify();
    }

    fn prune(&mut self, cx: &App) {
        let shown = match &self.shown {
            Shown::Plan(page) => Some(page.clone()),
            Shown::List | Shown::Guides => None,
        };
        self.held
            .retain(|held| Some(&held.page) == shown.as_ref() || held.page.read(cx).dirty(cx));
    }

    fn new_menu(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let panel = cx.entity();
        crate::material::overlay_popover("collaboration-new-menu", cx)
            .anchor(gpui::Anchor::TopRight)
            .trigger(
                Button::new_dbg("collaboration-new")
                    .outline_sm()
                    .touch(compact)
                    .icon(IconName::Plus)
                    .label(t!("new")),
            )
            .content(move |_, window, cx| {
                let popover = cx.entity();
                let choice =
                    |selector: String,
                     title: SharedString,
                     hint: Option<SharedString>,
                     target: PlanTarget,
                     cx: &mut Context<gpui_base::PopoverState>| {
                        let (panel, popover) = (panel.clone(), popover.clone());
                        kids!(
                            crate::material::accessible_clickable(
                                crate::material::menu_item_frame(
                                    compact,
                                    crate::material::ItemFill::Hover,
                                    cx,
                                ),
                                SharedString::from(selector.clone()),
                                Role::MenuItem,
                                title.clone(),
                                cx,
                            )
                            .dbg(selector)
                            .w_full()
                            .cursor_pointer(),
                            kids!(
                                v_flex().w_full().gap_0p5(),
                                div().text_body(compact, cx).child(title),
                                ..hint.map(|hint| crate::typography::secondary(hint, compact, cx))
                            )
                        )
                        .on_click(move |_, window, cx| {
                            popover.update(cx, |state, cx| state.dismiss(window, cx));
                            let target = target.clone();
                            panel.update(cx, |panel, cx| panel.open(target, window, cx));
                        })
                        .into_any_element()
                    };
                let (dual, templates) = {
                    let panel = panel.read(cx);
                    (
                        panel
                            .store
                            .read(cx)
                            .host_takes(tcode_protocol::BuildVersion::takes_dual),
                        panel.templates(),
                    )
                };
                let mut rows = vec![choice(
                    "collaboration-new-team".into(),
                    t!("kind.team_plan").into(),
                    Some(t!("kind.team_hint").into()),
                    PlanTarget::Blank(CollaborationKind::Team),
                    cx,
                )];
                if dual {
                    rows.push(choice(
                        "collaboration-new-dual".into(),
                        t!("kind.dual_plan").into(),
                        Some(t!("kind.dual_hint").into()),
                        PlanTarget::Blank(CollaborationKind::Dual),
                        cx,
                    ));
                }
                let plans: Vec<AnyElement> = templates
                    .plans
                    .iter()
                    .map(|plan| {
                        choice(
                            format!("collaboration-plan-{}", plan.id),
                            plan_name(plan).into(),
                            plan_hint(plan),
                            PlanTarget::Template(plan.id.clone()),
                            cx,
                        )
                    })
                    .collect();
                let refresh = {
                    let (panel, popover) = (panel.clone(), popover.clone());
                    kids!(
                        h_flex().w_full().gap_2().items_center().px_2().py_1(),
                        div().grow_min().text_caption(cx).child(t!(
                            "templates.updated",
                            date = templates.updated_at.as_str()
                        )),
                        Button::new_dbg("collaboration-templates-refresh")
                            .ghost_xs()
                            .label(t!("templates.refresh"))
                            .on_click(move |_, window, cx| {
                                popover.update(cx, |state, cx| state.dismiss(window, cx));
                                panel.update(cx, |panel, cx| panel.refresh_templates(window, cx));
                            })
                    )
                };
                kids!(
                    v_flex()
                        .w(crate::sizing::fit_viewport(
                            340.,
                            window.viewport_size().width,
                        ))
                        .p_1()
                        .gap_0p5()
                        .text_body(compact, cx),
                    ..rows,
                    crate::material::row_hairline(px(0.), cx).py_1(),
                    if !plans.is_empty() => div()
                        .px_2()
                        .pt_1()
                        .text_caption(cx)
                        .child(t!("templates.section")),
                    ..plans,
                    refresh
                )
            })
            .into_any_element()
    }

    fn starters(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let panel = cx.entity();
        let opens = |target: PlanTarget| {
            let panel = panel.clone();
            move |window: &mut Window, cx: &mut App| {
                let target = target.clone();
                panel.update(cx, |panel, cx| panel.open(target, window, cx));
            }
        };
        let mut rows = vec![starter_row(
            "collaboration-new-team",
            t!("kind.team_plan"),
            Some(t!("kind.team_hint").into()),
            false,
            compact,
            cx,
            opens(PlanTarget::Blank(CollaborationKind::Team)),
        )];
        if self
            .store
            .read(cx)
            .host_takes(tcode_protocol::BuildVersion::takes_dual)
        {
            rows.push(starter_row(
                "collaboration-new-dual",
                t!("kind.dual_plan"),
                Some(t!("kind.dual_hint").into()),
                false,
                compact,
                cx,
                opens(PlanTarget::Blank(CollaborationKind::Dual)),
            ));
        }
        rows.push(swarm_row(
            compact,
            cx,
            opens(PlanTarget::Template(SWARM.into())),
        ));
        crate::material::grouped(rows, cx).into_any_element()
    }

    fn plan_row(
        &self,
        selector: String,
        name: String,
        kind: CollaborationKind,
        marks: (bool, bool),
        detail: AnyElement,
        cx: &mut Context<Self>,
    ) -> crate::material::Clickable<gpui::Div> {
        let compact = self.window_state.read(cx).compact;
        let (favorite, unsaved) = marks;
        kids!(
            crate::material::accessible_clickable(
                h_flex()
                    .w_full()
                    .px(px(crate::material::CARD_INSET))
                    .py(px(12.))
                    .gap_2()
                    .items_center(),
                SharedString::from(selector.clone()),
                Role::Button,
                SharedString::from(name.clone()),
                cx,
            )
            .dbg(selector)
            .cursor_pointer()
            .relative(),
            crate::material::row_hover(px(0.), cx),
            kids!(
                v_flex().grow_min().gap_sm(cx),
                kids!(
                    h_flex().w_full().gap_2().items_center(),
                    div()
                        .min_w_0()
                        .text_body(compact, cx)
                        .font_medium()
                        .child(fade_text(name)),
                    div().flex_none().child(crate::material::chip(
                        t_if!(kind == CollaborationKind::Dual, "kind.dual", "kind.team"),
                        cx,
                    )),
                    if favorite => Icon::new(IconName::StarFill)
                        .text_color(cx.theme().muted_foreground),
                    if unsaved => div().flex_none().child(crate::material::status_chip(
                        crate::material::StatusTone::Warning,
                        t!("unsaved_mark"),
                        cx,
                    ))
                ),
                detail
            ),
            crate::muted_icon(IconName::ChevronRight, cx)
        )
    }

    fn plans(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let store = self.store.read(cx);
        let settings = store.settings_ref();
        let collaborations = settings.collaborations.clone();
        let needs_control = !settings.control.enabled;
        let dirty: HashSet<String> = self
            .held
            .iter()
            .filter(|held| held.page.read(cx).dirty(cx))
            .map(|held| held.page.read(cx).id().to_owned())
            .collect();
        let drafts: Vec<Entity<PlanPage>> = self
            .held
            .iter()
            .filter(|held| !held.page.read(cx).created())
            .map(|held| held.page.clone())
            .collect();
        let mut rows: Vec<AnyElement> = drafts
            .into_iter()
            .map(|page| {
                let (name, kind, id) = {
                    let page = page.read(cx);
                    (page.title(cx), page.kind(), page.id().to_owned())
                };
                self.plan_row(
                    format!("collaboration-draft-{id}"),
                    name,
                    kind,
                    (false, true),
                    crate::typography::secondary(t!("uncreated"), compact, cx).into_any_element(),
                    cx,
                )
                .on_click(
                    cx.listener(move |this, _, _, cx| this.show(Shown::Plan(page.clone()), cx)),
                )
                .into_any_element()
            })
            .collect();
        rows.extend(collaborations.iter().map(|collaboration| {
            let name = if collaboration.name.trim().is_empty() {
                ts!("unnamed")
            } else {
                collaboration.name.clone()
            };
            let store = self.store.read(cx);
            let dual = collaboration.is_dual();
            let flow = kids!(
                h_flex().w_full().flex_wrap().gap_1p5().items_center(),
                model_pill(store, &collaboration.lead, true, compact, cx),
                (if collaboration.members.is_empty() {
                    crate::typography::secondary(t!("members.none_short"), compact, cx)
                        .into_any_element()
                } else {
                    crate::muted_icon(
                        if dual {
                            IconName::ArrowRightLeft
                        } else {
                            IconName::ArrowRight
                        },
                        cx,
                    )
                    .into_any_element()
                }),
                ..collaboration.members.iter().map(|member| model_pill(
                    store,
                    &member.model,
                    false,
                    compact,
                    cx
                ))
            );
            let detail = kids!(
                v_flex().w_full().gap_sm(cx),
                flow,
                if needs_control && !dual => div()
                    .text_secondary(compact, cx)
                    .text_color(crate::material::StatusTone::Warning.foreground(cx))
                    .child(t!("needs_control_short"))
            )
            .into_any_element();
            let id = collaboration.id.clone();
            self.plan_row(
                format!("collaboration-row-{}", collaboration.id),
                name,
                if dual {
                    CollaborationKind::Dual
                } else {
                    CollaborationKind::Team
                },
                (collaboration.favorite, dirty.contains(&collaboration.id)),
                detail,
                cx,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open(PlanTarget::Existing(id.clone()), window, cx)
            }))
            .into_any_element()
        }));
        let empty = rows.is_empty();
        let body = if empty {
            self.starters(compact, cx)
        } else {
            crate::material::grouped(rows, cx).into_any_element()
        };
        kids!(
            v_flex().w_full(),
            kids!(
                h_flex().w_full().items_end().gap_2(),
                crate::material::group_caption(t!("section"), cx).flex_1(),
                if !empty => div().pb_1().child(self.new_menu(compact, cx))
            ),
            body,
            crate::settings_rows::footnote(t!("footnote"), compact, cx)
        )
        .into_any_element()
    }

    fn guides_entry(&self, compact: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = self.store.read(cx);
        let models = guide_models(store);
        if models.is_empty() {
            return None;
        }
        let written = models
            .iter()
            .filter(|(model, _)| {
                store
                    .settings_ref()
                    .model_guide(model)
                    .is_some_and(|guide| !guide.text.trim().is_empty())
            })
            .count();
        let title = t!("guide.title");
        Some(
            crate::material::group(cx)
                .child(
                    kids!(
                        crate::material::accessible_clickable(
                            crate::material::group_row(cx),
                            "collaboration-guides",
                            Role::Button,
                            title.clone(),
                            cx,
                        )
                        .dbg("collaboration-guides")
                        .relative()
                        .cursor_pointer(),
                        crate::material::row_hover(px(0.), cx),
                        crate::settings_rows::row_labels(
                            title,
                            Some(t!("guide.entry", written = written, count = models.len()).into()),
                            None,
                            compact,
                            cx,
                        ),
                        crate::muted_icon(IconName::ChevronRight, cx)
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.show(Shown::Guides, cx))),
                )
                .into_any_element(),
        )
    }

    fn list(&mut self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        kids!(
            v_flex()
                .w_full()
                .gap(crate::material::section_gap(cx))
                .dbg("collaboration-list"),
            self.plans(compact, cx),
            ..self.guides_entry(compact, cx)
        )
        .into_any_element()
    }

    pub(crate) fn render_list(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = crate::window_seam::window_is_compact(window, cx);
        self.list(compact, cx)
    }

    fn guides_page(
        &mut self,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let models = guide_models(self.store.read(cx));
        for (model, lead) in &models {
            if !self.open_guides.contains(model) {
                continue;
            }
            let editor = self.guides.entry(model.clone()).or_insert_with(|| {
                let (store, model, lead) = (self.store.clone(), model.clone(), lead.clone());
                cx.new(|cx| GuideEditor::new(store, model, lead, window, cx))
            });
            if &editor.read(cx).lead != lead {
                let lead = lead.clone();
                editor.update(cx, |editor, cx| {
                    editor.lead = lead;
                    cx.notify();
                });
            }
        }
        let spacing = cx.theme().tokens.spacing;
        let store = self.store.read(cx);
        let now_secs = store.host_now_secs(cx);
        let rows: Vec<AnyElement> = models
            .iter()
            .enumerate()
            .map(|(index, (model, _))| {
                let open = self.open_guides.contains(model);
                let chevron = Chevron::owned_icon(
                    &self.motion,
                    ss!("collaboration-guide-chevron-{index}"),
                    open,
                    window,
                    cx,
                )
                .text_color(cx.theme().muted_foreground);
                let store = self.store.read(cx);
                let guide = store.settings_ref().model_guide(model).cloned();
                let name = model_name(store, model);
                let toggled = model.clone();
                let toggle = kids!(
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
                    chevron,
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
                    guide_state(guide.as_ref(), now_secs, compact, cx)
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.open_guides.remove(&toggled) {
                        this.open_guides.insert(toggled.clone());
                    }
                    cx.notify();
                }));
                let editor = self.guides.get(model).cloned();
                let body = self.motion.fold_if(
                    ss!("collaboration-guide-body-{index}"),
                    open,
                    window,
                    cx,
                    |_, _| {
                        div()
                            .w_full()
                            .px(px(crate::material::CARD_INSET))
                            .pb(spacing.md)
                            .children(editor)
                    },
                );
                kids!(v_flex().w_full(), toggle, ..body).into_any_element()
            })
            .collect();
        let body = if rows.is_empty() {
            crate::material::group(cx)
                .child(crate::material::empty_row(t!("guide.empty"), cx))
                .into_any_element()
        } else {
            crate::material::grouped(rows, cx).into_any_element()
        };
        let heading = (!compact).then(|| {
            kids!(
                v_flex().w_full().gap_1().items_start(),
                crate::typography::secondary(
                    Button::new_dbg("collaboration-back")
                        .ghost_xs()
                        .icon(IconName::ChevronLeft)
                        .label(t!("title"))
                        .on_click(cx.listener(|this, _, _, cx| this.leave(cx))),
                    false,
                    cx,
                ),
                crate::typography::title(t!("guide.title"), cx)
            )
        });
        kids!(
            v_flex()
                .w_full()
                .gap(spacing.lg)
                .dbg("collaboration-guides-page"),
            ..heading,
            kids!(
                v_flex().w_full(),
                body,
                crate::settings_rows::footnote(t!("guide.footnote"), compact, cx)
            )
        )
        .into_any_element()
    }
}

impl Render for CollaborationsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(target) = self.requested.take() {
            self.open(target, window, cx);
        }
        let compact = crate::window_seam::window_is_compact(window, cx);
        let (key, content) = match &self.shown {
            Shown::List => (0, self.list(compact, cx)),
            Shown::Plan(page) => (
                page.entity_id().as_u64() + 2,
                page.clone().into_any_element(),
            ),
            Shown::Guides => (1, self.guides_page(compact, window, cx)),
        };
        let frame = v_flex().w_full().text_body(compact, cx).child(content);
        if compact {
            return frame.into_any_element();
        }
        let entering = self.motion.entered("collaboration-shown", key, window, cx);
        frame.opacity(entering).into_any_element()
    }
}

#[cfg(test)]
mod tests;
