use crate::ui_prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use crate::motion::Instant;

use std::path::{Path, PathBuf};
use std::rc::Rc;

const LIST_WIDTH_STEP: f32 = 256.;

mod background;
mod command_terminals;
pub(crate) mod components;
mod empty;
mod header;
pub(crate) mod model;
mod rail;
mod side;
mod side_question;
pub(crate) mod tcode_plugins;
pub(crate) use model::{format_elapsed, format_elapsed_seconds};
pub(crate) use side::{CloseSide, SIDE_CONTEXT};
mod timeline;
pub(crate) mod tools;

pub(crate) use header::{
    HEADER_COMPACT_MIN_WIDTH, HEADER_OVERFLOW_MIN_WIDTH, PANE_CLOSE_WIDTH, header_extra_width_for,
};

use crate::markdown::{SelectionArea, SelectionDocument};
use crate::scene::list;
use crate::scene::{Activation, Anchor, ListPosition, RowList};
use crate::scene::{Build as _, Decorate as _};
use crate::session::{Subscription, Task};
use crate::widgets::copy::CopiedMark;
use crate::widgets::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu};
use crate::widgets::scrollbar::{Scrollbar, TRACK};
use agent::ItemContent;
use fuju::Role;
use tcode_core::git::GitAction;
use tcode_core::notice::{HostNotice, OrchestrateCallback};
use tcode_core::session::{EntryContent, SteeringStatus, Timeline, TimelineEntry, TurnMeta};
use tcode_core::ui::RightTab;

use crate::commit_dialog::CommitDialog;
use crate::composer::Composer;
use crate::git::{git_action_label_key, git_hint_key, git_menu_hint_key};
use crate::store::WorkspaceStore;
use crate::terminal_drawer::TerminalDrawer;
use crate::window_caption;
use crate::window_drag_area;
use crate::window_state::{NavigationPanel, OpenPanel, WindowState};

use self::components::assistant::MdState;
pub use self::timeline::CaptureScroll;
use self::timeline::TimelineLayout;
pub(crate) use self::timeline::TimelineView;

crate::actions!(tcode_chat =>
    pub(crate) struct OpenRewind { pub(crate) key: String, pub(crate) turn: usize, pub(crate) steer: Option<String> }
    pub(crate) struct ForkThroughTurn { pub(crate) turn: usize }
);

crate::shortcut::commands!(
    tcode_chat,
    [
        OpenMoveThreadDialog,
        RevokeSelfSettle,
        QuoteSelection,
        AskAboutSelection
    ]
);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ForkOf {
    Thread,
    Turn,
    TurnWithQuote,
}

pub(crate) fn confirm_fork(
    of: ForkOf,
    window: &mut Surface,
    cx: &mut ClientUi,
    fork: impl Fn(&mut ClientUi) + 'static,
) {
    use crate::overlay::ConfirmSpec;
    window.confirm_dialog(
        cx,
        ConfirmSpec::new(
            tr!(match of {
                ForkOf::Thread => "fork.confirm_title_thread",
                ForkOf::Turn | ForkOf::TurnWithQuote => "fork.confirm_title",
            }),
            tr!(match of {
                ForkOf::Thread => "fork.confirm_thread",
                ForkOf::Turn => "fork.confirm_turn",
                ForkOf::TurnWithQuote => "fork.confirm_quote",
            }),
            tr!("fork.confirm"),
            move |_, cx| {
                fork(cx);
                true
            },
        ),
    );
}

crate::actions!(tcode_chat =>
    pub(crate) struct CopyWholeOutput { pub(crate) item_id: String, pub(crate) turn: usize }
    pub(crate) struct SaveWholeOutput(pub(crate) String);
    pub(crate) struct OpenFileDiff { pub(crate) turn: usize, pub(crate) path: String }
);

