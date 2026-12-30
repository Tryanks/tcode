use crate::ui_prelude::*;
mod agents;
mod changes;
pub(super) mod commands;
mod goal;
mod plan;
mod pull_requests;
pub(super) mod screen;
mod side_questions;
mod stack;
mod thread;

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use gpui::WeakEntity;
use gpui_base::StyledExt as _;
use tcode_core::ui::RightTab;

use super::{ChatView, TimelineView, command_terminals};
use crate::material::{
    CARD_INSET, CHAT_CONTENT_MAX_WIDTH, CHAT_CONTENT_MIN_PADDING, CHAT_RAIL_EDGE, CHAT_RAIL_GAP,
    CHAT_RAIL_NARROWEST, CHAT_RAIL_WIDEST, CHAT_SIDE_GRIP, PANEL_CONTENT_MIN_WIDTH,
};
use crate::store::WorkspaceStore;
use crate::window_state::WindowState;

const SLIDE: f32 = 16.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct BodyLayout {
    body: Pixels,
    rail: bool,
    width: Pixels,
    reach: Pixels,
    presence: f32,
    side: bool,
    side_width: Pixels,
    side_reach: Pixels,
    side_presence: f32,
}

impl BodyLayout {
    pub(super) fn of(
        width: Pixels,
        has_cards: bool,
        side_share: Option<f32>,
        compact: bool,
    ) -> Self {
        let body = f32::from(width);
        let room = (body - CHAT_CONTENT_MAX_WIDTH) / 2. - CHAT_RAIL_GAP - CHAT_RAIL_EDGE;
        let rail_width = room.clamp(CHAT_RAIL_NARROWEST, CHAT_RAIL_WIDEST);
        let widest_side = side_widest(body);
        let side_width = side_share.map_or(PANEL_CONTENT_MIN_WIDTH, |share| {
            (body * share).min(widest_side).max(PANEL_CONTENT_MIN_WIDTH)
        });
        let side = !compact
            && side_share.is_some()
            && fits(
                body,
                PANEL_CONTENT_MIN_WIDTH + CHAT_SIDE_GRIP,
                CHAT_CONTENT_MAX_WIDTH,
            );
        Self {
            body: width,
            rail: !compact
                && fits(body, CHAT_RAIL_NARROWEST, RAIL_COLUMN_MIN)
                && has_cards
                && !side,
            width: px(rail_width),
            reach: px(if compact {
                0.
            } else {
                reach(body, rail_width, RAIL_COLUMN_MIN)
            }),
            presence: 0.,
            side,
            side_width: px(side_width),
            side_reach: px(if compact {
                0.
            } else {
                reach(body, side_width + CHAT_SIDE_GRIP, CHAT_CONTENT_MAX_WIDTH)
            }),
            side_presence: 0.,
        }
    }

    pub(super) fn rail(&self) -> bool {
        self.rail
    }

    pub(super) fn width(&self) -> Pixels {
        self.width
    }

    pub(super) fn side(&self) -> bool {
        self.side
    }

    pub(super) fn side_width(&self) -> Pixels {
        self.side_width
    }

    pub(super) fn fits_side(&self) -> bool {
        fits(
            f32::from(self.body),
            PANEL_CONTENT_MIN_WIDTH + CHAT_SIDE_GRIP,
            CHAT_CONTENT_MAX_WIDTH,
        )
    }

    pub(super) fn side_presence(&self) -> f32 {
        self.side_presence
    }

    pub(super) fn side_share_at(&self, width: Pixels) -> f32 {
        let body = f32::from(self.body);
        if body <= 0. {
            return 0.;
        }
        f32::from(width)
            .min(side_widest(body))
            .max(PANEL_CONTENT_MIN_WIDTH)
            / body
    }

    pub(super) fn at(self, presence: f32, side_presence: f32) -> Self {
        Self {
            presence,
            side_presence,
            ..self
        }
    }

    pub(super) fn shift(&self) -> Pixels {
        self.blend(self.reach, self.side_reach)
    }

