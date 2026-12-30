use super::*;
use crate::markdown::SelectionGesture;
use crate::motion::STEP;
use gpui::WeakEntity;

mod directory;
mod expansion;
mod glide;
mod list;
mod messages;
mod notices;
mod outbound;
mod pull_request;
mod quote;
mod render;
mod residency;
mod rewind;
pub(super) mod rows;
mod spine;

use crate::motion::list_rows::{Arrival, Glide, RowGlide};
pub(super) use expansion::{
    AutoActivityExpansions, AutoActivityRecency, auto_activity_snapshot_keys,
};
pub(super) use render::{ActivityRow, FullOutput, WithheldLoad};
pub(super) use residency::{
    PendingMarkdownBuild, tail_row_window, transcript_selection, viewport_row_window,
};

#[derive(Clone)]
pub(super) struct LeftRow {
    pub(super) row: TimelineRow,
    pub(super) turn: TurnMeta,
    pub(super) own: Vec<Arc<TimelineEntry>>,
}

pub(in crate::chat) struct CallbackDraft {
    pub(in crate::chat) child_id: String,
    pub(in crate::chat) request_id: String,
    pub(in crate::chat) questions: Vec<agent::UserInputQuestion>,
    pub(in crate::chat) index: usize,
    pub(in crate::chat) selections: HashMap<String, Vec<String>>,
    pub(in crate::chat) input: Entity<crate::widgets::input::TextareaState>,
    pub(in crate::chat) _events: gpui::Subscription,
}

pub(crate) struct TimelineView {
    pub(in crate::chat) workspace_store: Entity<WorkspaceStore>,
    pub(in crate::chat) window_state: Entity<WindowState>,
    pub(in crate::chat) session_id: Option<String>,
    chat: WeakEntity<ChatView>,
    lead: Option<WeakEntity<ChatView>>,
    layout: TimelineLayout,
    pub(in crate::chat) scene: crate::motion::Epoch,
    pub(in crate::chat) motion: crate::motion::owned::Owned,
    pub(in crate::chat) list_state: ListState,
    spine: Entity<spine::SpineView>,
    reading_origin: Option<directory::ReadingOrigin>,
    followed: crate::scroll::FollowedList,
    pub(in crate::chat) timeline_stale: bool,
    timeline_revision: Option<u64>,
    pub(in crate::chat) history_placeholder_height: gpui::Pixels,
    history_turn_height: Option<gpui::Pixels>,
    history_unheld: Option<usize>,
    history_turn_height_stale: bool,
    had_unloaded_history: bool,
    pub(in crate::chat) reservation_scroll_back: Option<ReservationScrollBack>,
    pub(in crate::chat) carried_anchor: bool,
    pub(in crate::chat) rows: Vec<TimelineRow>,
    pub(in crate::chat) turn_index_cache: TurnIndexCache,
    pub(in crate::chat) rows_motion: crate::motion::list_rows::ListRows<bool, LeftRow>,
    pub(in crate::chat) row_folds: Vec<AnyElement>,
    pub(in crate::chat) shared: crate::motion::shared::SharedMoves,
    pub(in crate::chat) side_origins: crate::motion::expand::Origins,
    pub(in crate::chat) timeline_folds: u64,
    pub(in crate::chat) rows_regrouped: bool,
    pub(in crate::chat) shown_deliveries: Vec<String>,
    pub(in crate::chat) deciding_plan: Option<String>,
    pub(in crate::chat) callback_drafts: RefCell<HashMap<String, CallbackDraft>>,
    pub(in crate::chat) callback_requests: (bool, Vec<(String, String)>, usize),
    pub(in crate::chat) md_states: HashMap<String, MdState>,
    pub(in crate::chat) visuals: HashMap<String, components::visualize::Visual>,
    pub(in crate::chat) selection: Entity<SelectionDocument>,
    entry_ends: Option<[(String, usize); 2]>,
    selection_hold: Option<bool>,
    pub(in crate::chat) pending_md_builds: HashMap<String, PendingMarkdownBuild>,
    pub(in crate::chat) next_md_build_generation: u64,
    pub(in crate::chat) markdown_visible_rows: Range<usize>,
    pub(in crate::chat) markdown_scroll_top: Option<usize>,
    pub(in crate::chat) painted_rows: Rc<Cell<Option<(usize, usize)>>>,
    pub(in crate::chat) painted_tail_start: Option<usize>,
    pub(in crate::chat) expanded: HashSet<String>,
    /// Cards whose clamped body was drawn taller than the clamp.
    pub(in crate::chat) overflowing: HashSet<String>,
    pub(in crate::chat) rewind_panel: Option<rewind::RewindPanelState>,
    pub(in crate::chat) auto_activity_expansions: AutoActivityExpansions,
    pub(in crate::chat) command_panels: RefCell<CommandPanelCache>,
    pub(in crate::chat) live_outputs: HashMap<String, tools::shell::LiveOutput>,
    pub(in crate::chat) inline_diffs: InlineDiffCache,
    pub(in crate::chat) tool_texts: tools::DerivedTexts,
    pub(in crate::chat) full_outputs: HashMap<String, FullOutput>,
    pub(in crate::chat) withheld_loads: HashMap<u64, WithheldLoad>,
    pub(in crate::chat) copy_when_loaded: Option<String>,
    pub(in crate::chat) hover: crate::motion::ListHover,
    pub(in crate::chat) list_scroll: crate::motion::ListScroll,
    pub(in crate::chat) sent_message: Option<(String, String)>,
    pub(in crate::chat) session_key: Option<String>,
    pub(in crate::chat) highlighted_turn: Option<usize>,
    pub(in crate::chat) located: Option<String>,
    located_unmark: Option<gpui::Task<()>>,
    pending_locate: Option<String>,
    quote_highlight: Option<quote::QuoteHighlight>,
    pending_quote: Option<(tcode_core::quote::QuoteSource, String)>,
    missing_quote: Option<SharedString>,
    pub(in crate::chat) copied: CopiedMark,
    pub(in crate::chat) capture: Option<CaptureSession>,
    machines: crate::machines::Followed,
    machine_lines: Vec<(String, crate::machines::Standing, Vec<String>, bool, u64)>,
    asked_elsewhere: Vec<(Entity<WorkspaceStore>, String)>,
    asking: Vec<String>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, Default, PartialEq)]