use self::model::{
    LimitResumeAction, RowRenderArgs, Segment, activity_run_duration_ms, displayed_error_text,
    divergent_served_model, entry_in_progress, hidden_running_activities, latest_message_ids,
    limit_resume_action, live_edit_counts, partition_activity_run, plain_text_as_markdown,
    segment_entries, timeline_overdraw, user_content, user_notice, work_log_capsule_label,
    work_log_counts, work_log_key, work_log_outcome,
};
use self::timeline::rows::{
    ListSync, RowPart, TimelineContinuity, TimelineRow, TurnIndexCache, row_of_entry, rows_of_turn,
};
use self::tools::diff::InlineDiffCache;
use self::tools::shell::CommandPanelCache;
pub(crate) use crate::material::{
    CHAT_CONTENT_MAX_WIDTH as CONTENT_MAX_WIDTH, CHAT_CONTENT_MIN_PADDING as CONTENT_MIN_PADDING,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WindowEdges {
    pub(crate) left: bool,
    pub(crate) right: bool,
}

impl WindowEdges {
    pub(crate) const BOTH: Self = Self {
        left: true,
        right: true,
    };
}

pub struct ChatView {
    workspace_store: Model<WorkspaceStore>,
    session_id: Option<String>,
    edges: WindowEdges,
    frame: Model<ChatFrame>,
    width: f32,
    pane_close: Option<crate::motion::Shown<crate::session::WeakModel<crate::panes::ThreadPanel>>>,
    pane_controls: Option<crate::shell::PaneControls>,
    header_scroll: crate::scene::Scroller,
    header_label_width: Rc<Cell<Option<f32>>>,
    scene: crate::motion::Epoch,
    pub(super) motion: crate::motion::owned::Owned,
    scene_shown: bool,
    scene_at: Instant,
    held: bool,
    composer_drawn: bool,
    title_recedes: bool,
    named_host: Option<smol_str::SmolStr>,
    slogan_seed: Option<u64>,
    pull_requests: Model<crate::pull_requests::PullRequestsPanel>,
    window_state: Model<WindowState>,
    composer: Model<Composer>,
    composer_layout: (bool, f32),
    composer_below_card: Rc<Cell<f32>>,
    terminal_drawer: Model<TerminalDrawer>,
    terminal_split: Model<crate::widgets::split::SplitState>,
    terminal_glide: crate::motion::resize_glide::ResizeGlide,
    terminal_glide_compact: bool,
    body: rail::BodyLayout,
    side: side::Side,
    side_of: Option<side::SideOf>,
    side_questions: side_question::SideQuestions,
    pane_width: f32,
    overhang: f32,
    drawer_agent: Option<String>,
    agents: Model<crate::agents_panel::AgentsPanel>,
    agents_sheet_open: bool,
    background_open: bool,
    background_highlight: Option<String>,
    background_unmark: Option<crate::session::Task<()>>,
    opened_wakes: background::OpenedWakes,
    terminal_was_open: bool,
    timeline: Model<TimelineView>,
    timeline_layout: TimelineLayout,
    list_state: RowList,
    timeline_origins: crate::motion::expand::Origins,
    rail_origins: crate::motion::expand::Origins,
    side_origins: crate::motion::expand::Origins,
    rail: Model<rail::RailView>,
    rail_layout: rail::RailLayout,
    entries_revision: Option<u64>,
    rail_stale: bool,
    focus_handle: crate::session::Focus,
    commit_dialog: Option<Model<CommitDialog>>,
    _subscriptions: Vec<Subscription>,
}

impl ChatView {
    pub fn focus_composer(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if self.composer_drawn {
            self.composer
                .update(cx, |composer, cx| composer.focus(window, cx));
        } else if self.session_id.is_some() && !crate::window_seam::is_mobile(cx) {
            self.focus_handle.focus(window, cx);
        }
    }

    pub(crate) fn thread_drop_target<'a>(
        &self,
        thread: &crate::store::ThreadKey,
        window: &Surface,
        cx: &'a ClientUi,
    ) -> Option<(Model<Composer>, &'a str)> {
        if let Some(chat) = self.side_chat()
            && let Some(target) = chat.read(cx).thread_drop_target(thread, window, cx)
        {
            return Some(target);
        }
        if !self.composer_drawn || self.side_covers(cx) {
            return None;
        }
        let meta = self.composer.read(cx).thread_for_drop(thread, window, cx)?;
        Some((self.composer.clone(), &meta.title))
    }

    pub(crate) fn add_dropped_entries(
        &mut self,
        entries: Vec<tcode_client::host::PickedEntry>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        if !self.composer_drawn {
            return;
        }
        self.composer.update(cx, |composer, cx| {
            composer.add_dropped_entries(entries, window, cx)
        });
    }

    pub(crate) fn terminal_drawer(&self) -> Model<TerminalDrawer> {
        self.terminal_drawer.clone()
    }
    pub fn new(
        workspace_store: Model<WorkspaceStore>,
        window_state: Model<WindowState>,
        session_id: Option<String>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let compact = window_state.read(cx).compact;
        let scene = crate::motion::Epoch::default();
        scene.show(session_id.as_deref());
        let composer = cx.model(|cx| {
            if compact {
                Composer::new_with_layout(
                    workspace_store.clone(),
                    session_id.clone(),
                    true,
                    window,
                    cx,
                )
            } else {
                Composer::new(workspace_store.clone(), session_id.clone(), window, cx)
            }
        });
        let chat = cx.owner().downgrade();
        let timeline = cx.model(|cx| {
            TimelineView::new(
                workspace_store.clone(),
                window_state.clone(),
                session_id.clone(),
                &scene,
                chat,
                window,
                cx,
            )
        });
        let focus_handle = cx.focus_handle();
        let mut subscriptions = vec![
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_active() {
                    this.dismiss_highlight(cx);
                }
            }),
            cx.on_focus_out(&focus_handle, window, |this, _, _, cx| {
                this.timeline.update(cx, |timeline, cx| {
                    timeline
                        .selection
                        .update(cx, |selection, cx| selection.clear(cx));
                    timeline.dismiss_highlight(cx);
                });
            }),
            cx.on_focus(&focus_handle, window, |this, window, cx| {
                if this.session_id.is_some() && this.composer_drawn {
                    this.focus_composer(window, cx);
                }
            }),
            cx.observe_in(&workspace_store, window, |this, store, window, cx| {
                this.rail_stale = true;
                let open = store
                    .read(cx)
                    .panel_state_for(this.session_id.as_deref())
                    .terminal_open
                    && this.side_of.is_none();
                if open && !this.terminal_was_open {
                    let drawer = this.terminal_drawer.clone();
                    window.defer(cx, move |window, cx| {
                        if !crate::window_seam::is_mobile(cx) {
                            crate::scene::Focusable::focus_handle(drawer.read(cx), cx)
                                .focus(window, cx);
                        }
                    });
                }
                this.terminal_was_open = open;
                this.request_side_sync(window, cx);
                cx.changed();
            }),
        ];
        let terminal_drawer = cx.model(|cx| {
            let mut drawer =
                TerminalDrawer::new(workspace_store.clone(), session_id.clone(), window, cx);
            drawer.share_scene(&scene);
            drawer
        });
        composer.update(cx, |composer, _| composer.share_scene(&scene));
        subscriptions.push(
            cx.subscribe_in(
                &composer,
                window,
                |this, _, event, window, cx| match event {
                    crate::composer::ComposerEvent::Sent => this
                        .timeline
                        .update(cx, |timeline, cx| timeline.await_sent_message(cx)),
                    crate::composer::ComposerEvent::SideQuestionAsked(id) => {
                        this.show_asked_side_question(*id, window, cx)
                    }
                    crate::composer::ComposerEvent::LatestSideQuestion => {
                        this.show_latest_side_question(window, cx)
                    }
                    crate::composer::ComposerEvent::QuoteOpened(opened) => {
                        this.locate_quote(opened, cx)
                    }
                    crate::composer::ComposerEvent::QuoteKept => this
                        .timeline
                        .update(cx, |timeline, cx| timeline.clear_selection(cx)),
                },
            ),
        );
        let selection = timeline.read(cx).selection.clone();
        subscriptions.push(cx.subscribe(
            &selection,
            |this, _, _: &crate::markdown::SelectionChanged, cx| this.offer_selected_quote(cx),
        ));
        subscriptions.push(cx.on_focus_in(
            &crate::scene::Focusable::focus_handle(terminal_drawer.read(cx), cx),
            window,
            |this, _, cx| this.dismiss_highlight(cx),
        ));
        subscriptions.push(cx.observe_in(&window_state, window, |this, _, window, cx| {
            this.request_side_sync(window, cx)
        }));
        subscriptions.push(cx.on_release(|this, cx| this.release_side(cx)));
        let pull_requests = cx.model(|cx| {
            let mut pull_requests = crate::pull_requests::PullRequestsPanel::new(
                workspace_store.clone(),
                window_state.clone(),
                session_id.clone(),
                cx,
            );
            pull_requests.share_scene(&scene, cx);
            pull_requests
        });
        let agents = cx.model(|cx| {
            crate::agents_panel::AgentsPanel::new(workspace_store.clone(), session_id.clone(), cx)
        });
        let terminal_was_open = workspace_store
            .read(cx)
            .panel_state_for(session_id.as_deref())
            .terminal_open;

        let frame = ChatFrame::new(
            cx.owner().downgrade(),
            |chat: &mut ChatView, width| chat.width = width,
            cx,
        );
        let composer_below_card = composer.read(cx).below_card();
        let chat = cx.owner().downgrade();
        let rail = cx.model(|_| {
            rail::RailView::new(
                workspace_store.clone(),
                window_state.clone(),
                session_id.clone(),
                &scene,
                chat,
                timeline.clone(),
                composer_below_card.clone(),
            )
        });
        Self {
            pull_requests,
            workspace_store,
            session_id,
            edges: WindowEdges::BOTH,
            frame,
            width: 0.,
            pane_close: None,
            pane_controls: None,
            header_scroll: crate::scene::Scroller::default(),
            header_label_width: Rc::default(),
            motion: crate::motion::owned::Owned::in_scene(&scene),
            scene_shown: false,
            held: false,
            composer_drawn: false,
            title_recedes: false,
            named_host: None,
            slogan_seed: None,
            scene_at: cx.clock().now(),
            window_state,
            composer_layout: (compact, 0.),
            composer_below_card,
            composer,
            terminal_drawer,
            agents,
            agents_sheet_open: false,
            background_open: false,
            background_highlight: None,
            background_unmark: None,
            opened_wakes: Default::default(),
            terminal_was_open,
            terminal_split: cx.model(|_| crate::widgets::split::SplitState::default()),
            terminal_glide: crate::motion::resize_glide::ResizeGlide::new(
                "chat-terminal-panels",
                crate::scene::Axis::Vertical,
            )
            .in_scene(&scene),
            terminal_glide_compact: false,
            body: Default::default(),
            side: side::Side::new(cx),
            side_of: None,
            side_questions: Default::default(),
            pane_width: 0.0,
            overhang: 0.0,
            drawer_agent: None,
            list_state: timeline.read(cx).list_state.clone(),
            timeline_origins: timeline.read(cx).side_origins.clone(),
            rail_origins: rail.read(cx).origins.clone(),
            timeline,
            timeline_layout: TimelineLayout::default(),
            side_origins: crate::motion::expand::Origins::in_scene(&scene),
            rail,
            rail_layout: Default::default(),
            entries_revision: None,
            rail_stale: true,
            focus_handle,
            commit_dialog: None,
            scene,
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub(crate) fn frame(&self) -> Model<ChatFrame> {
        self.frame.clone()
    }

    pub(crate) fn set_pane_width(this: &Model<Self>, width: f32, cx: &mut ClientUi) {
        this.update(cx, |chat, _| chat.pane_width = width);
    }

    pub(crate) fn panel_lies_over(&self, cx: &ClientUi) -> bool {
        let panel = self
            .workspace_store
            .read(cx)
            .panel_state_for(self.session_id.as_deref());
        panel.right_panel_open
            && (panel.right_panel_expanded || crate::panes::panel_covers(self.pane_width, cx))
    }

    fn list_overhang(&self, width: f32) -> f32 {
        if self.pane_width > 0. && width >= (CONTENT_MAX_WIDTH + 2. * CONTENT_MIN_PADDING) {
            let reach = self.pane_width.max(width);
            ((reach / LIST_WIDTH_STEP).ceil() * LIST_WIDTH_STEP) - width
        } else {
            0.
        }
    }

    pub(crate) fn drawer_subject(&self) -> Option<&str> {
        self.drawer_agent.as_deref().or(self.session_id.as_deref())
    }

    pub(crate) fn release_drawer_agent(&mut self) {
        self.drawer_agent = None;
    }

    pub(crate) fn at_window_corner(&self) -> bool {
        self.edges.right
    }

    pub(crate) fn workspace_store(&self) -> &Model<WorkspaceStore> {
        &self.workspace_store
    }

    fn dismiss_highlight(&mut self, cx: &mut ModelCx<Self>) {
        self.timeline
            .update(cx, |timeline, cx| timeline.dismiss_highlight(cx));
    }

    pub(crate) fn timeline(&self) -> Model<TimelineView> {
        self.timeline.clone()
    }

    pub(crate) fn set_edges(this: &Model<Self>, edges: WindowEdges, cx: &mut ClientUi) {
        this.update(cx, |chat, cx| {
            chat.edges = edges;
            cx.changed();
        });
    }

    pub(crate) fn set_title_recedes(this: &Model<Self>, recedes: bool, cx: &mut ClientUi) {
        this.update(cx, |chat, cx| {
            chat.title_recedes = recedes;
            cx.changed();
        });
    }

    pub(crate) fn set_named_host(
        this: &Model<Self>,
        host: Option<smol_str::SmolStr>,
        cx: &mut ClientUi,
    ) {
        this.update(cx, |chat, cx| {
            chat.named_host = host;
            cx.changed();
        });
    }

    pub(crate) fn set_pane(
        this: &Model<Self>,
        close: Option<crate::motion::Shown<crate::session::WeakModel<crate::panes::ThreadPanel>>>,
        controls: Option<crate::shell::PaneControls>,
        cx: &mut ClientUi,
    ) {
        this.update(cx, |chat, cx| {
            chat.pane_close = close;
            chat.pane_controls = controls;
            cx.changed();
        });
    }

    pub(crate) fn set_session(&mut self, session_id: Option<String>, cx: &mut ModelCx<Self>) {
        if self.session_id == session_id {
            return;
        }
        self.close_drawer_agent(cx);
        self.composer.update(cx, |composer, cx| {
            composer.set_session(session_id.clone(), cx)
        });
        if self.side_of.is_none() {
            self.terminal_drawer
                .update(cx, |drawer, cx| drawer.set_session(session_id.clone(), cx));
        }
        self.pull_requests
            .update(cx, |panel, cx| panel.set_session(session_id.clone(), cx));
        self.agents
            .update(cx, |panel, cx| panel.set_session(session_id.clone(), cx));
        self.scene.show(session_id.as_deref());
        self.timeline.update(cx, |timeline, cx| {
            timeline.set_session(session_id.clone(), cx)
        });
        self.rail
            .update(cx, |rail, cx| rail.set_session(session_id.clone(), cx));
        self.session_id = session_id;
        self.forget_side_questions();
        self.background_open = false;
        self.background_highlight = None;
        self.background_unmark = None;
        self.agents_sheet_open = false;
        self.rail_stale = true;
        self.composer_drawn = false;
        self.scene_shown = false;
        self.scene_at = cx.clock().now();
        cx.changed();
    }

    pub(crate) fn restart_scene(&mut self, cx: &mut ModelCx<Self>) {
        self.scene.restart();
        cx.changed();
    }
}