    fn blend(&self, rail: Pixels, side: Pixels) -> Pixels {
        let rail = rail * self.presence;
        let side = side * self.side_presence;
        let both = self.presence + self.side_presence;
        if both > 1. {
            (rail + side) / both
        } else {
            rail + side
        }
    }
}

const fn span(width: f32) -> f32 {
    width + CHAT_RAIL_GAP + CHAT_RAIL_EDGE
}

const RAIL_COLUMN_MIN: f32 = crate::shell::DEFAULT_WINDOW_WIDTH
    - crate::shell::SIDEBAR_WIDTH
    - CHAT_CONTENT_MIN_PADDING
    - span(CHAT_RAIL_NARROWEST);

fn fits(body: f32, width: f32, column: f32) -> bool {
    body >= column + CHAT_CONTENT_MIN_PADDING + span(width)
}

fn reach(body: f32, width: f32, column: f32) -> f32 {
    (CHAT_CONTENT_MAX_WIDTH + 2. * span(width) - body)
        .clamp(0., span(width) - CHAT_CONTENT_MIN_PADDING)
        .min((body - column - 2. * CHAT_CONTENT_MIN_PADDING).max(0.))
}

fn side_widest(body: f32) -> f32 {
    body - CHAT_CONTENT_MAX_WIDTH
        - CHAT_CONTENT_MIN_PADDING
        - CHAT_RAIL_GAP
        - CHAT_RAIL_EDGE
        - CHAT_SIDE_GRIP
}

pub(super) fn slot(width: Pixels, presence: f32) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right(px(CHAT_RAIL_EDGE - SLIDE * (1. - presence)))
        .w(width)
        .opacity(presence)
}

pub(super) struct Slots {
    pub(super) below_card: std::rc::Rc<std::cell::Cell<Pixels>>,
    pub(super) slots: Vec<AnyElement>,
}

