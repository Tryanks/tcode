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

use crate::scene::Decorate as _;
use crate::session::WeakModel;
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
    body: f32,
    rail: bool,
    width: f32,
    reach: f32,
    presence: f32,
    side: bool,
    side_width: f32,
    side_reach: f32,
    side_presence: f32,
}

impl BodyLayout {
    pub(super) fn of(width: f32, has_cards: bool, side_share: Option<f32>, compact: bool) -> Self {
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
            width: rail_width,
            reach: (if compact {
                0.
            } else {
                reach(body, rail_width, RAIL_COLUMN_MIN)
            }),
            presence: 0.,
            side,
            side_width: side_width,
            side_reach: (if compact {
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

    pub(super) fn width(&self) -> f32 {
        self.width
    }

    pub(super) fn side(&self) -> bool {
        self.side
    }

    pub(super) fn side_width(&self) -> f32 {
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

    pub(super) fn side_share_at(&self, width: f32) -> f32 {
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

    pub(super) fn shift(&self) -> f32 {
        self.blend(self.reach, self.side_reach)
    }

    fn blend(&self, rail: f32, side: f32) -> f32 {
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

pub(super) fn slot(width: f32, presence: f32) -> crate::scene::Block {
    block()
        .absolute()
        .top(0.0)
        .bottom(0.0)
        .right(CHAT_RAIL_EDGE - SLIDE * (1. - presence))
        .width(width)
        .opacity(presence)
}

pub(super) struct Slots {
    pub(super) below_card: std::rc::Rc<std::cell::Cell<f32>>,
    pub(super) slots: Vec<Widget>,
}

struct Reserve(Rc<Cell<f32>>);

impl fuju::Element for Reserve {
    fn layout(&mut self, limits: fuju::Limits, children: &mut fuju::LayoutChildren) -> fuju::Size {
        let size = limits.min;
        let height = (size.height - self.0.get()).max(0.);
        children.place(0, fuju::Rect::new(0., 0., size.width, height));
        size
    }
}

impl crate::scene::Control for Slots {
    fn compose(self, _: &mut Surface, _: &mut ClientUi) -> impl IntoWidget {
        block()
            .fill_abs()
            .pointer_events(fuju::PointerEvents::Children)
            .layout_children(Reserve(self.below_card))
            .child(
                block()
                    .fill()
                    .pointer_events(fuju::PointerEvents::Children)
                    .children(self.slots),
            )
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

    fn heading(self, rail: &RailView, cx: &ClientUi) -> SmolStr {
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

    fn present(self, rail: &RailView, cx: &ClientUi) -> bool {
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

    fn summary(self, rail: &RailView, cx: &ClientUi) -> Option<SmolStr> {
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

    fn fit(self, rail: &RailView, cx: &ClientUi) -> Option<stack::Fit> {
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
        window: &mut Surface,
        cx: &mut ModelCx<RailView>,
    ) -> Option<Widget> {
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
    workspace_store: Model<WorkspaceStore>,
    window_state: Model<WindowState>,
    session_id: Option<String>,
    chat: WeakModel<ChatView>,
    lead: Option<WeakModel<ChatView>>,
    timeline: Model<TimelineView>,
    motion: crate::motion::owned::Owned,
    side_question_hover: crate::motion::ListHover,
    pub(super) origins: crate::motion::expand::Origins,
    layout: RailLayout,
    below_card: Rc<Cell<f32>>,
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
        workspace_store: Model<WorkspaceStore>,
        window_state: Model<WindowState>,
        session_id: Option<String>,
        scene: &crate::motion::Epoch,
        chat: WeakModel<ChatView>,
        timeline: Model<TimelineView>,
        below_card: Rc<Cell<f32>>,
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

    pub(super) fn set_session(&mut self, session_id: Option<String>, cx: &mut ModelCx<Self>) {
        self.session_id = session_id;
        self.expanded.clear();
        self.run_folds.clear();
        changes::forget(self);
        cx.changed();
    }

    pub(super) fn highlight_background(&mut self, item_id: Option<String>, cx: &mut ModelCx<Self>) {
        if self.background_highlight != item_id {
            self.background_highlight = item_id;
            cx.changed();
        }
    }

    fn background(&self, cx: &ClientUi) -> Option<super::background::Background> {
        super::background::Background::of(
            self.workspace_store.read(cx),
            self.session_id.as_deref()?,
            cx,
        )
    }

    fn background_place(&self, cx: &mut ModelCx<Self>) -> Option<super::background::Place> {
        let rail = cx.owner().downgrade();
        Some(super::background::Place {
            store: self.workspace_store.clone(),
            session_id: self.session_id.clone()?,
            chat: self.chat.clone(),
            key: "rail",
            highlight: self.background_highlight.clone(),
            touch: false,
            leave: None,
            redraw: Rc::new(move |cx| {
                let _ = rail.update(cx, |_, cx| cx.changed());
            }),
            opened: self.opened_wakes.clone(),
        })
    }

    pub(super) fn set_lead(&mut self, lead: WeakModel<ChatView>) {
        self.lead = Some(lead);
    }

    pub(super) fn set_layout(&mut self, layout: RailLayout) {
        self.layout = layout;
    }

    pub(super) fn sync(&mut self, cx: &ClientUi) {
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

    fn agent_host(&self, cx: &ClientUi) -> Option<Model<ChatView>> {
        super::side::agent_host(
            &self.chat,
            self.lead.as_ref(),
            self.session_id.is_some(),
            &self.window_state,
            cx,
        )
    }
}

impl Component for RailView {
    fn view(
        &mut self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> impl crate::scene::IntoWidget {
        self.motion.sweep();
        self.origins.begin_frame();
        Slots {
            below_card: self.below_card.clone(),
            slots: self.render_rail(window, cx).into_iter().collect(),
        }
    }
}

impl RailView {
    pub(super) fn cards(&self, cx: &ClientUi) -> Vec<RailCard> {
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

    fn render_rail(&self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Option<Widget> {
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
                .dbg("chat-rail"), stack, if !body.rail => crate::motion::shield())
            .widget(),
        )
    }

    fn render_rail_card(
        &self,
        card: RailCard,
        presence: f32,
        leaving: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> stack::StackCard {
        let key = card.key();
        let summary = card.summary(self, cx);
        let header = block()
            .pad_top(cx.theme().tokens.spacing.sm)
            .child(kids!(
                crate::material::card_header_row(cx)
                    .dbg(format!("rail-card-{key}"))
                    .opacity(presence),
                Icon::new(card.icon(self)).small().muted_fg(cx),
                block()
                    .fixed()
                    .text_body(false, cx)
                    .font_medium()
                    .fg(cx)
                    .child(fade_text(card.heading(self, cx))),
                block()
                    .grow_clip()
                    .text_secondary(false, cx)
                    .child(self.motion.cross_fade_part(
                        format!("rail-card-summary-{key}"),
                        summary.unwrap_or_default(),
                        window,
                        cx,
                        |summary, _, _| fade_text(summary.clone()).widget(),
                    ),)
            ))
            .widget();
        let fit = card.fit(self, cx);
        let body = card.body(self, window, cx).map(|body| {
            block()
                .id(ss!("rail-card-body-{key}"))
                .fill()
                .opacity(presence)
                .map_view(|region| {
                    if card.lists_itself() || fit.is_some() {
                        region.child(body)
                    } else {
                        region.child(
                            block().fill_width().overflow_y_scrollbar().child(
                                block()
                                    .fill_width()
                                    .pad_x(CARD_INSET)
                                    .pad_bottom(cx.theme().tokens.spacing.sm)
                                    .child(body),
                            ),
                        )
                    }
                })
                .child_if(leaving, crate::motion::shield)
                .widget()
        });
        stack::StackCard {
            chrome: crate::material::card_raised(cx)
                .pad(0.0)
                .fill()
                .opacity(presence)
                .dbg(format!("rail-card-frame-{key}"))
                .on_press(fuju::Button::Primary, |_, _, cx| cx.stop_propagation())
                .widget(),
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
    use crate::test_frames::{Driver, TestPage};
    use agent::{Goal, GoalStatus, PlanStep, PlanStepStatus};
    use fuju::Rect;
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

    fn short_rail(cx: &mut TestPage, timeline: impl Fn() -> Timeline) -> (TwoThreads, &mut Driver) {
        let mut threads = seed_two_threads(cx, timeline(), Timeline::default());
        let store = threads.store.clone();
        let window_state = cx.model(|_| WindowState::default());
        let (chat, cx) = crate::chat::tests::add_chat_window(cx, |window, cx| {
            ChatView::new(store, window_state, Some(threads.first.clone()), window, cx)
        });
        cx.resize(fuju::Size::new((1_400.), 560.));
        let first = threads.first.clone();
        threads.bind(&chat, &first, cx);
        draw_settled(cx);
        (threads, cx)
    }

    fn bounds(cx: &mut Driver, selector: &str) -> Option<Rect> {
        cx.bounds(selector.to_owned().leak())
    }

    #[test]
    fn a_short_rail_lists_the_newest_commands_and_counts_the_rest() {
        let cx = &mut crate::test_frames::TestPage::new();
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