pub(crate) type ChatFrame = crate::width_frame::WidthFrame<ChatView>;

fn floating_backing(radius: f32, cx: &ClientUi) -> crate::scene::Block {
    block()
        .fixed()
        .round(radius)
        .background(cx.theme().popover)
        .shadow_medium()
}

impl Component for ChatView {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        self.motion.sweep();
        self.side_origins.begin_frame();
        self.request_side_sync(window, cx);
        self.sync_side_question_views(cx);
        self.sync_rail(cx);
        let now = cx.clock().now();
        let active = self
            .workspace_store
            .read(cx)
            .chat_active_session_for(self.session_id.as_deref(), cx);

        let compact = self.window_state.read(cx).compact;
        if self.composer_layout.0 != compact {
            self.composer_layout.0 = compact;
            self.composer
                .update(cx, |composer, cx| composer.set_compact(compact, cx));
        }
        let loading = self
            .workspace_store
            .read(cx)
            .chat_loading_for(self.session_id.as_deref(), cx);
        let surface = match (&active, loading) {
            (_, true) => SURFACE_SKELETON,
            (None, false) => SURFACE_EMPTY,
            (Some(_), false) => SURFACE_THREAD,
        };
        if surface == SURFACE_EMPTY {
            self.slogan_seed = None;
        }
        if !self.scene_shown && self.scene_ready(loading, cx) {
            self.scene_shown = true;
            let unseen = if now.saturating_duration_since(self.scene_at) >= SCENE_PATIENCE {
                SURFACE_SKELETON
            } else {
                SURFACE_NOTHING
            };
            self.scene.restart();
            self.motion.layers("chat-surface", unseen, 4, window, cx);
            self.timeline.update(cx, |timeline, cx| {
                timeline.settle_reveals(cx);
                cx.changed();
            });
            self.composer.update(cx, |_, cx| cx.changed());
            self.rail.update(cx, |_, cx| cx.changed());
        }
        let root = on_actions!(
            vstack()
                .id(self.scene.id("chat"))
                .fill()
                .min_width(0.0)
                .focus_target(&self.focus_handle)
                .capture_key_down(cx.handler(|this,_,_,cx|this.dismiss_highlight(cx)))
                .when(!self.is_side(), |root| {
                    root.background(if compact {
                        crate::material::content_surface(cx)
                    } else {
                        crate::material::canvas(cx)
                    })
                }),
            cx => Self::on_link_dialog, Self::on_move_thread_dialog,
            Self::on_revoke_self_settle, Self::on_show_agent_tools, Self::on_toggle_panel
        );