impl gpui::Element for Slots {
    crate::element_head!((), Option<AnyElement>);

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ()) {
        let mut style = gpui::Style {
            position: gpui::Position::Absolute,
            ..Default::default()
        };
        style.inset = gpui::Edges::all(px(0.).into());
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        if self.slots.is_empty() {
            return None;
        }
        let height = (bounds.size.height - self.below_card.get()).max(px(0.));
        let mut slots = div()
            .relative()
            .w(bounds.size.width)
            .h(height)
            .children(std::mem::take(&mut self.slots))
            .into_any_element();
        slots.layout_as_root(
            gpui::size(
                gpui::AvailableSpace::Definite(bounds.size.width),
                gpui::AvailableSpace::Definite(height),
            ),
            window,
            cx,
        );
        slots.prepaint_at(bounds.origin, window, cx);
        Some(slots)
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<Pixels>,
        _: &mut (),
        slots: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(slots) = slots {
            slots.paint(window, cx);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RailCard {
    Goal,
    Plan,
    Agents,
    SideQuestions,
    Terminals,
    Commands,
    Screen,
    Changes,
    PullRequests,
    Thread,
}

impl RailCard {
    const ALL: [Self; 10] = [
        Self::Goal,
        Self::Plan,
        Self::Agents,
        Self::SideQuestions,
        Self::Terminals,
        Self::Commands,
        Self::Screen,
        Self::Changes,
        Self::PullRequests,
        Self::Thread,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Goal => "goal",
            Self::Plan => "plan",
            Self::Agents => "agents",
            Self::SideQuestions => "side-questions",
            Self::Commands => "commands",
            Self::Screen => "screen",
            Self::Changes => "changes",
            Self::PullRequests => "pull-requests",
            Self::Thread => "thread",
            Self::Terminals => "terminal",
        }
    }

    fn title(self) -> Cow<'static, str> {
        match self {
            Self::Goal => tr!("chat.rail_goal"),
            Self::Plan => tr!("chat.rail_plan"),
            Self::Agents => tr!("chat.rail_agents"),
            Self::SideQuestions => tr!("side_question.title"),
            Self::Commands => tr!("chat.rail_commands"),
            Self::Screen => tr!("chat.rail_screen"),
            Self::Changes => tr!("chat.rail_changes"),
            Self::PullRequests => tr!("chat.rail_pull_requests"),
            Self::Thread => tr!("chat.rail_thread"),
            Self::Terminals => tr!("terminal.title"),
        }
    }

    fn heading(self, rail: &RailView, cx: &App) -> SharedString {
        match self {
            Self::Agents => agents::title(rail, cx),
            Self::Commands => commands::title(rail),
            _ => None,
        }
        .unwrap_or_else(|| self.title().into_owned().into())
    }

    fn icon(self, rail: &RailView) -> IconName {
        match self {
            Self::Goal => IconName::CircleDot,
            Self::Plan => IconName::Map,
            Self::Agents => IconName::Bot,
            Self::SideQuestions => IconName::MessageCircleQuestionMark,
            Self::Commands if commands::only_wakes(rail) => IconName::Clock,
            Self::Commands => IconName::SquareTerminal,
            Self::Screen => IconName::Monitor,
            Self::Changes => IconName::Files,
            Self::PullRequests => IconName::GitPullRequest,
            Self::Thread => IconName::Info,
            Self::Terminals => IconName::SquareTerminal,
        }
    }

    fn tab(self) -> Option<RightTab> {
        match self {
            Self::Goal
            | Self::SideQuestions
            | Self::Terminals
            | Self::Commands
            | Self::Screen
            | Self::Thread => None,
            Self::Plan => Some(RightTab::Plan),
            Self::Agents => Some(RightTab::Agents),
            Self::Changes => Some(RightTab::Diff),
            Self::PullRequests => Some(RightTab::PullRequests),
        }
    }

    fn present(self, rail: &RailView, cx: &App) -> bool {
        match self {
            Self::Goal => goal::present(rail, cx),
            Self::Plan => plan::present(rail, cx),
            Self::Agents => agents::present(rail, cx),
            Self::SideQuestions => side_questions::present(rail, cx),
            Self::Commands => commands::present(rail, cx),
            Self::Screen => screen::present(rail, cx),
            Self::Changes => changes::present(rail, cx),
            Self::PullRequests => pull_requests::present(rail, cx),
            Self::Thread => thread::present(rail, cx),
            Self::Terminals => rail.session_id.as_deref().is_some_and(|session_id| {
                command_terminals::present(rail.workspace_store.read(cx), session_id, cx)
            }),
        }
    }

    fn summary(self, rail: &RailView, cx: &App) -> Option<SharedString> {
        match self {
            Self::Goal => goal::summary(rail, cx),
            Self::Plan => plan::summary(rail, cx),
            Self::Agents => agents::summary(rail, cx),
            Self::SideQuestions => side_questions::summary(rail, cx),
            Self::Commands => commands::summary(rail, cx),
            Self::Changes => changes::summary(rail, cx),
            Self::Screen | Self::PullRequests | Self::Thread => None,
            Self::Terminals => command_terminals::summary(
                rail.workspace_store.read(cx),
                rail.session_id.as_deref()?,
                cx,
            ),
        }
    }

    fn lists_itself(self) -> bool {
        self == Self::Agents
    }

    fn rigid(self) -> bool {
        self == Self::Screen
    }

    fn fit(self, rail: &RailView, cx: &App) -> Option<stack::Fit> {
        match self {
            Self::Commands => Some(commands::fit(rail, cx)),
            Self::Goal
            | Self::Plan
            | Self::Agents
            | Self::SideQuestions
            | Self::Screen
            | Self::Changes
            | Self::PullRequests
            | Self::Thread
            | Self::Terminals => None,
        }
    }

    fn body(
        self,
        rail: &RailView,
        window: &mut Window,
        cx: &mut Context<RailView>,
    ) -> Option<AnyElement> {
        match self {
            Self::Goal => goal::body(rail, window, cx),
            Self::Plan => plan::body(rail, window, cx),
            Self::Agents => agents::body(rail, window, cx),
            Self::SideQuestions => side_questions::body(rail, window, cx),
            Self::Commands => commands::body(rail, window, cx),
            Self::Screen => screen::body(rail, window, cx),
            Self::Changes => changes::body(rail, window, cx),
            Self::PullRequests => pull_requests::body(rail, window, cx),
            Self::Thread => thread::body(rail, window, cx),
            Self::Terminals => {
                let place = rail.background_place(cx)?;
                Some(command_terminals::rows(
                    &place,
                    Some(&rail.origins),
                    window,
                    cx,
                ))
            }
        }
    }
}