pub(in crate::chat) struct TimelineLayout {
    pub(in crate::chat) width: gpui::Pixels,
    pub(in crate::chat) overhang: gpui::Pixels,
    pub(in crate::chat) shift: gpui::Pixels,
    pub(in crate::chat) strip: gpui::Pixels,
    pub(in crate::chat) cwd: PathBuf,
    pub(in crate::chat) is_draft: bool,
}

impl TimelineView {
    pub(in crate::chat) fn new(
        workspace_store: Entity<WorkspaceStore>,
        window_state: Entity<WindowState>,
        session_id: Option<String>,
        scene: &crate::motion::Epoch,
        chat: WeakEntity<ChatView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let height = f32::from(window.bounds().size.height);
        let overdraw = timeline_overdraw(height);
        let list_state = ListState::new(0, ListAlignment::Bottom, px(overdraw)).measure_all();
        list_state.set_follow_mode(FollowMode::Tail);
        let timeline = cx.entity().downgrade();
        let list_scroll = crate::motion::ListScroll::default();
        let glide = list_scroll.clone();
        list_state.set_scroll_handler(move |event, window, cx| {
            glide.cancel();
            let visible_rows = event.visible_range.clone();
            let timeline = timeline.clone();
            window.defer(cx, move |_, cx| {
                let _ = timeline.update(cx, |timeline, cx| {
                    if timeline.window_state.read(cx).compact && timeline.located.take().is_some() {
                        cx.notify();
                    }
                    timeline.set_markdown_visible_rows(visible_rows, cx);
                });
            });
        });
        let selection = transcript_selection(cx.entity().downgrade(), cx);
        let subscriptions = vec![
            cx.observe(&workspace_store, |this, _, cx| {
                this.timeline_stale = true;
                cx.notify();
            }),
            cx.on_release(|this, cx| {
                for (store, thread) in std::mem::take(&mut this.asked_elsewhere) {
                    store.update(cx, |store, _| store.release_status(&thread));
                }
            }),
            cx.subscribe(&selection, |this, _, gesture, cx| {
                this.hold_still_for_selection(*gesture, cx)
            }),
        ];
        let spine =
            cx.new(|_| spine::SpineView::new(workspace_store.clone(), session_id.clone(), scene));
        let mut this = Self {
            spine,
            reading_origin: None,
            workspace_store,
            window_state,
            session_id,
            chat,
            lead: None,
            layout: TimelineLayout::default(),
            motion: crate::motion::owned::Owned::in_scene(scene),
            scene: scene.clone(),
            followed: crate::scroll::FollowedList::new(&list_state),
            list_state,
            timeline_stale: false,
            timeline_revision: None,
            history_placeholder_height: px(0.),
            history_turn_height: None,
            history_unheld: None,
            history_turn_height_stale: false,
            had_unloaded_history: false,
            reservation_scroll_back: None,
            carried_anchor: false,
            rows: Vec::new(),
            turn_index_cache: TurnIndexCache::default(),
            rows_motion: crate::motion::list_rows::ListRows::over(STEP).in_scene(scene),
            row_folds: Vec::new(),
            shared: crate::motion::shared::SharedMoves::in_scene(scene),
            side_origins: crate::motion::expand::Origins::in_scene(scene),
            timeline_folds: 0,
            rows_regrouped: false,
            shown_deliveries: Vec::new(),
            deciding_plan: None,
            callback_drafts: RefCell::default(),
            callback_requests: Default::default(),
            md_states: HashMap::new(),
            visuals: HashMap::new(),
            selection,
            entry_ends: None,
            selection_hold: None,
            pending_md_builds: HashMap::new(),
            next_md_build_generation: 0,
            markdown_visible_rows: 0..0,
            markdown_scroll_top: None,
            painted_rows: Rc::default(),
            painted_tail_start: None,
            expanded: HashSet::new(),
            overflowing: HashSet::new(),
            rewind_panel: None,
            auto_activity_expansions: AutoActivityExpansions::default(),
            command_panels: RefCell::new(CommandPanelCache::new()),
            live_outputs: HashMap::new(),
            inline_diffs: InlineDiffCache::new(),
            tool_texts: tools::DerivedTexts::default(),
            full_outputs: HashMap::new(),
            withheld_loads: HashMap::new(),
            copy_when_loaded: None,
            located: None,
            located_unmark: None,
            pending_locate: None,
            quote_highlight: None,
            pending_quote: None,
            missing_quote: None,
            hover: crate::motion::ListHover::new(crate::material::HOVER).in_scene(scene),
            list_scroll,
            sent_message: None,
            session_key: None,
            highlighted_turn: None,
            copied: CopiedMark::default(),
            capture: None,
            machines: Default::default(),
            machine_lines: Vec::new(),
            asked_elsewhere: Vec::new(),
            asking: Vec::new(),
            _subscriptions: subscriptions,
        };
        this.sync_markdown_states(cx);
        this
    }

    pub(in crate::chat) fn set_session(
        &mut self,
        session_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.spine
            .update(cx, |spine, cx| spine.set_session(session_id.clone(), cx));
        self.session_id = session_id;
        self.clear_selection(cx);
        self.pending_locate = None;
        self.reading_origin = None;
        self.timeline_stale = true;
        cx.notify();
    }

    pub(in crate::chat) fn set_lead(&mut self, lead: WeakEntity<ChatView>) {
        self.lead = Some(lead);
    }

    fn hold_still_for_selection(&mut self, gesture: SelectionGesture, cx: &mut Context<Self>) {
        match gesture {
            SelectionGesture::Began => {
                self.selection_hold = Some(self.list_state.is_following_tail());
                let scrolled = -self.list_state.scroll_px_offset_for_scrollbar().y;
                self.list_state.set_follow_mode(FollowMode::Normal);
                self.list_state.scroll_to(ListOffset::default());
                self.list_state.scroll_by(scrolled);
            }
            SelectionGesture::Ended => {
                let Some(was_following) = self.selection_hold.take() else {
                    return;
                };
                let here = self.list_state.logical_scroll_top();
                self.list_state.set_follow_mode(FollowMode::Tail);
                if !was_following || self.selection.read(cx).has_selection() {
                    self.list_state.pause_following_tail();
                    self.list_state.scroll_to(here);
                }
                cx.notify();
            }
        }
    }

