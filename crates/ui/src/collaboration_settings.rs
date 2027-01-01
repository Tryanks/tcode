use crate::ui_prelude::*;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::scene::Decorate as _;
use crate::session::{Emits, Subscription};
use crate::store::{StoreChange, TopicKind, WorkspaceStore};
use crate::time::humanize_ago;
use crate::widgets::Chevron;
use crate::widgets::input::{InputEvent, InputState, Textarea, TextareaState};
use crate::window_state::{Destination, WindowState};
use fuju::Role;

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
    cx: &ClientUi,
) -> crate::scene::Block {
    kids!(
        crate::material::badge_pill(lead, compact, cx)
            .pad_left(8.)
            .pad_right(10.),
        profile_glyph(store, model.provider, model.profile_id.as_deref()),
        model_name(store, model)
    )
}

fn guide_state(
    guide: Option<&ModelGuide>,
    now_secs: u64,
    compact: bool,
    cx: &ClientUi,
) -> crate::scene::Block {
    let line = block().fixed().text_secondary(compact, cx);
    match guide {
        Some(guide) if !guide.text.trim().is_empty() => match guide.researched_at {
            Some(at) => line.ink(cx.theme().success_foreground).child(t!(
                "guide.researched",
                ago = humanize_ago(now_secs.saturating_sub(at))
            )),
            None => line
                .ink(cx.theme().success_foreground)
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

fn plan_hint(plan: &PlanTemplate) -> Option<SmolStr> {
    (plan.id == SWARM).then(|| t!("templates.swarm_hint").into())
}

fn menu_label(label: impl Into<SmolStr>, cx: &ClientUi) -> crate::scene::Block {
    kids!(
        hstack()
            .items_center()
            .gap(4.0)
            .text_secondary(false, cx)
            .fg(cx),
        label.into(),
        crate::muted_icon(IconName::ChevronDown, cx)
    )
}

fn menu_row(
    id: impl Into<crate::scene::ViewKey>,
    label: impl Into<SmolStr>,
    compact: bool,
    cx: &ClientUi,
) -> crate::scene::Block {
    let label = label.into();
    crate::material::accessible_clickable(
        crate::material::menu_item_frame(compact, crate::material::ItemFill::Hover, cx),
        id,
        Role::MenuItem,
        label.clone(),
        cx,
    )
    .fill_width()
    .text_body(compact, cx)
    .pointer()
    .child(label)
}

fn starter_row(
    selector: &'static str,
    title: impl Into<SmolStr>,
    hint: Option<SmolStr>,
    template: bool,
    compact: bool,
    cx: &ClientUi,
    open: impl Fn(&mut Surface, &mut ClientUi) + 'static,
) -> Widget {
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
        .pointer(),
        crate::material::row_hover(0., cx),
        crate::settings_rows::row_labels(
            title,
            hint,
            template.then(|| {
                block()
                    .pad_left(8.0)
                    .child(crate::material::chip(t!("templates.section"), cx))
                    .widget()
            }),
            compact,
            cx,
        ),
        crate::muted_icon(IconName::ChevronRight, cx)
    )
    .on_activate(move |_, window, cx| open(window, cx))
    .widget()
}

pub(crate) fn swarm_row(
    compact: bool,
    cx: &ClientUi,
    open: impl Fn(&mut Surface, &mut ClientUi) + 'static,
) -> Widget {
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

pub(crate) fn open_plan(store: &Model<WorkspaceStore>, target: PlanTarget, cx: &mut ClientUi) {
    crate::shell::open_collaboration(store.read(cx).host_key(), target, cx);
}

pub(crate) fn open_swarm(store: &Model<WorkspaceStore>, cx: &mut ClientUi) {
    open_plan(store, PlanTarget::Template(SWARM.into()), cx);
}

fn research(
    store: &Model<WorkspaceStore>,
    model: ModelRef,
    lead: ModelRef,
    window: &mut Surface,
    cx: &mut ClientUi,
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
    Plan(Model<PlanPage>),
    Guides,
}

struct Held {
    page: Model<PlanPage>,
    bar: Model<SaveBar>,
    _events: Subscription,
}

pub struct CollaborationsPanel {
    store: Model<WorkspaceStore>,
    window_state: Model<WindowState>,
    templates: Option<Templates>,
    shown: Shown,
    held: Vec<Held>,
    guides: HashMap<ModelRef, Model<GuideEditor>>,
    open_guides: HashSet<ModelRef>,
    requested: Option<PlanTarget>,
    motion: crate::motion::owned::Owned,
    _subscriptions: Vec<Subscription>,
}

impl Emits<PanelEvent> for CollaborationsPanel {}

impl CollaborationsPanel {
    pub fn new(
        store: Model<WorkspaceStore>,
        window_state: Model<WindowState>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let subscriptions = vec![cx.subscribe(&store, |_, _, change: &StoreChange, cx| {
            if matches!(change.topic, TopicKind::Settings | TopicKind::Providers) {
                cx.changed();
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

    fn load_templates(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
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
                    cx.changed();
                }
            });
        })
        .detach();
    }

    fn refresh_templates(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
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

    pub(crate) fn request(&mut self, target: PlanTarget, cx: &mut ModelCx<Self>) {
        self.requested = Some(target);
        cx.changed();
    }

    pub(crate) fn showing_page(&self) -> bool {
        !matches!(self.shown, Shown::List)
    }

    pub(crate) fn page_title(&self, cx: &ClientUi) -> Option<SmolStr> {
        match &self.shown {
            Shown::List => None,
            Shown::Plan(page) => Some(page.read(cx).title(cx).into()),
            Shown::Guides => Some(t!("guide.title").into()),
        }
    }

    pub(crate) fn footer(&self) -> Option<Widget> {
        let Shown::Plan(page) = &self.shown else {
            return None;
        };
        self.held
            .iter()
            .find(|held| &held.page == page)
            .map(|held| held.bar.clone().widget())
    }

    fn hold(
        &mut self,
        target: PlanTarget,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Model<PlanPage> {
        let (store, templates) = (self.store.clone(), self.templates());
        let page = cx.model(|cx| PlanPage::new(store, target, templates, window, cx));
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
                    cx.changed();
                }
            },
        );
        self.held.push(Held {
            bar: cx.model(|cx| SaveBar::new(page.clone(), cx)),
            page: page.clone(),
            _events: events,
        });
        page
    }

    fn open(&mut self, target: PlanTarget, window: &mut Surface, cx: &mut ModelCx<Self>) {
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

    fn reopen(&mut self, page: &Model<PlanPage>, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let shown = matches!(&self.shown, Shown::Plan(shown) if shown == page);
        let target = page.read(cx).origin();
        self.held.retain(|held| &held.page != page);
        let fresh = self.hold(target, window, cx);
        if shown {
            self.shown = Shown::Plan(fresh);
        } else {
            self.prune(cx);
        }
        cx.changed();
    }

    fn show(&mut self, shown: Shown, cx: &mut ModelCx<Self>) {
        self.shown = shown;
        self.prune(cx);
        self.window_state.update(cx, |state, cx| {
            if state.compact {
                state.go(Destination::SettingsCollaboration, cx);
            }
        });
        cx.emit(PanelEvent::Navigated);
        cx.changed();
    }

    pub(crate) fn leave(&mut self, cx: &mut ModelCx<Self>) {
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
        cx.changed();
    }

    fn prune(&mut self, cx: &ClientUi) {
        let shown = match &self.shown {
            Shown::Plan(page) => Some(page.clone()),
            Shown::List | Shown::Guides => None,
        };
        self.held
            .retain(|held| Some(&held.page) == shown.as_ref() || held.page.read(cx).dirty(cx));
    }

    fn new_menu(&self, compact: bool, cx: &mut ModelCx<Self>) -> Widget {
        let panel = cx.owner();
        crate::material::overlay_popover("collaboration-new-menu", cx)
            .anchor(crate::scene::Anchor::TopRight)
            .trigger(
                Button::new_dbg("collaboration-new")
                    .outline_sm()
                    .touch(compact)
                    .icon(IconName::Plus)
                    .label(t!("new")),
            )
            .content(move |_, window, cx| {
                let popover = cx.owner();
                let choice =
                    |selector: String,
                     title: SmolStr,
                     hint: Option<SmolStr>,
                     target: PlanTarget,
                     cx: &mut ModelCx<crate::widgets::popover::PopoverState>| {
                        let (panel, popover) = (panel.clone(), popover.clone());
                        kids!(
                            crate::material::accessible_clickable(
                                crate::material::menu_item_frame(
                                    compact,
                                    crate::material::ItemFill::Hover,
                                    cx,
                                ),
                                SmolStr::from(selector.clone()),
                                Role::MenuItem,
                                title.clone(),
                                cx,
                            )
                            .dbg(selector)
                            .fill_width()
                            .pointer(),
                            kids!(
                                vstack().fill_width().gap(2.0),
                                block().text_body(compact, cx).child(title),
                                ..hint.map(|hint| crate::typography::secondary(hint, compact, cx))
                            )
                        )
                        .on_activate(move |_, window, cx| {
                            popover.update(cx, |state, cx| state.dismiss(window, cx));
                            let target = target.clone();
                            panel.update(cx, |panel, cx| panel.open(target, window, cx));
                        })
                        .widget()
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
                let plans: Vec<Widget> = templates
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
                        hstack()
                            .fill_width()
                            .gap(8.0)
                            .items_center()
                            .pad_x(8.0)
                            .pad_y(4.0),
                        block().grow_min().text_caption(cx).child(t!(
                            "templates.updated",
                            date = templates.updated_at.as_str()
                        )),
                        Button::new_dbg("collaboration-templates-refresh")
                            .ghost_xs()
                            .label(t!("templates.refresh"))
                            .on_activate(move |_, window, cx| {
                                popover.update(cx, |state, cx| state.dismiss(window, cx));
                                panel.update(cx, |panel, cx| panel.refresh_templates(window, cx));
                            })
                    )
                };
                kids!(
                    vstack()
                        .width(crate::sizing::fit_viewport(
                            340.,
                            window.viewport_size().width,
                        ))
                        .pad(4.0)
                        .gap(2.0)
                        .text_body(compact, cx),
                    ..rows,
                    crate::material::row_hairline(0., cx).pad_y(4.0),
                    if !plans.is_empty() => block()
                        .pad_x(8.0)
                        .pad_top(4.0)
                        .text_caption(cx)
                        .child(t!("templates.section")),
                    ..plans,
                    refresh
                )
            })
            .widget()
    }

    fn starters(&self, compact: bool, cx: &mut ModelCx<Self>) -> Widget {
        let panel = cx.owner();
        let opens = |target: PlanTarget| {
            let panel = panel.clone();
            move |window: &mut Surface, cx: &mut ClientUi| {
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
        crate::material::grouped(rows, cx).widget()
    }

    fn plan_row(
        &self,
        selector: String,
        name: String,
        kind: CollaborationKind,
        marks: (bool, bool),
        detail: Widget,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let compact = self.window_state.read(cx).compact;
        let (favorite, unsaved) = marks;
        kids!(
            crate::material::accessible_clickable(
                hstack()
                    .fill_width()
                    .pad_x(crate::material::CARD_INSET)
                    .pad_y(12.)
                    .gap(8.0)
                    .items_center(),
                SmolStr::from(selector.clone()),
                Role::Button,
                SmolStr::from(name.clone()),
                cx,
            )
            .dbg(selector)
            .pointer(),
            crate::material::row_hover(0., cx),
            kids!(
                vstack().grow_min().gap_sm(cx),
                kids!(
                    hstack().fill_width().gap(8.0).items_center(),
                    block()
                        .min_width(0.0)
                        .text_body(compact, cx)
                        .font_medium()
                        .child(fade_text(name)),
                    block().fixed().child(crate::material::chip(
                        t_if!(kind == CollaborationKind::Dual, "kind.dual", "kind.team"),
                        cx,
                    )),
                    if favorite => Icon::new(IconName::StarFill)
                        .ink(cx.theme().muted_foreground),
                    if unsaved => block().fixed().child(crate::material::status_chip(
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

    fn plans(&self, compact: bool, cx: &mut ModelCx<Self>) -> Widget {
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
        let drafts: Vec<Model<PlanPage>> = self
            .held
            .iter()
            .filter(|held| !held.page.read(cx).created())
            .map(|held| held.page.clone())
            .collect();
        let mut rows: Vec<Widget> = drafts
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
                    crate::typography::secondary(t!("uncreated"), compact, cx).widget(),
                    cx,
                )
                .on_activate(
                    cx.handler(move |this, _, _, cx| this.show(Shown::Plan(page.clone()), cx)),
                )
                .widget()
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
                hstack().fill_width().flex_wrap().gap(6.0).items_center(),
                model_pill(store, &collaboration.lead, true, compact, cx),
                (if collaboration.members.is_empty() {
                    crate::typography::secondary(t!("members.none_short"), compact, cx).widget()
                } else {
                    crate::muted_icon(
                        if dual {
                            IconName::ArrowRightLeft
                        } else {
                            IconName::ArrowRight
                        },
                        cx,
                    )
                    .widget()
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
                vstack().fill_width().gap_sm(cx),
                flow,
                if needs_control && !dual => block()
                    .text_secondary(compact, cx)
                    .ink(crate::material::StatusTone::Warning.foreground(cx))
                    .child(t!("needs_control_short"))
            )
            .widget();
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
            .on_activate(cx.handler(move |this, _, window, cx| {
                this.open(PlanTarget::Existing(id.clone()), window, cx)
            }))
            .widget()
        }));
        let empty = rows.is_empty();
        let body = if empty {
            self.starters(compact, cx)
        } else {
            crate::material::grouped(rows, cx).widget()
        };
        kids!(
            vstack().fill_width(),
            kids!(
                hstack().fill_width().items_end().gap(8.0),
                crate::material::group_caption(t!("section"), cx).grow(),
                if !empty => block().pad_bottom(4.0).child(self.new_menu(compact, cx))
            ),
            body,
            crate::settings_rows::footnote(t!("footnote"), compact, cx)
        )
        .widget()
    }

    fn guides_entry(&self, compact: bool, cx: &mut ModelCx<Self>) -> Option<Widget> {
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
                        .pointer(),
                        crate::material::row_hover(0., cx),
                        crate::settings_rows::row_labels(
                            title,
                            Some(t!("guide.entry", written = written, count = models.len()).into()),
                            None,
                            compact,
                            cx,
                        ),
                        crate::muted_icon(IconName::ChevronRight, cx)
                    )
                    .on_activate(cx.handler(|this, _, _, cx| this.show(Shown::Guides, cx))),
                )
                .widget(),
        )
    }

    fn list(&mut self, compact: bool, cx: &mut ModelCx<Self>) -> Widget {
        kids!(
            vstack()
                .fill_width()
                .gap(crate::material::section_gap(cx))
                .dbg("collaboration-list"),
            self.plans(compact, cx),
            ..self.guides_entry(compact, cx)
        )
        .widget()
    }

    pub(crate) fn render_list(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let compact = crate::window_seam::window_is_compact(window, cx);
        self.list(compact, cx)
    }

    fn guides_page(
        &mut self,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let models = guide_models(self.store.read(cx));
        for (model, lead) in &models {
            if !self.open_guides.contains(model) {
                continue;
            }
            let editor = self.guides.entry(model.clone()).or_insert_with(|| {
                let (store, model, lead) = (self.store.clone(), model.clone(), lead.clone());
                cx.model(|cx| GuideEditor::new(store, model, lead, window, cx))
            });
            if &editor.read(cx).lead != lead {
                let lead = lead.clone();
                editor.update(cx, |editor, cx| {
                    editor.lead = lead;
                    cx.changed();
                });
            }
        }
        let spacing = cx.theme().tokens.spacing;
        let store = self.store.read(cx);
        let now_secs = store.host_now_secs(cx);
        let rows: Vec<Widget> = models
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
                .ink(cx.theme().muted_foreground);
                let store = self.store.read(cx);
                let guide = store.settings_ref().model_guide(model).cloned();
                let name = model_name(store, model);
                let toggled = model.clone();
                let toggle = kids!(
                    crate::material::accessible_clickable(
                        crate::material::group_row(cx),
                        ("collaboration-guide", index),
                        Role::Button,
                        SmolStr::from(name.clone()),
                        cx,
                    )
                    .dbg(format!("collaboration-guide-{index}"))
                    .pointer()
                    .gap(8.0),
                    crate::material::row_hover(0., cx),
                    chevron,
                    block().fixed().text_body(compact, cx).child(profile_glyph(
                        store,
                        model.provider,
                        model.profile_id.as_deref(),
                    )),
                    block()
                        .grow_min()
                        .text_body(compact, cx)
                        .child(fade_text(name)),
                    guide_state(guide.as_ref(), now_secs, compact, cx)
                )
                .on_activate(cx.handler(move |this, _, _, cx| {
                    if !this.open_guides.remove(&toggled) {
                        this.open_guides.insert(toggled.clone());
                    }
                    cx.changed();
                }));
                let editor = self.guides.get(model).cloned();
                let body = self.motion.fold_if(
                    ss!("collaboration-guide-body-{index}"),
                    open,
                    window,
                    cx,
                    |_, _| {
                        block()
                            .fill_width()
                            .pad_x(crate::material::CARD_INSET)
                            .pad_bottom(spacing.md)
                            .children(editor)
                    },
                );
                kids!(vstack().fill_width(), toggle, ..body).widget()
            })
            .collect();
        let body = if rows.is_empty() {
            crate::material::group(cx)
                .child(crate::material::empty_row(t!("guide.empty"), cx))
                .widget()
        } else {
            crate::material::grouped(rows, cx).widget()
        };
        let heading = (!compact).then(|| {
            kids!(
                vstack().fill_width().gap(4.0).items_start(),
                crate::typography::secondary(
                    Button::new_dbg("collaboration-back")
                        .ghost_xs()
                        .icon(IconName::ChevronLeft)
                        .label(t!("title"))
                        .on_activate(cx.handler(|this, _, _, cx| this.leave(cx))),
                    false,
                    cx,
                ),
                crate::typography::title(t!("guide.title"), cx)
            )
        });
        kids!(
            vstack()
                .fill_width()
                .gap(spacing.lg)
                .dbg("collaboration-guides-page"),
            ..heading,
            kids!(
                vstack().fill_width(),
                body,
                crate::settings_rows::footnote(t!("guide.footnote"), compact, cx)
            )
        )
        .widget()
    }
}

impl Component for CollaborationsPanel {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        if let Some(target) = self.requested.take() {
            self.open(target, window, cx);
        }
        let compact = crate::window_seam::window_is_compact(window, cx);
        let (key, content) = match &self.shown {
            Shown::List => (0, self.list(compact, cx)),
            Shown::Plan(page) => (page.id().as_u64() + 2, page.clone().widget()),
            Shown::Guides => (1, self.guides_page(compact, window, cx)),
        };
        let frame = vstack().fill_width().text_body(compact, cx).child(content);
        if compact {
            return frame.widget();
        }
        let entering = self.motion.entered("collaboration-shown", key, window, cx);
        frame.opacity(entering).widget()
    }
}

#[cfg(test)]
mod tests;