pub(super) struct RailView {
    workspace_store: Entity<WorkspaceStore>,
    window_state: Entity<WindowState>,
    session_id: Option<String>,
    chat: WeakEntity<ChatView>,
    lead: Option<WeakEntity<ChatView>>,
    timeline: Entity<TimelineView>,
    motion: crate::motion::owned::Owned,
    side_question_hover: crate::motion::ListHover,
    pub(super) origins: crate::motion::expand::Origins,
    layout: RailLayout,
    below_card: Rc<Cell<Pixels>>,
    expanded: HashSet<String>,
    run_folds: crate::agents_panel::RunFolds,
    screen: screen::Screenshots,
    commands: commands::Commands,
    background_highlight: Option<String>,
    opened_wakes: super::background::OpenedWakes,
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct RailLayout {
    pub(super) body: BodyLayout,
    pub(super) cards: Vec<RailCard>,
}

impl RailView {
    pub(super) fn new(
        workspace_store: Entity<WorkspaceStore>,
        window_state: Entity<WindowState>,
        session_id: Option<String>,
        scene: &crate::motion::Epoch,
        chat: WeakEntity<ChatView>,
        timeline: Entity<TimelineView>,
        below_card: Rc<Cell<Pixels>>,
    ) -> Self {
        Self {
            workspace_store,
            window_state,
            session_id,
            chat,
            lead: None,
            timeline,
            motion: crate::motion::owned::Owned::in_scene(scene),
            side_question_hover: crate::motion::ListHover::new(crate::material::HOVER)
                .in_scene(scene),
            origins: crate::motion::expand::Origins::in_scene(scene),
            layout: RailLayout::default(),
            below_card,
            expanded: HashSet::new(),
            run_folds: Default::default(),
            screen: Default::default(),
            commands: Default::default(),
            background_highlight: None,
            opened_wakes: Default::default(),
        }
    }

    pub(super) fn set_session(&mut self, session_id: Option<String>, cx: &mut Context<Self>) {
        self.session_id = session_id;
        self.expanded.clear();
        self.run_folds.clear();
        changes::forget(self);
        cx.notify();
    }

    pub(super) fn highlight_background(&mut self, item_id: Option<String>, cx: &mut Context<Self>) {
        if self.background_highlight != item_id {
            self.background_highlight = item_id;
            cx.notify();
        }
    }

    fn background(&self, cx: &App) -> Option<super::background::Background> {
        super::background::Background::of(
            self.workspace_store.read(cx),
            self.session_id.as_deref()?,
            cx,
        )
    }

    fn background_place(&self, cx: &mut Context<Self>) -> Option<super::background::Place> {
        let rail = cx.entity().downgrade();
        Some(super::background::Place {
            store: self.workspace_store.clone(),
            session_id: self.session_id.clone()?,
            chat: self.chat.clone(),
            key: "rail",
            highlight: self.background_highlight.clone(),
            touch: false,
            leave: None,
            redraw: Rc::new(move |cx| {
                let _ = rail.update(cx, |_, cx| cx.notify());
            }),
            opened: self.opened_wakes.clone(),
        })
    }

    pub(super) fn set_lead(&mut self, lead: WeakEntity<ChatView>) {
        self.lead = Some(lead);
    }

    pub(super) fn set_layout(&mut self, layout: RailLayout) {
        self.layout = layout;
    }