        if self.held {
            self.motion.forget("chat-surface");
        }
        let surface = if self.scene_shown {
            surface
        } else if now.saturating_duration_since(self.scene_at) >= SCENE_PATIENCE {
            SURFACE_SKELETON
        } else {
            window.request_animation_frame();
            SURFACE_NOTHING
        };
        let fade = self
            .motion
            .layers("chat-surface", surface, 4, window, cx)
            .fill()
            .stage(SURFACE_THREAD)
            .keyboard(self.focus_handle.clone());
        let mut layers = Vec::new();
        if fade.shows(SURFACE_SKELETON) {
            layers.push((
                SURFACE_SKELETON,
                vstack()
                    .fill()
                    .when_some(
                        self.workspace_store
                            .read(cx)
                            .history_error_for(self.session_id.as_deref())
                            .map(str::to_owned),
                        |container, error| container.child(block().pad_x(16.0).child(error)),
                    )
                    .child(crate::material::loading_skeleton(cx))
                    .widget(),
            ));
        }
        if fade.shows(SURFACE_EMPTY) {
            layers.push((
                SURFACE_EMPTY,
                kids!(vstack()
                    .fill(), if !compact && !self.is_side() => self.render_header(None, false, None, None, window, cx), self.render_empty_state(cx))
                    .widget(),
            ));
        }
        let composer_drawn = active.is_some() && !loading;
        if composer_drawn && !self.composer_drawn && self.focus_handle.is_focused(window) {
            cx.defer_in(window, |this, window, cx| this.focus_composer(window, cx));
        }
        self.composer_drawn = composer_drawn;
        if let Some(active) = active.filter(|_| !loading) {
            let thread = window.with_id(self.scene.id("chat-thread"), |window| {
                self.render_thread(active, window, cx)
            });
            layers.push((SURFACE_THREAD, thread.widget()));
        }
        let side_header = self.render_side_header(window, cx);
        kids!(
            root,
            ..side_header,
            fade.render(layers).fill_width().grow_min_h()
        )
    }
}