    pub(in crate::chat) fn set_layout(&mut self, layout: TimelineLayout) {
        if layout.strip != self.layout.strip
            && let Some(last) = self.rows.len().checked_sub(1)
        {
            self.list_state.remeasure_items(last..last + 1);
        }
        self.layout = layout;
    }

    pub(in crate::chat) fn is_side(&self) -> bool {
        self.lead.is_some()
    }

    pub(in crate::chat) fn side_lead(&self) -> Option<Entity<ChatView>> {
        self.lead.as_ref()?.upgrade()
    }

    pub(in crate::chat) fn agent_host(&self, cx: &App) -> Option<Entity<ChatView>> {
        super::side::agent_host(
            &self.chat,
            self.lead.as_ref(),
            self.session_id.is_some(),
            &self.window_state,
            cx,
        )
    }

    pub(in crate::chat) fn dismiss_highlight(&mut self, cx: &mut Context<Self>) {
        let quote = self.dismiss_quote_highlight(cx);
        if self.highlighted_turn.take().is_some() || quote {
            cx.notify();
        }
    }

    pub(in crate::chat) fn settle_reveals(&self, cx: &mut App) {
        for md in self.md_states.values() {
            md.settle(cx);
        }
    }

    pub(in crate::chat) fn scene_ready(&self, cx: &App) -> bool {
        let Some(session_id) = self.session_id.as_deref() else {
            return true;
        };
        let store = self.workspace_store.read(cx);
        store.timeline_settled_for(session_id)
            && !self.timeline_stale
            && store.timeline_revision_for(Some(session_id), cx) == self.timeline_revision
            && (self.rows.is_empty() || self.painted_rows.get().is_some())
            && self.pending_md_builds.is_empty()
            && !self
                .md_states
                .values()
                .any(|md| md.state.read(cx).drawing_first_diagrams())
            && !self.carried_anchor
            && self.reservation_scroll_back.is_none()
    }
}

impl Render for TimelineView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.motion.sweep();
        self.side_origins.begin_frame();
        let revision = self
            .workspace_store
            .read(cx)
            .timeline_revision_for(self.session_id.as_deref(), cx);
        if revision != self.timeline_revision {
            self.timeline_revision = revision;
            self.timeline_stale = true;
        }
        if self.timeline_stale {
            self.sync_markdown_states(cx);
        }
        self.sync_callback_requests(cx);
        self.remeasure_asking_runs(cx);
        self.follow_machines(cx);
        self.land_sent_message(cx);
        self.land_quote(window, cx);
        self.land_located(cx);
        self.inline_diffs.sweep();
        self.tool_texts.sweep(&cx.theme().highlight_theme);
        for key in self.rows_motion.settle(window, cx) {
            if let Some(row) = self.rows.iter().position(|row| row.identity == key) {
                self.list_state.remeasure_items(row..row + 1);
            }
        }
        self.painted_rows.set(None);
        self.shared
            .begin_frame(self.list_state.viewport_bounds(), cx);
        if self.carried_anchor {
            self.carried_anchor = !settle_carried_anchor(&self.list_state);
            if self.carried_anchor {
                let timeline = cx.entity().downgrade();
                window.on_next_frame(move |_, cx| {
                    let _ = timeline.update(cx, |_, cx| cx.notify());
                });
            }
        }
        self.list_scroll.step(&self.list_state, window, cx);
        let show_jump_to_latest =
            jump_to_latest_visible(&self.list_state) && !self.list_scroll.running();
        self.sync_markdown_scroll_position(cx);
        self.apply_reservation_scroll_back(window, cx);
        let timeline = cx.entity().downgrade();
        window.defer(cx, move |_, cx| {
            let Some(timeline) = timeline.upgrade() else {
                return;
            };
            let measured = timeline
                .read(cx)
                .history_turn_height_due()
                .then(|| timeline.read(cx).measure_history_turn_height())
                .flatten();
            if let Some(height) = measured {
                timeline.update(cx, |timeline, cx| {
                    timeline.history_turn_height = Some(height);
                    timeline.history_turn_height_stale = false;
                    cx.notify();
                });
            }
            let timeline = timeline.read(cx);
            if timeline.capture.is_some() {
                return;
            }
            let Some(screens) =
                history_screens_covered(&timeline.list_state, timeline.leading_space())
            else {
                return;
            };
            let following_tail = timeline.list_state.is_following_tail();
            let store = timeline.workspace_store.clone();
            let session_id = timeline.session_id.clone();
            if store.read(cx).history_window_changes_for(
                session_id.as_deref(),
                screens,
                following_tail,
            ) {
                store.update(cx, |store, cx| {
                    store.update_history_window_for(
                        session_id.as_deref(),
                        screens,
                        following_tail,
                        cx,
                    );
                });
            }
        });
        let placeholder = self.history_reservation_height(window, cx);
        if placeholder != self.history_placeholder_height && !self.rows.is_empty() {
            let anchor = self.list_state.logical_scroll_top();
            let following = self.list_state.is_following_tail();
            self.list_state.remeasure_items(0..1);
            if anchor.item_ix == 0 && !following {
                if self.sees_only_reservation(anchor.offset_in_item) {
                    self.carried_anchor = true;
                } else {
                    self.list_state.scroll_to(ListOffset {
                        item_ix: 0,
                        offset_in_item: (anchor.offset_in_item + placeholder
                            - self.history_placeholder_height)
                            .max(px(0.)),
                    });
                }
            }
            self.history_placeholder_height = placeholder;
        }
        let element = self.render_timeline(window, cx);
        self.shown_deliveries = self
            .workspace_store
            .read(cx)
            .delivery_messages_for(self.session_id.as_deref(), cx)
            .into_iter()
            .map(|(key, ..)| key)
            .collect();
        v_flex()
            .grow_min_h()
            .w_full()
            .relative()
            .child(element)
            .child(self.render_settle_canvas(show_jump_to_latest, cx))
            .children(self.render_directory_pill(show_jump_to_latest, window, cx))
            .children(self.render_scroll_pill(show_jump_to_latest, window, cx))
    }
}

impl TimelineView {
    pub(super) fn column_insets(&self, cx: &App) -> (gpui::Pixels, gpui::Pixels) {
        let inset = px(if self.window_state.read(cx).compact {
            crate::material::COMPACT_PAGE_INSET
        } else {
            CONTENT_MIN_PADDING
        });
        (inset, inset + self.layout.shift + self.layout.overhang)
    }