    pub(super) fn sync(&mut self, cx: &App) {
        changes::forget(self);
        let (screen, commands) = (&mut self.screen, &mut self.commands);
        let store = self.workspace_store.read(cx);
        let (tasks, wakes, runs) = store
            .session_status_for(self.session_id.as_deref(), cx)
            .map(|status| {
                (
                    status.background_tasks.as_slice(),
                    status.scheduled_wakes.as_slice(),
                    status.workflow_runs.as_slice(),
                )
            })
            .unwrap_or_default();
        let listed = store.with_entries_for(
            self.session_id.as_deref(),
            |timeline| {
                screen.sync(&timeline.entries);
                commands.sync(timeline, tasks, wakes, runs);
            },
            cx,
        );
        if listed.is_none() {
            self.screen.sync(&[]);
            self.commands = Default::default();
        }
    }

    fn agent_host(&self, cx: &App) -> Option<Entity<ChatView>> {
        super::side::agent_host(
            &self.chat,
            self.lead.as_ref(),
            self.session_id.is_some(),
            &self.window_state,
            cx,
        )
    }
}

impl Render for RailView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        self.motion.sweep();
        self.origins.begin_frame();
        Slots {
            below_card: self.below_card.clone(),
            slots: self.render_rail(window, cx).into_iter().collect(),
        }
    }
}

impl RailView {
    pub(super) fn cards(&self, cx: &App) -> Vec<RailCard> {
        let store = self.workspace_store.read(cx);
        let panel = Some(store.panel_state_for(self.session_id.as_deref()))
            .filter(|panel| panel.right_panel_open);
        RailCard::ALL
            .into_iter()
            .filter(|card| {
                panel
                    .as_ref()
                    .is_none_or(|panel| Some(panel.right_tab) != card.tab())
                    && card.present(self, cx)
            })
            .collect()
    }

    fn render_rail(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let RailLayout { body, cards } = &self.layout;
        let presence = body.presence;
        if (presence <= 0. && !body.rail) || self.window_state.read(cx).compact {
            return None;
        }
        let cards = RailCard::ALL
            .into_iter()
            .filter_map(|card| {
                let shown = self.motion.shown(
                    format!("rail-card-{}", card.key()),
                    cards.contains(&card).then_some(()),
                    window,
                    cx,
                )?;
                Some(self.render_rail_card(card, shown.progress(), shown.leaving(), window, cx))
            })
            .collect();
        let stack = stack::RailStack {
            id: "chat-rail-cards".into(),
            cards,
            gap: cx.theme().tokens.spacing.sm,
        };
        Some(
            kids!(slot(body.width, presence)
                .dbg("chat-rail"), crate::motion::faded::faded(presence, stack), if !body.rail => crate::motion::shield())
                .into_any_element(),
        )
    }