const SURFACE_SKELETON: usize = 0;
const SURFACE_EMPTY: usize = 1;
const SURFACE_THREAD: usize = 2;
const SURFACE_NOTHING: usize = 3;
const SCENE_PATIENCE: Duration = Duration::from_millis(300);

impl ChatView {
    pub(crate) fn appears(&self, cx: &ClientUi) -> bool {
        self.scene_shown
            || cx.clock().now().saturating_duration_since(self.scene_at) >= SCENE_PATIENCE
    }

    pub(crate) fn set_held(this: &Model<Self>, held: bool, cx: &mut ClientUi) {
        if this.read(cx).held != held {
            this.update(cx, |chat, cx| {
                chat.held = held;
                cx.changed();
            });
        }
    }

    fn scene_ready(&self, loading: bool, cx: &ClientUi) -> bool {
        !loading && (self.session_id.is_none() || self.timeline.read(cx).scene_ready(cx))
    }

    fn sync_rail(&mut self, cx: &mut ClientUi) {
        let revision = self
            .workspace_store
            .read(cx)
            .entries_revision_for(self.session_id.as_deref(), cx);
        if !std::mem::take(&mut self.rail_stale) && revision == self.entries_revision {
            return;
        }
        self.entries_revision = revision;
        self.rail.update(cx, |rail, cx| rail.sync(cx));
    }
}