    fn render_timeline(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let compact = self.window_state.read(cx).compact;
        let TimelineLayout {
            width,
            overhang,
            ref cwd,
            is_draft,
            ..
        } = self.layout;
        let cwd = cwd.clone();
        if compact && is_draft && self.rows.is_empty() {
            return self.render_compact_draft_empty(&cwd, cx);
        }
        let timeline = self.render_timeline_list(&cwd, cx);
        v_flex()
            .grow_min_h()
            .relative()
            .when(overhang > px(0.), |timeline| timeline.w(width + overhang))
            .pb(timeline_bottom_inset(cx))
            .child(
                self.motion
                    .keep::<crate::motion::bounce::BounceState>("timeline-bounce")
                    .render(
                        "timeline-bounce",
                        SelectionArea::new(&self.selection, timeline)
                            .items(self.quote_items(cx))
                            .flex()
                            .flex_col()
                            .grow_min_h(),
                        |content| {
                            crate::scroll::page_viewport("timeline-bounce", &self.followed, content)
                        },
                    ),
            )
            .when(!compact && !self.is_side(), |timeline| {
                timeline.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .bottom(timeline_bottom_inset(cx))
                        .w(px(spine::SLOT))
                        .child(self.spine.clone()),
                )
            })
            .when(!window.is_inspector_picking(cx), |timeline| {
                let side = self.is_side();
                let (left, right) = self.column_insets(cx);
                timeline.child(
                    v_flex()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .bottom(timeline_bottom_inset(cx))
                        .items_center()
                        .pl(left)
                        .pr(right)
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .full_min()
                                .max_w(px(CONTENT_MAX_WIDTH))
                                .child(
                                    div()
                                        .dbg(if side {
                                            "chat-side-track"
                                        } else {
                                            "chat-track"
                                        })
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(gpui::relative(1.))
                                        .w(TRACK)
                                        .child(
                                            Scrollbar::vertical(&self.list_state)
                                                .id("timeline-scrollbar")
                                                .motion(&self.motion)
                                                .viewport_from_layout(),
                                        ),
                                ),
                        ),
                )
            })
            .into_any_element()
    }

    fn turn_being_read(&self, painted: Range<usize>) -> Option<usize> {
        let viewport = self.list_state.viewport_bounds();
        let middle = viewport.center().y;
        let on_screen = |index: usize| {
            self.list_state
                .bounds_for_item(index)
                .filter(|row| row.top() < viewport.bottom() && row.bottom() > viewport.top())
        };
        let last = self.rows.len().checked_sub(1)?;
        let offset = self.list_state.scroll_px_offset_for_scrollbar().y;
        let at_end = self.at_end();
        let at_start = offset >= px(-1.);
        let index = if at_end {
            last
        } else if at_start {
            0
        } else {
            painted
                .clone()
                .filter(|index| self.rows.get(*index).is_some_and(|row| row.first_in_turn))
                .filter_map(|index| {
                    let row = on_screen(index)?;
                    Some((index, f32::from(row.center().y - middle).abs()))
                })
                .min_by(|(_, a), (_, b)| a.total_cmp(b))
                .map(|(index, _)| index)
                .or_else(|| {
                    painted.clone().find(|index| {
                        on_screen(*index)
                            .is_some_and(|row| row.top() <= middle && middle < row.bottom())
                    })
                })
                .unwrap_or(painted.start)
        };
        Some(self.rows.get(index)?.turn)
    }

    fn render_settle_canvas(
        &self,
        show_jump_to_latest: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Canvas<()> {
        let list = self.list_state.clone();
        let glide = self.list_scroll.clone();
        let view = cx.entity().downgrade();
        let painted = self.painted_rows.clone();
        gpui::canvas(
            move |_, window, cx| {
                if (jump_to_latest_visible(&list) && !glide.running()) != show_jump_to_latest {
                    let view = view.clone();
                    window.defer(cx, move |_, cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
                let painted = painted.get();
                window.defer(cx, move |_, cx| {
                    let Some(view) = view.upgrade() else {
                        return;
                    };
                    let timeline = view.read(cx);
                    if let Some(turn) =
                        painted.and_then(|(start, end)| timeline.turn_being_read(start..end))
                    {
                        timeline
                            .spine
                            .clone()
                            .update(cx, |spine, cx| spine.set_reading(turn, cx));
                    }
                    let timeline = view.read(cx);
                    let panels = timeline.command_panels.borrow_mut().settle();
                    let painted =
                        painted.and_then(|(start, end)| timeline.painted_rows_change(start..end));
                    if panels.is_empty() && painted.is_none() {
                        return;
                    }
                    view.update(cx, |timeline, cx| {
                        timeline.apply_command_panel_changes(panels, cx);
                        if let Some(painted) = painted {
                            timeline.adopt_painted_rows(painted, cx);
                        }
                    });
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }
}

pub(super) const TURN_GAP: f32 = 36.;
pub(super) const SEGMENT_GAP: f32 = 16.;

pub(super) fn history_screens_covered(list: &ListState, leading: gpui::Pixels) -> Option<f32> {
    let height = list.viewport_bounds().size.height;
    (height > px(0.)).then(|| {
        let above = -list.scroll_px_offset_for_scrollbar().y - leading;
        f32::from(above.max(px(0.))) / f32::from(height)
    })
}

pub(super) fn jump_to_latest_visible(list: &ListState) -> bool {
    let height = list.viewport_bounds().size.height;
    height > px(0.)
        && list.max_offset_for_scrollbar().y + list.scroll_px_offset_for_scrollbar().y > height
}

pub(super) fn settle_carried_anchor(list: &ListState) -> bool {
    if list.is_following_tail() {
        return true;
    }
    let mut anchor = list.logical_scroll_top();
    let start = anchor.item_ix;
    let settled = loop {
        if anchor.item_ix + 1 >= list.item_count() {
            break true;
        }
        let Some(bounds) = list.bounds_for_item(anchor.item_ix) else {
            break false;
        };
        if anchor.offset_in_item < bounds.size.height {
            break true;
        }
        anchor.offset_in_item -= bounds.size.height;
        anchor.item_ix += 1;
    };
    if anchor.item_ix != start {
        list.scroll_to(anchor);
    }
    settled
}

pub(super) fn capture_scrolled(list: &ListState) -> gpui::Pixels {
    (-list.scroll_px_offset_for_scrollbar().y).min(list.max_offset_for_scrollbar().y)
}

pub(super) struct CaptureSession {
    anchor: ListOffset,
    following: bool,
    origin: ListOffset,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaptureScroll {
    pub reached: gpui::Pixels,
    pub moved: bool,
}

impl TimelineView {
    pub(crate) fn capture_viewport(&self) -> Option<gpui::Bounds<gpui::Pixels>> {
        let bounds = self.list_state.viewport_bounds();
        (!self.rows.is_empty() && bounds.size.height > px(0.) && bounds.size.width > px(0.))
            .then_some(bounds)
    }

    pub(crate) fn capture_begin(&mut self, cx: &mut Context<Self>) -> bool {
        if self.capture_viewport().is_none() {
            return false;
        }
        if self.capture.is_none() {
            let list = &self.list_state;
            let anchor = list.logical_scroll_top();
            let following = list.is_following_tail();
            list.set_follow_mode(FollowMode::Normal);
            if anchor.item_ix >= list.item_count() {
                list.scroll_by(-list.viewport_bounds().size.height);
            }
            self.capture = Some(CaptureSession {
                anchor,
                following,
                origin: list.logical_scroll_top(),
            });
            self.rows_motion.clear();
            self.reservation_scroll_back = None;
            cx.notify();
        }
        true
    }

    pub(crate) fn capture_scroll(
        &mut self,
        offset: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> Option<CaptureScroll> {
        let session = self.capture.as_ref()?;
        let list = &self.list_state;
        let before = list.logical_scroll_top();
        list.scroll_to(session.origin);
        let origin = -list.scroll_px_offset_for_scrollbar().y;
        let end = list.max_offset_for_scrollbar().y;
        let target = (origin + offset)
            .min(end)
            .max(self.history_placeholder_height)
            .max(px(0.));
        list.scroll_by(target - origin);
        let after = list.logical_scroll_top();
        let moved =
            after.item_ix != before.item_ix || after.offset_in_item != before.offset_in_item;
        if moved {
            cx.notify();
        }
        Some(CaptureScroll {
            reached: capture_scrolled(list) - origin.min(end),
            moved,
        })
    }

    pub(crate) fn capture_settled(&self) -> bool {
        self.pending_md_builds.is_empty()
    }

    pub(crate) fn capture_end(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.capture.take() else {
            return;
        };
        let list = &self.list_state;
        list.set_follow_mode(FollowMode::Tail);
        if !session.following {
            list.scroll_to(session.anchor);
        }
        cx.notify();
    }
}

impl TimelineView {
    pub(super) fn sync_markdown_states(&mut self, cx: &mut Context<Self>) {
        self.timeline_stale = false;
        let session_key = self.session_id.clone();
        let session_changed = session_key != self.session_key;
        if session_changed {
            self.expanded.clear();
            self.overflowing.clear();
            self.auto_activity_expansions
                .activate_session(session_key.as_deref());
        }
        let awaiting_activity_snapshot = self
            .auto_activity_expansions
            .awaiting_session_snapshot(session_key.as_deref());
        let history_available = self
            .workspace_store
            .read(cx)
            .history_available_for(self.session_id.as_deref());
        let continuity = if session_changed {
            TimelineContinuity::NewSession
        } else if history_available || self.had_unloaded_history {
            TimelineContinuity::PartialFirstTurn
        } else {
            TimelineContinuity::Complete
        };
        self.had_unloaded_history = history_available;
        let old_len = self.rows.len();
        let old_last_turn = self.rows.last().map(|row| row.turn);
        let folds = self
            .workspace_store
            .read(cx)
            .timeline_folds_for(self.session_id.as_deref());
        let regrouped = std::mem::take(&mut self.rows_regrouped);
        let seen = !session_changed
            && folds == self.timeline_folds
            && self.capture.is_none()
            && !cx.reduce_motion();
        self.timeline_folds = folds;
        let old_rows = (seen && regrouped).then(|| self.rows.clone());
        let (list_sync, activity_snapshot_keys, entries_moved) = self
            .workspace_store
            .read(cx)
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| {
                    let list_sync = self.turn_index_cache.sync(
                        &mut self.rows,
                        &timeline.turns,
                        &timeline.entries,
                        &self.expanded,
                        continuity,
                    );
                    let activity_snapshot_keys = awaiting_activity_snapshot
                        .then(|| auto_activity_snapshot_keys(&timeline.entries));
                    let entries_moved = entries_moved(&mut self.entry_ends, &timeline.entries);
                    (list_sync, activity_snapshot_keys, entries_moved)
                },
                cx,
            )
            .unwrap_or_else(|| {
                let list_sync = self.turn_index_cache.sync(
                    &mut self.rows,
                    &[],
                    &[],
                    &self.expanded,
                    continuity,
                );
                (list_sync, None, entries_moved(&mut self.entry_ends, &[]))
            });
        if !session_changed {
            match entries_moved {
                Some(0) => {}
                Some(by) => self
                    .selection
                    .update(cx, |selection, cx| selection.move_entries(by, cx)),
                None => self
                    .selection
                    .update(cx, |selection, cx| selection.clear(cx)),
            }
        }

        if let Some(session_key) = session_key.as_deref()
            && let Some(keys) = activity_snapshot_keys
        {
            self.auto_activity_expansions
                .hydrate_session_snapshot(session_key, keys);
        }

        let requested_turn = session_key
            .as_deref()
            .and_then(|session_id| self.workspace_store.read(cx).pending_chat_turn(session_id));
        if session_changed {
            self.painted_rows.set(None);
            self.md_states.clear();
            self.visuals.clear();
            self.pending_md_builds.clear();
            self.command_panels.borrow_mut().clear();
            self.live_outputs.clear();
            self.inline_diffs.clear();
            self.tool_texts.clear();
            self.full_outputs.clear();
            self.withheld_loads.clear();
            self.highlighted_turn = None;
            self.located = None;
            self.located_unmark = None;
            self.quote_highlight = None;
            self.pending_quote = None;
            self.session_key = session_key;
            self.painted_tail_start = None;
            self.markdown_visible_rows = tail_row_window(self.rows.len());
            self.markdown_scroll_top = Some(self.rows.len());
        }

        if !matches!(list_sync, ListSync::None) {
            self.list_scroll.settle(&self.list_state);
        }
        match list_sync {
            ListSync::None => {}
            ListSync::Reset { count } => {
                self.reservation_scroll_back = None;
                self.history_turn_height = None;
                self.history_unheld = None;
                self.list_state.reset(count);
                if session_changed {
                    self.list_state.set_follow_mode(FollowMode::Tail);
                }
            }
            ListSync::Incremental {
                splices,
                remeasure,
                carried,
            } => {
                let anchor = self.list_state.logical_scroll_top();
                let following = self.list_state.is_following_tail();
                let carried_offset = (!following
                    && carried.iter().any(|range| range.contains(&anchor.item_ix)))
                .then_some(anchor.offset_in_item);
                let prepended = splices
                    .first()
                    .filter(|(range, _)| old_len > 0 && *range == (0..0))
                    .map(|(_, count)| *count);
                let arrived = if seen {
                    crate::motion::list_rows::arrived_rows(&splices, &carried, old_len)
                } else {
                    Vec::new()
                };
                let left = old_rows
                    .map(|old| self.rows_leaving(&old, cx))
                    .unwrap_or_default();
                for (range, count) in splices.iter().rev() {
                    if range.start > 0 {
                        self.list_state
                            .remeasure_items(range.start - 1..range.start);
                    }
                    self.list_state.splice(range.clone(), *count);
                    if let Some(capture) = &mut self.capture {
                        for offset in [&mut capture.anchor, &mut capture.origin] {
                            if range.end <= offset.item_ix {
                                offset.item_ix = offset.item_ix - range.len() + count;
                            } else if range.contains(&offset.item_ix) {
                                offset.item_ix = range.start;
                            }
                        }
                    }
                }
                if let Some(count) = prepended {
                    self.list_state.remeasure_items(count..count + 1);
                    if anchor.item_ix == 0 && !following {
                        self.keep_reading(anchor, count);
                    }
                }
                for index in remeasure {
                    self.list_state.remeasure_items(index..index + 1);
                }
                if let Some(offset) = carried_offset {
                    self.list_state.scroll_to(ListOffset {
                        item_ix: self.list_state.logical_scroll_top().item_ix,
                        offset_in_item: offset,
                    });
                    self.carried_anchor = true;
                }
                let arrived = if regrouped {
                    arrived
                        .into_iter()
                        .filter(|(index, _)| {
                            self.rows
                                .get(*index)
                                .is_some_and(|row| row.part != RowPart::WorkLogLive)
                        })
                        .collect()
                } else {
                    arrived
                };
                self.stamp_arrivals(arrived, old_last_turn, cx);
                self.fold_away(left, cx);
            }
        }

        if self.list_state.is_following_tail() {
            self.markdown_visible_rows = self.markdown_tail_window();
            self.markdown_scroll_top = Some(self.rows.len());
        }

        if self
            .reading_origin
            .is_some_and(|origin| origin.resolve(self, cx).is_none())
        {
            self.reading_origin = None;
        }
        let requested_row = requested_turn.and_then(|turn| rows_of_turn(&self.rows, turn).next());
        if let (Some(turn), Some(row)) = (requested_turn, requested_row) {
            self.jump_to_row(row, !session_changed, cx);
            self.highlighted_turn = Some(
                self.workspace_store
                    .read(cx)
                    .absolute_turn_for(self.session_key.as_deref(), turn),
            );
            if let Some(session_id) = self.session_key.as_deref() {
                self.workspace_store.update(cx, |store, _cx| {
                    store.take_pending_chat_turn(session_id, turn);
                });
            }
            self.land_pending_quote(cx);
        }

        self.sync_markdown_residency(requested_row, cx);
        self.sync_deciding_plan(cx);
    }

    fn remote_children(&self, cx: &App) -> Vec<tcode_core::control::RemoteChild> {
        self.session_id
            .as_deref()
            .and_then(|id| self.workspace_store.read(cx).thread_meta(id))
            .map(|meta| meta.remote_children.clone())
            .unwrap_or_default()
    }

    fn follow_machines(&mut self, cx: &mut Context<Self>) {
        let machines: Vec<String> = self
            .remote_children(cx)
            .into_iter()
            .map(|child| child.machine)
            .collect();
        let mut followed = std::mem::take(&mut self.machines);
        followed.follow(
            machines,
            |this, cx| {
                if this.remeasure_machine_cards(cx) {
                    cx.notify();
                }
            },
            cx,
        );
        self.machines = followed;
        self.hold_requests_elsewhere(cx);
        self.remeasure_machine_cards(cx);
    }

    fn hold_requests_elsewhere(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<(Entity<WorkspaceStore>, String)> = self
            .remote_children(cx)
            .into_iter()
            .filter_map(|child| {
                let machine = crate::machines::machine(&child.machine, cx);
                let there = machine.store.filter(|_| machine.connected)?;
                let held = there.read(cx);
                let asks = !held.view_only()
                    && (held.pending_approval_for(&child.thread_id)
                        || held.pending_user_input_for(&child.thread_id));
                asks.then_some((there, child.thread_id))
            })
            .collect();
        if wanted == self.asked_elsewhere {
            return;
        }
        let held = std::mem::replace(&mut self.asked_elsewhere, wanted.clone());
        for (store, thread) in &wanted {
            if !held.contains(&(store.clone(), thread.clone())) {
                store.update(cx, |store, cx| store.lease_status(thread, cx));
            }
        }
        for (store, thread) in held {
            if !wanted.contains(&(store.clone(), thread.clone())) {
                store.update(cx, |store, _| store.release_status(&thread));
            }
        }
    }

    fn remeasure_machine_cards(&mut self, cx: &mut Context<Self>) -> bool {
        let lines: Vec<_> =
            self.remote_children(cx)
                .iter()
                .map(|child| {
                    let machine = crate::machines::machine(&child.machine, cx);
                    let standing = crate::machines::standing(child, &machine, cx);
                    let notes = crate::machines::notes(child, standing, &machine, cx);
                    let known = machine.store.as_ref().is_some_and(|store| {
                        store.read(cx).thread_meta(&child.thread_id).is_some()
                    });
                    let asks = machine
                        .store
                        .as_ref()
                        .and_then(|store| {
                            store
                                .read(cx)
                                .session_status_for(Some(&child.thread_id), cx)
                                .map(|status| {
                                    crate::hash_key(&(
                                        status
                                            .pending_approvals
                                            .iter()
                                            .map(|request| &request.id)
                                            .collect::<Vec<_>>(),
                                        status
                                            .pending_user_input
                                            .as_ref()
                                            .map(|pending| &pending.request_id),
                                    ))
                                })
                        })
                        .unwrap_or_default();
                    (child.thread_id.clone(), standing, notes, known, asks)
                })
                .collect();
        if lines == self.machine_lines {
            return false;
        }
        self.machine_lines = lines;
        let turns: Vec<usize> = self
            .workspace_store
            .read(cx)
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| {
                    timeline
                        .entries
                        .iter()
                        .filter(|entry| {
                            tools::threads::start(entry)
                                .is_some_and(|start| start.machine.is_some())
                                || crate::chat::model::user_notice(&entry.content).is_some_and(
                                    |notice| {
                                        matches!(notice, HostNotice::Orchestrate(callbacks)
                                        if callbacks.iter().any(|callback| {
                                            callback.machine.is_some()
                                        }))
                                    },
                                )
                        })
                        .map(|entry| entry.turn)
                        .collect()
                },
                cx,
            )
            .unwrap_or_default();
        for turn in turns {
            self.remeasure_turn(turn);
        }
        true
    }

    fn remeasure_asking_runs(&mut self, cx: &mut Context<Self>) {
        let store = self.workspace_store.read(cx);
        let asking: Vec<String> = self
            .session_id
            .as_deref()
            .into_iter()
            .flat_map(|lead| store.asking(lead))
            .map(|asker| asker.item_id.clone())
            .collect();
        if asking == self.asking {
            return;
        }
        let turns: Vec<usize> = store
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| {
                    timeline
                        .entries
                        .iter()
                        .filter(|entry| crate::workflow_run::workflow(entry).is_some())
                        .map(|entry| entry.turn)
                        .collect()
                },
                cx,
            )
            .unwrap_or_default();
        self.asking = asking;
        for turn in turns {
            self.remeasure_turn(turn);
        }
    }

    fn remeasure_turn(&self, turn: usize) {
        let rows = rows_of_turn(&self.rows, turn);
        if !rows.is_empty() {
            self.list_state.remeasure_items(rows);
        }
    }

    pub(in crate::chat) fn remeasure_activity(&self, turn: usize, entry_id: &str, cx: &App) {
        match self.row_of_activity(turn, entry_id, cx) {
            Some(row) => self.list_state.remeasure_items(row..row + 1),
            None => self.remeasure_turn(turn),
        }
    }

    fn row_of_activity(&self, turn: usize, entry_id: &str, cx: &App) -> Option<usize> {
        self.workspace_store
            .read(cx)
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| {
                    let entries = &timeline.entries;
                    let start = entries.partition_point(|entry| entry.turn < turn);
                    let index = start
                        + entries[start..]
                            .iter()
                            .take_while(|entry| entry.turn == turn)
                            .position(|entry| entry.id == entry_id)?;
                    row_of_entry(&self.rows, index, turn)
                },
                cx,
            )
            .flatten()
    }

    pub(in crate::chat) fn scroll_to_activity(
        &mut self,
        turn: usize,
        entry_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.row_of_activity(turn, entry_id, cx) else {
            return;
        };
        self.jump_to_row(row, true, cx);
        self.sync_markdown_residency(Some(row), cx);
        cx.notify();
    }

    fn reveal(&mut self, item_id: &str, cx: &mut Context<Self>) -> bool {
        let turn = self
            .workspace_store
            .read(cx)
            .with_timeline_for(
                self.session_id.as_deref(),
                |timeline| {
                    timeline
                        .entries
                        .iter()
                        .find(|entry| entry.id == item_id)
                        .map(|entry| entry.turn)
                },
                cx,
            )
            .flatten();
        let Some(turn) = turn else {
            return false;
        };
        let segment = self.row_of_activity(turn, item_id, cx).and_then(|row| {
            let row = self.rows.get(row)?;
            if row.part != RowPart::Segment {
                return None;
            }
            let start = row.entry_range.start;
            self.workspace_store
                .read(cx)
                .with_timeline_for(
                    self.session_id.as_deref(),
                    |timeline| {
                        timeline
                            .entries
                            .get(start)
                            .filter(|entry| {
                                crate::chat::tools::subagent::card(entry).is_none()
                                    && crate::workflow_run::workflow(entry).is_none()
                            })
                            .map(|entry| entry.id.clone())
                    },
                    cx,
                )
                .flatten()
        });
        if let Some(segment) = segment {
            let key = crate::chat::model::work_log_key(&segment);
            if !self.expanded.contains(&key) {
                self.toggle_expanded(turn, &key, cx);
            }
        }
        self.scroll_to_activity(turn, item_id, cx);
        true
    }

    pub(in crate::chat) fn locate(&mut self, item_id: &str, cx: &mut Context<Self>) {
        self.pending_locate = Some(item_id.to_owned());
        self.land_located(cx);
    }

    fn land_located(&mut self, cx: &mut Context<Self>) {
        let Some(item_id) = self.pending_locate.take() else {
            return;
        };
        if self.reveal(&item_id, cx) {
            self.point_out(item_id, cx);
            return;
        }
        let store = self.workspace_store.read(cx);
        let session_id = self.session_id.as_deref();
        if !store.history_available_for(session_id) || store.history_error_for(session_id).is_some()
        {
            return;
        }
        self.pending_locate = Some(item_id);
        if let Some(session_id) = self.session_id.clone() {
            let store = self.workspace_store.downgrade();
            cx.defer(move |cx| {
                let _ = store.update(cx, |store, cx| store.load_earlier_history(&session_id, cx));
            });
        }
    }

    fn point_out(&mut self, item_id: String, cx: &mut Context<Self>) {
        self.located = Some(item_id.clone());
        self.located_unmark = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(4))
                .await;
            let _ = this.update(cx, |timeline, cx| {
                if timeline.located.as_deref() == Some(item_id.as_str()) {
                    timeline.located = None;
                    cx.notify();
                }
            });
        }));
    }

    fn jump_to_row(&mut self, row: usize, glide: bool, cx: &mut Context<Self>) {
        self.reservation_scroll_back = None;
        self.list_state.pause_following_tail();
        let target = ListOffset {
            item_ix: row,
            offset_in_item: px(0.),
        };
        if glide {
            self.list_scroll.scroll_to(
                &self.list_state,
                crate::motion::ScrollTarget::Row(target),
                cx,
            );
        } else {
            self.list_scroll.cancel();
            self.list_state.scroll_to(target);
        }
        self.markdown_visible_rows = viewport_row_window(row, self.rows.len());
        self.markdown_scroll_top = Some(row);
    }

    pub(in crate::chat) fn await_sent_message(&mut self, cx: &App) {
        let store = self.workspace_store.read(cx);
        self.sent_message = self
            .session_id
            .clone()
            .filter(|_| {
                !self.list_state.is_following_tail() && store.settings().scroll_to_latest_on_send
            })
            .and_then(|session| {
                let key = store
                    .delivery_messages_for(Some(&session), cx)
                    .into_iter()
                    .rfind(|(_, _, failure, acknowledged)| failure.is_none() && !acknowledged)?
                    .0;
                Some((session, key))
            });
    }

    pub(in crate::chat) fn land_sent_message(&mut self, cx: &App) {
        let Some((session, key)) = &self.sent_message else {
            return;
        };
        if self.session_id.as_ref() != Some(session) {
            self.sent_message = None;
            return;
        }
        let delivery = self
            .workspace_store
            .read(cx)
            .delivery_messages_for(Some(session), cx)
            .into_iter()
            .find(|(pending, ..)| pending == key);
        match delivery {
            Some((_, _, None, _)) => {}
            Some((_, _, Some(_), _)) => self.sent_message = None,
            None => {
                self.sent_message = None;
                if !self.list_state.is_following_tail() {
                    self.list_scroll.scroll_to(
                        &self.list_state,
                        crate::motion::ScrollTarget::End,
                        cx,
                    );
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ReservationScrollBack {
    distance: gpui::Pixels,
    measured: bool,
}

impl TimelineView {
    fn history_turn_height_due(&self) -> bool {
        self.history_unheld.is_some()
            && (self.history_turn_height_stale || self.history_turn_height.is_none())
    }

    fn measure_history_turn_height(&self) -> Option<gpui::Pixels> {
        let list = &self.list_state;
        let turns = self.rows.last()?.turn + 1;
        if list.is_scrollbar_dragging() || list.is_scrolled_to_end().is_none() {
            return None;
        }
        let height = list.viewport_bounds().size.height;
        let held = list.max_offset_for_scrollbar().y + height - self.leading_space();
        (held > px(0.)).then(|| held / turns as f32)
    }

    fn history_reservation_height(&mut self, window: &Window, cx: &App) -> gpui::Pixels {
        let store = self.workspace_store.read(cx);
        let session_id = self.session_id.as_deref();
        if !store.history_available_for(session_id) {
            self.history_unheld = None;
            return px(0.);
        }
        let unheld = store.absolute_turn_for(session_id, 0);
        if self.history_unheld.replace(unheld) != Some(unheld) {
            self.history_turn_height_stale = true;
        }
        match self.history_turn_height {
            Some(height) if unheld > 0 => height * unheld as f32,
            _ => window.viewport_size().height,
        }
    }

    pub(super) fn leading_space(&self) -> gpui::Pixels {
        px(TIMELINE_EDGE_PADDING) + self.history_placeholder_height
    }

    fn keep_reading(&mut self, anchor: ListOffset, row: usize) {
        if anchor.item_ix != 0 || row == 0 {
            self.list_state.scroll_to(ListOffset {
                item_ix: row,
                offset_in_item: anchor.offset_in_item,
            });
            return;
        }
        if self.sees_only_reservation(anchor.offset_in_item) {
            self.list_state.scroll_to(anchor);
            self.carried_anchor = true;
            return;
        }
        let into_reservation = self.leading_space() - anchor.offset_in_item;
        self.list_state.scroll_to(ListOffset {
            item_ix: row,
            offset_in_item: (-into_reservation).max(px(0.)),
        });
        if into_reservation > px(0.) {
            let distance = self
                .reservation_scroll_back
                .take()
                .map_or(px(0.), |back| back.distance);
            self.reservation_scroll_back = Some(ReservationScrollBack {
                distance: distance + into_reservation,
                measured: false,
            });
        }
    }

    fn sees_only_reservation(&self, offset: gpui::Pixels) -> bool {
        offset + self.list_state.viewport_bounds().size.height <= self.leading_space()
    }

    pub(super) fn apply_reservation_scroll_back(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(back) = self.reservation_scroll_back.as_mut() else {
            return;
        };
        if !back.measured {
            back.measured = true;
            let chat = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                let _ = chat.update(cx, |_, cx| cx.notify());
            });
            return;
        }
        let back = self.reservation_scroll_back.take().expect("checked above");
        let list = &self.list_state;
        let anchor = list.logical_scroll_top();
        if self.capture.is_none() && !list.is_following_tail() && anchor.item_ix < list.item_count()
        {
            list.scroll_by(-back.distance);
        }
    }
}

pub(super) fn timeline_bottom_inset(cx: &App) -> gpui::Pixels {
    if crate::window_seam::is_mobile(cx) {
        px(0.)
    } else {
        px(TIMELINE_BOTTOM_INSET)
    }
}

pub(super) const TIMELINE_BOTTOM_INSET: f32 = 8.;

fn entries_moved(
    ends: &mut Option<[(String, usize); 2]>,
    entries: &[Arc<TimelineEntry>],
) -> Option<i64> {
    let moved = ends.as_ref().map_or(Some(0), |ends| {
        ends.iter().rev().find_map(|(id, at)| {
            let now = if entries.get(*at).is_some_and(|entry| entry.id == *id) {
                *at
            } else {
                entries.iter().position(|entry| entry.id == *id)?
            };
            Some(now as i64 - *at as i64)
        })
    });
    *ends = entries
        .first()
        .zip(entries.last())
        .map(|(first, last)| [(first.id.clone(), 0), (last.id.clone(), entries.len() - 1)]);
    moved
}

pub(super) const TIMELINE_EDGE_PADDING: f32 = 8.;

#[cfg(test)]
mod tests;