    fn render_rail_card(
        &self,
        card: RailCard,
        presence: f32,
        leaving: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> stack::StackCard {
        let key = card.key();
        let summary = card.summary(self, cx);
        let header = div()
            .pt(cx.theme().tokens.spacing.sm)
            .child(kids!(
                crate::material::card_header_row(cx)
                    .dbg(format!("rail-card-{key}"))
                    .relative()
                    .opacity(presence),
                Icon::new(card.icon(self)).small().muted_fg(cx),
                div()
                    .flex_none()
                    .text_body(false, cx)
                    .font_medium()
                    .fg(cx)
                    .child(fade_text(card.heading(self, cx))),
                div()
                    .grow_clip()
                    .text_secondary(false, cx)
                    .child(self.motion.cross_fade_part(
                        format!("rail-card-summary-{key}"),
                        summary.unwrap_or_default(),
                        window,
                        cx,
                        |summary, _, _| fade_text(summary.clone()).into_any_element(),
                    ),)
            ))
            .into_any_element();
        let fit = card.fit(self, cx);
        let body = card.body(self, window, cx).map(|body| {
            div()
                .id(ss!("rail-card-body-{key}"))
                .relative()
                .size_full()
                .opacity(presence)
                .occlude()
                .map(|region| {
                    if card.lists_itself() || fit.is_some() {
                        region.child(body)
                    } else {
                        region.child(
                            div().w_full().overflow_y_scrollbar().child(
                                div()
                                    .w_full()
                                    .px(px(CARD_INSET))
                                    .pb(cx.theme().tokens.spacing.sm)
                                    .child(body),
                            ),
                        )
                    }
                })
                .child_if(leaving, crate::motion::shield)
                .into_any_element()
        });
        stack::StackCard {
            chrome: crate::material::card_raised(cx)
                .p_0()
                .size_full()
                .opacity(presence)
                .dbg(format!("rail-card-frame-{key}"))
                .block_mouse_except_scroll()
                .into_any_element(),
            header,
            body,
            rigid: card.rigid(),
            fit,
            presence,
            scale: (card == RailCard::Screen).then(|| screen::scale(self)),
        }
    }
}

#[cfg(test)]
mod tests {
    use agent::{Goal, GoalStatus, PlanStep, PlanStepStatus};
    use gpui::{AppContext as _, Bounds, TestAppContext, VisualTestContext, size};
    use tcode_core::session::Timeline;

    use super::*;
    use crate::chat::tests::*;
    use crate::test_frames::draw_settled;
    use crate::window_state::WindowState;

    fn timeline(commands: usize) -> Timeline {
        let mut timeline = synthetic_markdown_timeline(2);
        timeline.goal = Some(Goal {
            objective: "Keep the rail inside the window however many cards it holds, \
                        scrolling each card's body rather than the rail"
                .into(),
            status: GoalStatus::Active,
            tokens_used: Some(12_000),
            token_budget: Some(200_000),
            time_used_secs: Some(90),
            checks: Some(2),
            last_check: Some("The plan card still pushes the others off the rail".into()),
        });
        timeline.plan_steps = (0..14)
            .map(|step| PlanStep {
                step: format!("Step {step} of a plan long enough to fill its card"),
                status: PlanStepStatus::Pending,
            })
            .collect();
        timeline
            .entries
            .extend((0..commands).map(|index| at_turn(command(&format!("cmd-{index}")), 1)));
        timeline
    }

    fn short_rail(
        cx: &mut TestAppContext,
        timeline: impl Fn() -> Timeline,
    ) -> (TwoThreads, &mut VisualTestContext) {
        let mut threads = seed_two_threads(cx, timeline(), Timeline::default());
        let store = threads.store.clone();
        let window_state = cx.new(|_| WindowState::default());
        let (chat, cx) = crate::chat::tests::add_chat_window(cx, |window, cx| {
            ChatView::new(store, window_state, Some(threads.first.clone()), window, cx)
        });
        cx.simulate_resize(size(px(1_400.), px(560.)));
        let first = threads.first.clone();
        threads.bind(&chat, &first, cx);
        draw_settled(cx);
        (threads, cx)
    }

    fn bounds(cx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
        cx.debug_bounds(selector.to_owned().leak())
    }

    #[gpui::test]
    fn a_short_rail_lists_the_newest_commands_and_counts_the_rest(cx: &mut TestAppContext) {
        const COMMANDS: usize = 30;
        let (_threads, cx) = short_rail(cx, || timeline(COMMANDS));
        let newest = (0..COMMANDS)
            .rev()
            .take_while(|index| bounds(cx, &format!("rail-command-cmd-{index}")).is_some())
            .count();
        let listed = (0..COMMANDS)
            .filter(|index| bounds(cx, &format!("rail-command-cmd-{index}")).is_some())
            .count();
        assert!(listed > 0, "the card lists a command");
        assert_eq!(listed, newest, "the card lists the newest commands");
        assert!(listed < COMMANDS, "a short rail holds only some commands");
        assert!(
            bounds(cx, "rail-commands-more").is_some(),
            "the rest are counted"
        );
    }
}