impl ChatView {
    fn render_thread(
        &mut self,
        (title, cwd, is_draft): (String, std::path::PathBuf, bool),
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> impl IntoWidget + use<> {
        let compact = self.window_state.read(cx).compact;
        let title = if is_draft { None } else { Some(title) };
        let agents = {
            let store = self.workspace_store.read(cx);
            self.session_id
                .as_deref()
                .map(|id| crate::agents_panel::Agents::of(store, id, cx))
                .filter(|agents| !agents.is_empty())
        };
        let header = self.render_header(
            title,
            is_draft,
            Some(cwd.clone()),
            agents.as_ref(),
            window,
            cx,
        );
        let body = self.render_body(self.width, (&cwd, is_draft, agents), window, cx);
        kids!(vstack()
            .fill(), if !compact && !self.is_side() => header, block().grow_min_h().fill_width().child(body))
    }

    fn render_body(
        &mut self,
        width: f32,
        (cwd, is_draft, agents): (&Path, bool, Option<crate::agents_panel::Agents>),
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let compact = self.window_state.read(cx).compact;
        let rail_cards = self.rail.read(cx).cards(cx);
        let layout =
            rail::BodyLayout::of(width, !rail_cards.is_empty(), self.side_share(cx), compact);
        let presence = self.motion.transition(
            "chat-rail",
            if layout.rail() { 1f32 } else { 0. },
            window,
            cx,
        );
        let side_presence = self.motion.transition(
            "chat-side",
            if layout.side() { 1f32 } else { 0. },
            window,
            cx,
        );
        self.body = layout.at(presence, side_presence);
        self.overhang = self.list_overhang(width);
        let overhang = self.overhang;
        let shift = self.body.shift();
        if self.composer_layout.1 != shift {
            self.composer_layout.1 = shift;
            self.composer.update(cx, |composer, cx| {
                composer.set_column_shift(shift);
                cx.changed()
            });
        }
        let rail_layout = rail::RailLayout {
            body: self.body,
            cards: rail_cards,
        };
        if rail_layout != self.rail_layout {
            self.rail_layout = rail_layout.clone();
            self.rail.update(cx, |rail, cx| {
                rail.set_layout(rail_layout);
                cx.changed()
            });
        }
        let mut side = self.render_side(window, cx);
        let phone_strip =
            self.render_phone_strip(agents.as_ref(), &self.rail_layout.cards.clone(), window, cx);
        let phone_strip_height = phone_strip.as_ref().map_or(0., |(_, progress)| {
            (crate::material::bar_height(crate::material::Bar::Toolbar, true)) * *progress
        });
        let phone_strip = phone_strip.map(|(strip, _)| strip);
        let panel = self
            .workspace_store
            .read(cx)
            .panel_state_for(self.session_id.as_deref());
        let terminal_open =
            panel.terminal_open && !self.window_state.read(cx).compact && !self.is_side();
        let terminal_height = panel.terminal_height;
        let timeline_layout = TimelineLayout {
            width,
            overhang,
            shift,
            strip: phone_strip_height,
            cwd: cwd.to_path_buf(),
            is_draft,
        };
        if timeline_layout != self.timeline_layout {
            self.timeline_layout = timeline_layout.clone();
            self.timeline.update(cx, |timeline, cx| {
                timeline.set_layout(timeline_layout);
                cx.changed()
            });
        }

        let composer = self.side_origins.mark(
            side_question::COMPOSER_ORIGIN,
            crate::material::radius_card(cx),
            self.composer.clone(),
        );
        let deliveries = self
            .workspace_store
            .read(cx)
            .delivery_messages_for(self.session_id.as_deref(), cx);
        let waiting = !self
            .workspace_store
            .read(cx)
            .connection_state()
            .is_connected();
        let mut delivery_rows = Vec::new();
        let (padding_y, padding_x) = crate::material::user_bubble_padding(compact);
        for (key, text, failure, acknowledged) in deliveries {
            let retry_key = key.clone();
            let discard_key = key.clone();
            let retry_store = self.workspace_store.clone();
            let discard_store = self.workspace_store.clone();
            let motion = self.motion.scope(format!("delivery-{key}"));
            let text_color = motion.transition(
                "text",
                if acknowledged {
                    cx.theme().foreground
                } else {
                    cx.theme().muted_foreground
                },
                window,
                cx,
            );
            let status = (failure.is_some() || !acknowledged).then(|| {
                let line = failure.clone().unwrap_or_else(|| {
                    tr_s!(if waiting {
                        "chat.waiting_connection"
                    } else {
                        "chat.sending"
                    })
                });
                (line, failure.is_some())
            });
            let status = motion.shown("status", status, window, cx).map(|status| {
                let (danger, muted) = (cx.theme().danger_foreground, cx.theme().muted_foreground);
                let line = motion.cross_fade(
                    "status-line",
                    status.value.clone(),
                    window,
                    cx,
                    move |(line, failed), _, cx| {
                        block()
                            .text_secondary(false, cx)
                            .ink(if *failed { danger } else { muted })
                            .child(line.clone())
                            .widget()
                    },
                );
                status.fold(hstack().pad_top(4.0).justify_end().child(line))
            });
            let actions = motion.fold_if("actions", failure.is_some(), window, cx, |_, _| {
                kids!(
                    hstack().pad_top(4.0).justify_end().gap(8.0),
                    Button::new(ss!("retry-{key}"))
                        .motion(&motion)
                        .ghost_sm()
                        .dbg("retry-delivery")
                        .label(tr!("chat.retry_delivery"))
                        .on_activate(update_cb!(retry_store => |store, cx| store.retry_delivery(&retry_key, cx))),
                    Button::new(ss!("discard-{key}"))
                        .motion(&motion)
                        .ghost_sm()
                        .dbg("discard-delivery")
                        .label(tr!("chat.discard_delivery"))
                        .on_activate(update_cb!(discard_store => |store, _| store.discard_delivery(&discard_key)))
                )
            });
            delivery_rows.push(kids!(
                vstack()
                    .id(ss!("delivery-{key}"))
                    .dbg("pending-delivery-bubble")
                    .fill_width()
                    .max_width(CONTENT_MAX_WIDTH)
                    .items_end(),
                block()
                    .max_width(crate::scene::fraction(0.75))
                    .pad_x(padding_x)
                    .pad_y(padding_y)
                    .text_token(&crate::typography::chat_prose(cx))
                    .round(crate::material::radius_user_bubble())
                    .background(crate::material::user_bubble_fill(cx))
                    .ink(text_color)
                    .child(text),
                ..status,
                ..actions
            ));
        }

        let delivery_inset = crate::scene::em(1.);
        let new_page = is_draft
            && !compact
            && !self.is_side()
            && delivery_rows.is_empty()
            && self.timeline.read(cx).rows.is_empty();
        if !new_page {
            self.slogan_seed = None;
        }
        let side_slot = rail::Slots {
            below_card: self.composer_below_card.clone(),
            slots: side.card.take().into_iter().collect(),
        };
        let main = kids!(
            vstack()
                .full_min_h()
                .on_action(cx.handler(|this, action, window, cx| {
                    this.timeline
                        .update(cx, |timeline, cx| timeline.on_link_url(action, window, cx))
                }))
                .on_action(cx.handler(|this, action, window, cx| {
                    this.timeline.update(cx, |timeline, cx| {
                        timeline.on_open_rewind(action, window, cx)
                    })
                }))
                .on_action(cx.handler(|this, action, window, cx| {
                    this.timeline.update(cx, |timeline, cx| {
                        timeline.on_fork_through_turn(action, window, cx)
                    })
                }))
                .on_action(cx.handler(|this, _: &QuoteSelection, window, cx| {
                    this.quote_selection(window, cx)
                }))
                .on_action(cx.handler(|this, _: &AskAboutSelection, window, cx| {
                    this.ask_about_selection(window, cx)
                }))
                .on_action(cx.handler(|this, action, window, cx| {
                    this.timeline.update(cx, |timeline, cx| {
                        timeline.on_copy_whole_output(action, window, cx)
                    })
                }))
                .on_action(cx.handler(|this, action, window, cx| {
                    this.timeline.update(cx, |timeline, cx| {
                        timeline.on_save_whole_output(action, window, cx)
                    })
                }))
                .on_action(cx.handler(|this, action, window, cx| {
                    this.timeline.update(cx, |timeline, cx| {
                        timeline.on_open_file_diff(action, window, cx)
                    })
                }))
                .map_view(|main| {
                    let composer = block()
                        .id_dbg("chat-composer")
                        .fill_width()
                        .vertical()
                        .min_height(0.0)
                        .capture_any_mouse_down(
                            cx.handler(|this, _, _, cx| this.dismiss_highlight(cx)),
                        )
                        .child(composer);
                    if new_page {
                        return kids!(
                            main,
                            block()
                                .absolute()
                                .size(0.0)
                                .clip()
                                .child(self.timeline.clone()),
                            self.render_new_thread_page(composer.widget(), shift, cx,)
                        );
                    }
                    kids!(
                        main,
                        kids!(
                            block()
                                .id("timeline")
                                .dbg("chat-timeline")
                                .vertical()
                                .grow_min_h(),
                            self.timeline.clone(),
                            ..phone_strip
                        ),
                        vstack()
                            .fill_width()
                            .max_height(200.)
                            .id("pending-deliveries")
                            .items_center()
                            .overflow_y_scroll()
                            .pad_x(delivery_inset)
                            .pad_right(delivery_inset + shift)
                            .gap(8.0)
                            .children(delivery_rows),
                        composer
                    )
                }),
            self.rail.clone(),
            side_slot
        );
        let main = self.cover_with_side(main.widget(), side);

        let compact = self.window_state.read(cx).compact;
        let animate = compact == self.terminal_glide_compact;
        self.terminal_glide_compact = compact;
        let glide = self.terminal_glide.sample(
            &[
                crate::motion::resize_glide::Panel::flex(true),
                crate::motion::resize_glide::Panel::sized(terminal_height, terminal_open),
            ],
            animate,
            &self.terminal_split,
            window,
            cx,
        );
        let drawer = glide.mounted(1).then(|| {
            let drawer = self.terminal_drawer.clone();
            let width = window.viewport_size().width;
            if !drawer.read(cx).is_size(width, terminal_height) {
                drawer.update(cx, |drawer, cx| drawer.resize(width, terminal_height, cx));
            }
            crate::widgets::split::Pane::new(glide.range(1, 120.0..600.), glide.hold(1, drawer))
                .preferred(terminal_height)
        });
        let drawer_resize = self.terminal_drawer.clone();
        let width = window.viewport_size().width;
        let resized = move |state: &Model<crate::widgets::split::SplitState>, cx: &mut ClientUi| {
            let height = state.read(cx).sizes().get(1).copied();
            if let Some(height) = height {
                drawer_resize.update(cx, |drawer, cx| drawer.resize(width, height, cx));
            }
        };
        crate::widgets::split::Split::new(
            "chat-terminal-panels",
            crate::scene::Axis::Vertical,
            &self.terminal_split,
            crate::widgets::split::Pane::new(
                glide.range(0, crate::widgets::split::MIN_PANE..f32::MAX),
                glide.hold(0, main),
            ),
            drawer,
        )
        .on_reset(|state, cx| {
            state.update(cx, |state, cx| {
                state.set(1, tcode_protocol::terminal::DEFAULT_TERMINAL_HEIGHT, cx)
            })
        })
        .on_resize(resized)
        .widget()
    }
}

#[cfg(test)]
pub(crate) mod tests;
