use super::*;
use tcode_core::project::SessionMeta;

crate::actions!(tcode_chat @copy => pub(super) enum TogglePanel { Terminal, Plan, Agents, Preview, Diff, PullRequests });

#[derive(Clone, Copy)]
struct HeaderPanels {
    terminal: Option<bool>,
    plan: bool,
    agents: Option<bool>,
    preview: Option<bool>,
    diff: bool,
    pull_requests: Option<bool>,
}

pub(crate) const HEADER_COMPACT_MIN_WIDTH: f32 = 490.;
pub(crate) const HEADER_OVERFLOW_MIN_WIDTH: f32 = 300.;
pub(crate) const PANE_CLOSE_WIDTH: f32 = 28.;

const PARENT_LINK_COMPACT_WIDTH: f32 = 28.;
const PARENT_LINK_LABELLED_WIDTH: f32 = 273.;

fn parent_session<'a>(
    store: &'a WorkspaceStore,
    session_id: Option<&str>,
) -> Option<&'a SessionMeta> {
    let parent_id = store
        .thread_meta(session_id?)?
        .parent_session_id
        .as_deref()?;
    store.thread_meta(parent_id)
}

fn remote_parent<'a>(
    store: &'a WorkspaceStore,
    session_id: Option<&str>,
) -> Option<&'a tcode_core::control::RemoteParent> {
    store.thread_meta(session_id?)?.remote_parent.as_ref()
}

fn traffic_light_clearance(under_traffic_lights: bool) -> f32 {
    if under_traffic_lights {
        crate::window_caption::TRAFFIC_LIGHT_INSET
    } else {
        0.
    }
}

pub(crate) fn header_extra_width_for(
    store: &WorkspaceStore,
    session_id: Option<&str>,
    under_traffic_lights: bool,
    labelled: bool,
) -> f32 {
    let parent =
        parent_session(store, session_id).is_some() || remote_parent(store, session_id).is_some();
    let parent_link = match (parent, labelled) {
        (false, _) => 0.,
        (true, true) => PARENT_LINK_LABELLED_WIDTH,
        (true, false) => PARENT_LINK_COMPACT_WIDTH,
    };
    traffic_light_clearance(under_traffic_lights) + parent_link
}

fn pane_menu(
    panes: crate::shell::PaneControls,
    motion: &crate::motion::owned::Owned,
) -> impl IntoWidget {
    Button::new("pane-menu")
        .motion(motion)
        .dbg("pane-menu")
        .ghost_sm_compact()
        .icon(IconName::Columns2)
        .tooltip(tr!("panes.menu"))
        .dropdown_menu(move |menu, _, _| {
            pane_items(menu, panes).after_choose(crate::shell::focus_pane_composer)
        })
}

fn agents_cue_dot(
    cue: Option<fuju::Color>,
    motion: &crate::motion::owned::Owned,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Option<Widget> {
    let shown = motion.shown("agents-cue", cue, window, cx)?;
    let color = motion.transition("agents-cue-color", shown.value, window, cx);
    Some(
        block()
            .absolute()
            .top(3.)
            .right(3.)
            .size(6.)
            .pill()
            .background(color)
            .opacity(shown.progress())
            .dbg("agents-cue")
            .widget(),
    )
}

fn cue_in_pill(
    cue: Option<fuju::Color>,
    motion: &crate::motion::owned::Owned,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Option<Widget> {
    let shown = motion.shown("agents-pill-cue", cue, window, cx)?;
    let color = motion.transition("agents-pill-cue-color", shown.value, window, cx);
    let gap = crate::scene::em(0.25);
    Some(shown.fold_across_gap(gap, block().size(6.).pill().background(color)))
}

fn pane_items(menu: PopupMenu, panes: crate::shell::PaneControls) -> PopupMenu {
    use crate::panes::{
        CloseOtherPanes, ClosePane, MoveThreadToPane, SplitDown, SplitRight, SwapPane, ZoomPane,
    };
    let (zoom, zoom_icon) = if panes.zoomed {
        (tr!("panes.unzoom"), IconName::Minimize2)
    } else {
        (tr!("panes.zoom"), IconName::Maximize2)
    };
    menu.menu_with_icon_and_enable(
        tr_s!("panes.split_right"),
        IconName::Columns2,
        SplitRight,
        panes.split_right,
    )
    .menu_with_icon_and_enable(
        tr_s!("panes.split_down"),
        IconName::Rows2,
        SplitDown,
        panes.split_down,
    )
    .separator()
    .menu_with_icon_and_enable(zoom.into_owned(), zoom_icon, ZoomPane, panes.zoom)
    .menu_with_icon_and_enable(
        tr_s!("panes.close"),
        IconName::Close,
        ClosePane,
        panes.close,
    )
    .menu_with_icon_and_enable(
        tr_s!("panes.close_others"),
        IconName::Close,
        CloseOtherPanes,
        panes.close_others,
    )
    .when(panes.neighbours.contains(&true), |menu| {
        menu.separator()
            .submenu(tr_s!("panes.swap"), |menu| {
                panes.sides().fold(menu, |menu, side| {
                    let swap = SwapPane(side);
                    menu.menu_with_icon(swap.label().into_owned(), side.icon(), swap)
                })
            })
            .when(panes.moves, |menu| {
                menu.submenu(tr_s!("panes.move"), |menu| {
                    panes.sides().fold(menu, |menu, side| {
                        let to = MoveThreadToPane(side);
                        menu.menu_with_icon(to.label().into_owned(), side.icon(), to)
                    })
                })
            })
    })
}

pub(super) fn stop_press(_: &crate::scene::Pointer, _: &mut Surface, cx: &mut ClientUi) {
    cx.stop_propagation();
}

impl ChatView {
    pub(super) fn render_phone_strip(
        &self,
        agents: Option<&crate::agents_panel::Agents>,
        rail_cards: &[super::rail::RailCard],
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Option<(Widget, f32)> {
        use super::rail::RailCard;
        let compact = self.window_state.read(cx).compact;
        let shows = |card: RailCard| compact || (!self.body.rail() && rail_cards.contains(&card));
        let background = self
            .background(cx)
            .filter(|_| compact || !self.body.rail())
            .map(|background| background.pill());
        let links = self
            .active_pull_requests(cx)
            .filter(|links| shows(RailCard::PullRequests) && !links.is_empty());
        let fork = shows(RailCard::Thread) && self.fork_source(cx).is_some();
        let questions = Some(
            self.workspace_store
                .read(cx)
                .side_questions_for(self.session_id.as_deref())
                .len(),
        )
        .filter(|count| *count > 0 && (compact || self.is_side() || !self.body.rail()));
        let subagent = self
            .workspace_store
            .read(cx)
            .native_subagent_readonly_for(self.session_id.as_deref(), cx);
        let started = agents
            .filter(|_| subagent)
            .map(crate::agents_panel::Agents::lines)
            .unwrap_or_default();
        let agents = agents
            .filter(|_| !subagent && shows(RailCard::Agents))
            .map(|agents| (agents.count(), agents.cue(cx)));
        let strip = self.motion.shown(
            "phone-strip",
            (background.is_some()
                || agents.is_some()
                || !started.is_empty()
                || questions.is_some()
                || links.is_some()
                || fork)
                .then_some(()),
            window,
            cx,
        )?;
        let whole = strip.progress() < 1.;
        let gap = cx.theme().tokens.spacing.xs;
        let radius = crate::material::radius_chip(cx);
        fn finish_fold<T>(
            pill: crate::motion::Shown<T>,
            chip: crate::scene::Block,
            whole: bool,
            gap: Option<f32>,
        ) -> Widget {
            if whole {
                chip.widget()
            } else if let Some(gap) = gap {
                pill.fold_across_gap(gap, chip)
            } else {
                pill.fold_across(chip)
            }
        }
        let background = self
            .motion
            .shown("phone-background-pill-fold", background, window, cx)
            .and_then(|pill| {
                let chip = floating_backing(radius, cx).child(self.render_background_pill(
                    pill.value.clone(),
                    compact,
                    cx,
                )?);
                Some(finish_fold(pill, chip, whole, None))
            });
        let agents = self
            .motion
            .shown("phone-agents-pill-fold", agents, window, cx)
            .map(|pill| {
                let (count, cue) = pill.value;
                let pill_element = if compact {
                    self.render_agents_pill(count, cue, window, cx)
                } else {
                    self.render_panel_pill(RightTab::Agents, count, cue, window, cx)
                };
                let chip = floating_backing(radius, cx).child(pill_element);
                finish_fold(pill, chip, whole, Some(gap))
            });
        let started = (!started.is_empty()).then(|| {
            let (store, host) = (self.workspace_store.clone(), self.agent_host(cx));
            crate::motion::keyed_across(
                "phone-agent-chips",
                started
                    .into_iter()
                    .map(|line| (SmolStr::from(line.key.clone()), line)),
                window,
                cx,
                |key, line, window, cx| {
                    let title = SmolStr::from(if line.title.trim().is_empty() {
                        tr_s!("agents.untitled")
                    } else {
                        line.title.clone()
                    });
                    let (store, host, open) = (store.clone(), host.clone(), line.open.clone());
                    let selector = format!("agent-chip-{key}");
                    let chip = Button::new(ss!("agent-chip-{key}"))
                        .motion(&self.motion)
                        .test_id(move || selector.clone())
                        .ghost()
                        .outline()
                        .chip()
                        .text_body(false, cx)
                        .max_width(240.)
                        .aria_label(title.clone())
                        .disabled(open.is_none())
                        .child(kids!(
                            hstack().min_width(0.0).gap(6.0).items_center(),
                            crate::agents_panel::status_mark(
                                crate::motion::Clock::Element,
                                &format!("chip-{key}"),
                                Some(line.state),
                                window,
                                cx,
                            ),
                            fade_box(title)
                        ))
                        .on_activate(move |_, window, cx| {
                            if let Some(id) = open.clone() {
                                crate::agents_panel::open_agent(
                                    &store,
                                    id,
                                    host.clone(),
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        });
                    block()
                        .fixed()
                        .pad_left(gap)
                        .child(floating_backing(radius, cx).child(chip))
                        .widget()
                },
            )
            .render(hstack().fixed().items_center().margin_left(-gap))
        });
        let questions = self
            .motion
            .shown("phone-side-questions-pill-fold", questions, window, cx)
            .and_then(|pill| {
                let chip = floating_backing(radius, cx)
                    .child(self.render_side_questions_pill(pill.value, compact, cx)?);
                Some(finish_fold(pill, chip, whole, Some(gap)))
            });
        let pull_requests = self
            .motion
            .shown("phone-pr-pill-fold", links, window, cx)
            .and_then(|pill| {
                let chip = floating_backing(radius, cx).child(self.render_pull_request_pill(
                    &pill.value,
                    compact,
                    cx,
                )?);
                Some(finish_fold(pill, chip, whole, Some(gap)))
            });
        let fork = self
            .motion
            .shown("phone-fork-pill-fold", fork.then_some(()), window, cx)
            .and_then(|pill| {
                let chip = floating_backing(radius, cx).child(self.render_fork_pill(cx)?);
                Some(finish_fold(pill, chip, whole, Some(gap)))
            });
        let progress = strip.progress();
        Some((
            kids!(crate::material::bar("phone-strip", crate::material::Bar::Toolbar, true, cx)
                .dbg("phone-strip")
                .absolute()
                .bottom(-crate::motion::lift(progress))
                .left(0.0)
                .pad_x(0.0)
                .opacity(progress), {
                    let pills = hstack()
                        .id("phone-strip-scroll")
                        .fill()
                        .items_center()
                        .gap(gap)
                        .children(
                            [background, agents, started, questions, pull_requests, fork]
                                .into_iter()
                                .flatten()
                                .map(|pill| block().fixed().child(pill)),
                        )
                        .overflow_x_scroll_area();
                    if compact {
                        pills
                            .pad_x(crate::material::COMPACT_PAGE_INSET)
                            .widget()
                    } else {
                        let inset = crate::material::CHAT_CONTENT_MIN_PADDING;
                        hstack()
                            .fill()
                            .justify_center()
                            .pad_left(inset)
                            .pad_right(inset + self.body.shift())
                            .child(
                                block()
                                    .fill()
                                    .max_width(crate::material::CHAT_CONTENT_MAX_WIDTH)
                                    .child(pills),
                            )
                            .widget()
                    }
                }, if strip.leaving() => crate::motion::shield())
            .widget(),
            progress,
        ))
    }

    pub(super) fn header_pill(&self, id: &'static str) -> Button {
        Button::new(id)
            .motion(&self.motion)
            .dbg(id)
            .ghost()
            .outline()
            .chip()
    }

    fn toggle_tab_button(&self, pill: Button, tab: RightTab) -> Button {
        let store = self.workspace_store.clone();
        let session_id = self.session_id.clone();
        pill.on_activate(move |_, _, cx| {
            if let Some(session_id) = session_id.clone() {
                store.update(cx, |store, cx| {
                    store.toggle_tab_panel_for(&session_id, tab, cx)
                });
            }
        })
    }

    fn render_background_pill(
        &self,
        pill: super::background::Pill,
        compact: bool,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let super::background::Pill { label, mark } = pill;
        let icon = mark.icon();
        let place = self.background_place("popover", cx)?;
        let view = cx.owner().downgrade();
        let pill = self
            .header_pill("background-pill")
            .text_body(false, cx)
            .aria_label(label.clone())
            .child(kids!(
                hstack().gap(6.0).items_center(),
                if icon.is_none() => crate::widgets::breathing::BreathingDot::new(
                    cx.theme().muted_foreground
                ),
                ..icon.map(|icon| Icon::new(icon).small().muted_fg(cx)),
                fade_text(label)
            ));
        Some(
            crate::widgets::Popover::new("background-sheet")
                .anchor(crate::scene::Anchor::BottomLeft)
                .open(self.background_open)
                .on_open_change(move |open, _, cx| {
                    let (view, open) = (view.clone(), *open);
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |chat, cx| chat.set_background_open(open, cx));
                    });
                })
                .trigger_with(move |_, _, _, _| pill.widget())
                .bottom_sheet_if(compact, tr!("background.title"))
                .content(move |_, window, cx| {
                    let Some(background) = place
                        .chat
                        .upgrade()
                        .and_then(|chat| chat.read(cx).background(cx))
                    else {
                        return crate::empty();
                    };
                    let header = kids!(
                        hstack().fill_width().pad_x(4.0).gap(8.0).items_center(),
                        if !place.touch => block()
                            .fixed()
                            .text_body(false, cx)
                            .font_medium()
                            .child(fade_text(tr!("background.title"))),
                        block()
                            .grow_clip()
                            .text_secondary(place.touch, cx)
                            .muted_fg(cx)
                            .child(fade_text(background.summary()))
                    );
                    kids!(
                        vstack()
                            .fill_width()
                            .when(!place.touch, |list| list.width(340.))
                            .gap(4.0),
                        header,
                        super::background::body(&background, &place, window, cx)
                    )
                    .widget()
                })
                .widget(),
        )
    }

    fn agents_pill_button(
        &self,
        count: usize,
        cue: Option<fuju::Color>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Button {
        let label: SmolStr = match count {
            0 => tr_s!("agents.title"),
            1 => tr_s!("agents.pill_one"),
            count => tr_s!("agents.pill", count = count),
        }
        .into();
        self.header_pill("agents-pill")
            .text_body(false, cx)
            .icon(IconName::Bot)
            .label(label)
            .children(cue_in_pill(cue, &self.motion, window, cx))
    }

    fn render_panel_pill(
        &self,
        tab: RightTab,
        count: usize,
        cue: Option<fuju::Color>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        self.toggle_tab_button(self.agents_pill_button(count, cue, window, cx), tab)
            .widget()
    }

    fn render_agents_pill(
        &self,
        count: usize,
        cue: Option<fuju::Color>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let panel = self.agents.clone();
        let shown = self.agents.downgrade();
        let pill = self.agents_pill_button(count, cue, window, cx);
        let view = cx.owner().downgrade();
        crate::widgets::Popover::new("agents-sheet")
            .bottom_sheet(tr!("agents.title"))
            .open(self.agents_sheet_open)
            .on_open_change(move |open, _, cx| {
                let (shown, view, open) = (shown.clone(), view.clone(), *open);
                cx.defer(move |cx| {
                    let _ = shown.update(cx, |panel, cx| panel.set_shown(open, cx));
                    let _ = view.update(cx, |chat, cx| {
                        if chat.agents_sheet_open != open {
                            chat.agents_sheet_open = open;
                            cx.changed();
                        }
                    });
                });
            })
            .trigger_with(move |_, _, _, _| pill.widget())
            .content(move |_, _, cx| {
                let sheet = cx.owner().downgrade();
                panel.update(cx, |panel, _| panel.in_sheet(sheet));
                block().fill_width().child(panel.clone()).widget()
            })
            .widget()
    }

    fn parent_link_button(&self, title: String, labelled: bool) -> Button {
        let name: SmolStr = tr_s!("agents.back_to_parent", title = title.as_str()).into();
        Button::new("agent-parent-link")
            .motion(&self.motion)
            .dbg("agent-parent-link")
            .on_press(crate::scene::PointerButton::Primary, stop_press)
            .ghost_xs()
            .icon(IconName::ArrowLeft)
            .when(labelled, |link| link.max_width(160.).child(fade_box(title)))
            .aria_label(name.clone())
            .tooltip(name)
    }

    fn parent_link(&self, labelled: bool, cx: &mut ModelCx<Self>) -> Option<Widget> {
        let store = self.workspace_store.read(cx);
        let Some((parent_id, title)) = parent_session(store, self.session_id.as_deref())
            .map(|parent| (parent.id.clone(), parent.title.clone()))
        else {
            let parent = remote_parent(store, self.session_id.as_deref())?.clone();
            return Some(self.remote_parent_link(parent, labelled, cx));
        };
        let store = self.workspace_store.clone();
        let agent = self.session_id.clone();
        Some(
            self.parent_link_button(title, labelled)
                .on_activate(move |_, _, cx| {
                    crate::agents_panel::back_to_lead(&store, parent_id.clone(), agent.clone(), cx);
                })
                .widget(),
        )
    }

    fn remote_parent_link(
        &self,
        parent: tcode_core::control::RemoteParent,
        labelled: bool,
        cx: &ClientUi,
    ) -> Widget {
        let machine = crate::machines::machine(&parent.machine, cx);
        let link = self.parent_link_button(parent.title.clone(), labelled);
        if machine.invisible {
            return link
                .disabled(true)
                .tooltip(crate::machines::invisible_note(&machine.name))
                .widget();
        }
        link.on_activate(move |_, window, cx| {
            crate::machines::open_thread(&parent.machine, &parent.thread_id, None, window, cx);
        })
        .widget()
    }

    fn render_fork_pill(&self, cx: &mut ModelCx<Self>) -> Option<Widget> {
        let (title, thread_id) = self.fork_source(cx)?;
        let label = tr_s!("fork.forked_from", title = title);
        let link = self
            .header_pill("fork-origin")
            .text_body(false, cx)
            .max_width(240.)
            .icon(IconName::GitBranch)
            .disabled(thread_id.is_none())
            .child(fade_box(SmolStr::from(label)))
            .on_activate({
                let store = self.workspace_store.clone();
                move |_, _, cx| {
                    if let Some(thread_id) = thread_id.clone() {
                        store.update(cx, |store, cx| store.show_thread(thread_id, cx));
                    }
                }
            });
        Some(link.widget())
    }

    fn fork_source(&self, cx: &ClientUi) -> Option<(String, Option<String>)> {
        self.workspace_store
            .read(cx)
            .fork_source(self.session_id.as_deref()?)
    }

    fn active_pull_requests(
        &self,
        cx: &ClientUi,
    ) -> Option<Vec<tcode_core::pull_request::ThreadPullRequestLink>> {
        let id = self.session_id.as_deref()?;
        Some(self.workspace_store.read(cx).pull_requests(id).to_vec())
    }

    pub fn pull_request_view(&self, cx: &ClientUi) -> Model<crate::pull_requests::PullRequestView> {
        self.pull_requests.read(cx).detail()
    }

    fn render_pull_request_pill(
        &self,
        links: &[tcode_core::pull_request::ThreadPullRequestLink],
        compact: bool,
        cx: &ClientUi,
    ) -> Option<Widget> {
        let numbers = crate::pull_requests::numbers(links, cx)?;
        let label = crate::pull_requests::badge_label(links, cx)?;
        let watched = self
            .session_id
            .as_deref()
            .and_then(|id| self.workspace_store.read(cx).activity(id))
            .is_some_and(|activity| {
                links
                    .iter()
                    .any(|link| activity.wakes.pull_requests.contains(&link.key))
            });
        let numbers = kids!(hstack()
            .gap(4.0)
            .items_center(), numbers, if watched => block()
                        .dbg("pr-pill-watch")
                        .child(Icon::new(IconName::Eye).xsmall().muted_fg(cx)));
        let pill = self
            .header_pill("phone-pr-pill")
            .aria_label(label)
            .child(numbers);
        if !compact {
            return Some(
                self.toggle_tab_button(pill, RightTab::PullRequests)
                    .widget(),
            );
        }
        let panel = self.pull_requests.clone();
        Some(
            crate::widgets::Popover::new("phone-pull-requests")
                .bottom_sheet(tr!("pull_requests.title"))
                .trigger(pill)
                .content(move |_, _, _| panel.clone())
                .widget(),
        )
    }

    pub(super) fn on_link_dialog(
        &mut self,
        _: &crate::pull_requests::OpenLinkDialog,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        if let Some(id) = self.session_id.clone() {
            crate::pull_requests::open_link_dialog(self.workspace_store.clone(), id, window, cx);
        }
    }

    pub(super) fn on_move_thread_dialog(
        &mut self,
        _: &OpenMoveThreadDialog,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        if let Some(id) = self.session_id.clone() {
            crate::move_thread_dialog::open(self.workspace_store.clone(), id, window, cx);
        }
    }

    pub(super) fn on_revoke_self_settle(
        &mut self,
        _: &RevokeSelfSettle,
        _: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        if let Some(id) = self.session_id.clone() {
            self.workspace_store
                .update(cx, |store, _| store.revoke_self_settle(id));
        }
    }

    pub(super) fn on_show_agent_tools(
        &mut self,
        _: &crate::pull_requests::ShowAgentTools,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        crate::pull_requests::open_agent_sees(
            self.workspace_store.clone(),
            self.session_id.clone(),
            window,
            cx,
        );
    }

    pub(super) fn render_header(
        &self,
        title: Option<String>,
        is_draft: bool,
        cwd: Option<PathBuf>,
        agents: Option<&crate::agents_panel::Agents>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let agents_cue = agents.map(|agents| agents.cue(cx));
        block()
            .fill_width()
            .fixed()
            .height(crate::material::bar_height(
                crate::material::Bar::Strip,
                false,
            ))
            .child(self.render_header_bar(
                title,
                is_draft,
                cwd,
                agents_cue,
                f32::from(self.width),
                window,
                cx,
            ))
            .widget()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_header_bar(
        &self,
        title: Option<String>,
        is_draft: bool,
        cwd: Option<PathBuf>,
        agents_cue: Option<Option<fuju::Color>>,
        width: f32,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let collapsed = crate::device::DevicePreferences::sidebar_collapsed(cx);
        let drawer = self
            .workspace_store
            .read(cx)
            .panel_state_for(self.drawer_subject());
        let hosts_caption = self.edges.right
            && window_caption::hosts_caption_for_state(
                window_caption::CaptionSurface::Chat,
                drawer.right_panel_open,
                drawer.right_tab,
            );
        let traffic_lights = window_caption::traffic_light_inset(window, cx);
        let under_traffic_lights = collapsed && self.edges.left && traffic_lights > 0.;
        let close_width = if self.pane_close.is_some() {
            PANE_CLOSE_WIDTH
        } else {
            0.
        };
        let caption_width = if hosts_caption {
            window_caption::RIGHT_PANEL_CAPTION_WIDTH
        } else {
            0.
        };
        let labelled_extra = header_extra_width_for(
            self.workspace_store.read(cx),
            self.session_id.as_deref(),
            under_traffic_lights,
            true,
        ) + close_width
            + caption_width;
        let labelled = self
            .header_label_width
            .get()
            .is_some_and(|labels| width - labelled_extra >= HEADER_COMPACT_MIN_WIDTH + labels);
        let compact_extra = header_extra_width_for(
            self.workspace_store.read(cx),
            self.session_id.as_deref(),
            under_traffic_lights,
            false,
        ) + close_width
            + caption_width;
        let overflow = width - compact_extra < HEADER_COMPACT_MIN_WIDTH;
        let motion = self.motion.clone();
        let toggle_gap = crate::scene::em(0.25);
        let agents_toggle = motion.shown(
            "agents-toggle-fold",
            agents_cue.is_some().then_some(()),
            window,
            cx,
        );
        let preview_toggle = motion.shown(
            "preview-toggle-fold",
            self.workspace_store.read(cx).offers_preview().then_some(()),
            window,
            cx,
        );
        let left_inset = self.motion.transition(
            "traffic-light-inset",
            if under_traffic_lights {
                traffic_lights
            } else {
                cx.theme().tokens.spacing.sm
            },
            window,
            cx,
        );
        let base = crate::material::bar("chat-header", crate::material::Bar::Strip, false, cx)
            .pad_left(left_inset)
            .when(hosts_caption, |this| this.pad_right(0.0))
            .min_width(HEADER_OVERFLOW_MIN_WIDTH + compact_extra);

        let sidebar_toggle = self.sidebar_toggle(collapsed);

        let parent_link = self.labelled_swap(
            "parent-link-labels",
            labelled,
            window,
            cx,
            |this, labelled, cx| this.parent_link(labelled, cx),
        );

        let muted = cx.theme().muted_foreground;
        let foreground = motion.transition(
            "title-colour",
            if self.title_recedes {
                muted
            } else {
                cx.theme().foreground
            },
            window,
            cx,
        );
        let title_el = Self::title_element(is_draft, title.as_ref(), foreground, muted, cx);

        let show_actions = is_draft || title.is_some();
        let crumb = show_actions
            .then(|| self.location(cx))
            .flatten()
            .map(|project| self.crumb(&project, foreground, muted, cx));
        let named_host = self
            .named_host
            .clone()
            .filter(|_| crumb.is_none() || self.crumb_machine(cx).is_none());
        let panel = self
            .workspace_store
            .read(cx)
            .panel_state_for(self.session_id.as_deref());
        let right_panel_open = panel.right_panel_open;
        let right_tab = panel.right_tab;
        let plan_showing = right_panel_open && right_tab == RightTab::Plan;
        let agents_showing = right_panel_open && right_tab == RightTab::Agents;
        let preview_showing = right_panel_open && right_tab == RightTab::Preview;
        let terminal_open = panel.terminal_open && !self.window_state.read(cx).compact;
        let terminals = self
            .workspace_store
            .read(cx)
            .space_allows(|policy| policy.terminals);
        let diff_showing = right_panel_open && right_tab == RightTab::Diff;
        let title_menu = self.title_menu(title.clone(), is_draft, cwd.clone(), cx);
        let zed =
            crate::remote::ZedEntry::of(self.workspace_store.read(cx), cx).map(|entry| entry.label);
        let label_width = show_actions.then(|| self.measure_labels(cwd.clone(), zed, cx));
        let header = kids!(
            window_drag_area("chat-header-drag", base, window, cx),
            sidebar_toggle,
            ..parent_link,
            kids!(
                hstack()
                    .grow()
                    .min_width(168.)
                    .fill_height()
                    .clip()
                    .gap(8.0)
                    .items_center(),
                ..crumb,
                window_caption::drag_region(
                    title_el
                        .flex_grow(0.)
                        .flex_shrink(1.)
                        .basis(crate::scene::Length::Auto)
                )
                .context_menu(title_menu)
            )
            .when_some(named_host, |header, host| {
                header.child(
                    block()
                        .dbg("chat-host")
                        .flex_shrink(1.)
                        .clip_min()
                        .text_secondary(false, cx)
                        .child(fade_text(host)),
                )
            })
        )
        .when(show_actions, |this| {
            this.children(self.labelled_swap(
                "git-labels",
                labelled && !overflow,
                window,
                cx,
                |this, labelled, cx| this.render_git_button(labelled, &this.motion, cx),
            ))
        });
        let tier = show_actions.then(|| {
            let swap = motion
                .swap("header-tier", usize::from(overflow), 2, window, cx)
                .across();
            let mut layers = Vec::new();
            if swap.shows(1) {
                layers.push((
                    1,
                    self.render_header_overflow(
                        HeaderPanels {
                            terminal: terminals.then_some(terminal_open),
                            plan: plan_showing,
                            agents: agents_cue.map(|_| agents_showing),
                            preview: self
                                .workspace_store
                                .read(cx)
                                .offers_preview()
                                .then_some(preview_showing),
                            diff: diff_showing,
                            pull_requests: self
                                .active_pull_requests(cx)
                                .and_then(|links| crate::pull_requests::badge_label(&links, cx))
                                .map(|_| right_panel_open && right_tab == RightTab::PullRequests),
                        },
                        agents_cue_dot(agents_cue.flatten(), &motion, window, cx),
                        cwd.clone(),
                        zed,
                        self.workspace_store.read(cx).host_key(),
                    ),
                ));
            }
            if swap.shows(0) {
                let mut cue = agents_cue_dot(agents_cue.flatten(), &motion, window, cx);
                let open = self.open_button_swap(cwd.clone(), zed, labelled, window, cx);
                layers.push((
                    0,
                    kids!(
                        hstack().fixed().items_center().gap_xs(cx),
                        ..open,
                        kids!(hstack()
                                .fixed()
                                .gap(4.0), if terminals => self.panel_toggle(
                                        ("panel-layout", None),
                                        IconName::PanelBottom,
                                        (
                                            terminal_open,
                                            tr!("chat.toggle_terminal").into(),
                                            TogglePanel::Terminal,
                                        ),
                                        cx,
                                    ), self.panel_toggle(
                                    ("plan-panel", Some("plan-panel")),
                                    IconName::Map,
                                    (
                                        plan_showing,
                                        tr!("chat.toggle_tasks").into(),
                                        TogglePanel::Plan,
                                    ),
                                    cx,
                                ), ..agents_toggle.map(|toggle| {
                                    toggle.fold_across_gap(
                                        toggle_gap,
                                        self.agents_toggle_button(agents_showing, cue.take(), cx),
                                    )
                                }), ..preview_toggle.map(|toggle| {
                                    toggle.fold_across_gap(
                                        toggle_gap,
                                        self.panel_toggle(
                                            ("preview-panel", None),
                                            IconName::Globe,
                                            (
                                                preview_showing,
                                                tr!("chat.toggle_preview").into(),
                                                TogglePanel::Preview,
                                            ),
                                            cx,
                                        ),
                                    )
                                }), self.panel_toggle(
                                    ("diff-panel", Some("diff-panel")),
                                    IconName::PanelRight,
                                    (
                                        diff_showing,
                                        tr!("chat.toggle_diff").into(),
                                        TogglePanel::Diff,
                                    ),
                                    cx,
                                ), ..self.pane_controls
                                        .map(|panes| pane_menu(panes, &self.motion)))
                    )
                    .widget(),
                ));
            }
            swap.render(layers)
        });
        let header = kids!(
            header,
            ..tier,
            ..self.pane_close.as_ref().map(|close| {
                close.fade(
                    crate::panes::close_button("pane-close", close.value.clone())
                        .motion(&self.motion),
                )
            }),
            ..hosts_caption.then(|| window_caption::caption_controls(window, cx)),
            ..label_width
        );
        block()
            .id_dbg("chat-header-scroll")
            .fixed()
            .fill_width()
            .height(crate::material::bar_height(
                crate::material::Bar::Strip,
                false,
            ))
            .child(header)
            .overflow_x_scroll_area()
            .track_scroll(&self.header_scroll)
            .widget()
    }

    fn sidebar_toggle(&self, collapsed: bool) -> Button {
        Button::new("toggle-sidebar")
            .motion(&self.motion)
            .dbg("toggle-sidebar")
            .on_press(crate::scene::PointerButton::Primary, stop_press)
            .ghost_sm_compact()
            .icon(if collapsed {
                IconName::PanelLeftOpen
            } else {
                IconName::PanelLeft
            })
            .tooltip(if collapsed {
                tr!("sidebar.expand")
            } else {
                tr!("sidebar.collapse")
            })
            .on_activate(|_, _, cx| crate::device::DevicePreferences::toggle_sidebar_collapsed(cx))
    }

    fn title_element(
        is_draft: bool,
        title: Option<&String>,
        foreground: fuju::Color,
        muted: fuju::Color,
        cx: &ClientUi,
    ) -> crate::scene::Block {
        if is_draft {
            crate::material::bar_title(tr!("chat.new_thread"), cx).ink(muted)
        } else {
            match title {
                Some(title) => crate::material::bar_title(title.clone(), cx)
                    .dbg("chat-title")
                    .ink(foreground)
                    .min_width(120.),
                None => crate::material::bar_title(tr!("chat.no_active_thread"), cx).ink(muted),
            }
        }
    }

    fn crumb(
        &self,
        project: &tcode_core::project::Project,
        foreground: fuju::Color,
        muted: fuju::Color,
        cx: &ClientUi,
    ) -> crate::scene::Block {
        kids!(
            hstack()
                .flex_shrink(0.)
                .max_width(220.)
                .min_width(0.0)
                .gap(6.0)
                .items_center()
                .dbg("chat-crumb"),
            crate::project_icon::artwork(self.workspace_store.read(cx).image_host(), project, 16.,),
            crate::material::bar_title(crate::project_icon::label(project), cx)
                .flex_grow(0.)
                .flex_shrink(1.)
                .basis(crate::scene::Length::Auto)
                .min_width(0.0)
                .ink(foreground),
            ..self.crumb_machine(cx).map(|machine| {
                block()
                    .dbg("chat-crumb-machine")
                    .fixed()
                    .ink(muted)
                    .child(format!("· {machine}"))
            }),
            block().fixed().ink(muted).child("/")
        )
    }

    fn crumb_machine(&self, cx: &ClientUi) -> Option<SmolStr> {
        let store = self.workspace_store.read(cx);
        (!store.is_own() && crate::shell::several_hosts(cx)).then(|| store.host_title())
    }

    fn title_menu(
        &self,
        title: Option<String>,
        is_draft: bool,
        cwd: Option<PathBuf>,
        cx: &ClientUi,
    ) -> impl Fn(PopupMenu, &mut Surface, &mut ModelCx<PopupMenu>) -> PopupMenu + use<> {
        let agent_tools = self
            .workspace_store
            .read(cx)
            .session_status_for(self.session_id.as_deref(), cx)
            .is_some_and(|status| status.injected_tools.is_some());
        let self_settles = self
            .workspace_store
            .read(cx)
            .session_status_for(self.session_id.as_deref(), cx)
            .and_then(|status| status.control.as_ref())
            .is_some_and(|control| control.self_settle.is_some())
            || self
                .session_id
                .as_deref()
                .and_then(|id| self.workspace_store.read(cx).thread_meta(id))
                .is_some_and(|meta| meta.finished.is_some_and(|work| !work.suggested));
        let changes = !self.workspace_store.read(cx).view_only();
        let self_settles = changes && self_settles;
        let movable = changes && !is_draft && {
            let active = self.session_id.as_deref();
            active
                .and_then(|id| self.workspace_store.read(cx).thread_meta(id))
                .is_some_and(|meta| meta.worktree.is_none())
        };
        let moving = self.session_id.as_deref().is_some_and(|id| {
            self.workspace_store
                .read(cx)
                .thread_project_move(id, cx)
                .is_some()
        });
        move |menu: PopupMenu, _: &mut Surface, _: &mut ModelCx<PopupMenu>| {
            let menu = menu.when_some(title.clone(), |menu, title| {
                menu.menu(
                    tr_s!("chat.copy_title"),
                    crate::widgets::menu::CopyText(title),
                )
            });
            let menu = menu
                .separator()
                .when(changes, |menu| {
                    menu.menu(
                        tr_s!("pull_requests.link_menu"),
                        crate::pull_requests::OpenLinkDialog,
                    )
                })
                .when(movable, |menu| {
                    menu.menu(tr_s!("sidebar.ctx_move_thread"), OpenMoveThreadDialog)
                })
                .when(self_settles, |menu| {
                    menu.menu(tr_s!("control.self_settle.revoke"), RevokeSelfSettle)
                })
                .when(agent_tools, |menu| {
                    menu.menu(
                        tr_s!("pull_requests.agent_sees"),
                        crate::pull_requests::ShowAgentTools,
                    )
                });
            let menu = match &cwd {
                Some(cwd) => menu.separator().folder_items(&cwd.to_string_lossy(), None),
                None => menu,
            };
            menu.when(moving, |menu| {
                menu.disable_items_except(|action| {
                    let action = action.as_any();
                    !(action.is::<crate::pull_requests::OpenLinkDialog>()
                        || action.is::<OpenMoveThreadDialog>()
                        || action.is::<RevokeSelfSettle>())
                })
            })
        }
    }

    fn open_button_swap(
        &self,
        cwd: Option<PathBuf>,
        zed: Option<&'static str>,
        labelled: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let host = self.workspace_store.read(cx).host_key();
        cwd.zip(zed).and_then(|(cwd, zed)| {
            self.labelled_swap(
                "open-labels",
                labelled,
                window,
                cx,
                move |this, labelled, cx| {
                    Some(this.render_open_button(
                        cwd.clone(),
                        zed,
                        host.clone(),
                        labelled,
                        &this.motion,
                        cx,
                    ))
                },
            )
        })
    }

    fn panel_toggle(
        &self,
        ids: (&'static str, Option<&'static str>),
        icon: IconName,
        state: (bool, SmolStr, TogglePanel),
        cx: &mut ModelCx<Self>,
    ) -> Button {
        let (selected, tooltip, panel) = state;
        Button::new(ids.0)
            .motion(&self.motion)
            .when_some(ids.1, |button, selector| {
                button.test_id(move || selector.into())
            })
            .on_press(crate::scene::PointerButton::Primary, stop_press)
            .ghost_sm_compact()
            .icon(icon)
            .selected(selected)
            .tooltip(tooltip)
            .on_activate(
                cx.handler(move |this, _, window, cx| this.on_toggle_panel(&panel, window, cx)),
            )
    }

    fn agents_toggle_button(
        &self,
        agents_showing: bool,
        cue: Option<Widget>,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        kids!(
            block(),
            self.panel_toggle(
                ("agents-panel", Some("agents-panel")),
                IconName::Bot,
                (
                    agents_showing,
                    tr!("agents.toggle").into(),
                    TogglePanel::Agents,
                ),
                cx,
            ),
            ..cue
        )
    }

    fn measure_labels(
        &self,
        cwd: Option<PathBuf>,
        zed: Option<&'static str>,
        cx: &mut ModelCx<Self>,
    ) -> impl IntoWidget + use<> {
        let host = self.workspace_store.read(cx).host_key();
        let motion = self.motion.scope("measure-labels");
        let mut pairs: Vec<[Option<Widget>; 2]> =
            vec![[true, false].map(|labelled| self.render_git_button(labelled, &motion, cx))];
        if let Some((cwd, zed)) = cwd.zip(zed) {
            pairs.push([true, false].map(|labelled| {
                Some(self.render_open_button(cwd.clone(), zed, host.clone(), labelled, &motion, cx))
            }));
        }
        let measured = self.header_label_width.clone();
        let chat = cx.owner_id();
        hstack()
            .absolute()
            .size(0.)
            .clip()
            .pointer_events(fuju::PointerEvents::None)
            .children(
                pairs
                    .into_iter()
                    .flatten()
                    .map(|item| block().fixed().child(item)),
            )
            .on_children_layout(move |bounds, window, _| {
                let labels = bounds
                    .chunks_exact(2)
                    .map(|pair| pair[0].width - pair[1].width)
                    .sum::<f32>();
                if measured.replace(Some(labels)) != Some(labels) {
                    window.next_frame(move |_, cx| cx.invalidate(chat));
                }
            })
    }

    fn labelled_swap(
        &self,
        key: &'static str,
        labelled: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
        build: impl Fn(&Self, bool, &mut ModelCx<Self>) -> Option<Widget>,
    ) -> Option<Widget> {
        let swap = self
            .motion
            .swap(key, usize::from(labelled), 2, window, cx)
            .across();
        let layers = (0..2)
            .filter(|layer| swap.shows(*layer))
            .map(|layer| Some((layer, build(self, layer == 1, cx)?)))
            .collect::<Option<Vec<_>>>()?;
        Some(swap.render(layers))
    }

    pub(super) fn on_toggle_panel(
        &mut self,
        panel: &TogglePanel,
        _: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        let tab = match panel {
            TogglePanel::Terminal => None,
            TogglePanel::Plan => Some(RightTab::Plan),
            TogglePanel::Agents => Some(RightTab::Agents),
            TogglePanel::Preview => Some(RightTab::Preview),
            TogglePanel::Diff => Some(RightTab::Diff),
            TogglePanel::PullRequests => Some(RightTab::PullRequests),
        };
        if tab.is_some() {
            self.close_drawer_agent(cx);
        }
        self.workspace_store.update(cx, |store, cx| match tab {
            None => store.toggle_terminal_panel_for(session_id, cx),
            Some(tab) => store.toggle_tab_panel_for(&session_id, tab, cx),
        });
    }

    fn render_header_overflow(
        &self,
        panels: HeaderPanels,
        agents_cue: Option<Widget>,
        cwd: Option<PathBuf>,
        zed: Option<&'static str>,
        host: crate::store::HostKey,
    ) -> Widget {
        let panes = self.pane_controls;
        let cwd = cwd.map(|cwd| cwd.to_string_lossy().into_owned());
        let rows = [
            (
                "chat.toggle_terminal",
                panels.terminal,
                TogglePanel::Terminal,
            ),
            ("chat.toggle_tasks", Some(panels.plan), TogglePanel::Plan),
            ("chat.toggle_diff", Some(panels.diff), TogglePanel::Diff),
            ("agents.toggle", panels.agents, TogglePanel::Agents),
            ("chat.toggle_preview", panels.preview, TogglePanel::Preview),
            (
                "pull_requests.toggle",
                panels.pull_requests,
                TogglePanel::PullRequests,
            ),
        ];
        kids!(
            block().fixed(),
            Button::new("header-overflow")
                .motion(&self.motion)
                .dbg("header-overflow")
                .ghost_sm_compact()
                .icon(IconName::Ellipsis)
                .tooltip(tr!("chat.header_more"))
                .dropdown_menu(move |menu, _, _| {
                    let menu =
                        rows.iter()
                            .fold(menu, |menu, (key, checked, panel)| match checked {
                                Some(checked) => {
                                    menu.menu_with_check(tr_s!(*key), *checked, *panel)
                                }
                                None => menu,
                            });
                    let menu = match &cwd {
                        Some(cwd) => directory_items(menu.separator(), cwd, zed, &host),
                        None => menu,
                    };
                    match panes {
                        Some(panes) => pane_items(menu.separator(), panes),
                        None => menu,
                    }
                    .after_choose(crate::shell::focus_pane_composer)
                }),
            ..agents_cue
        )
        .widget()
    }

    fn render_git_button(
        &self,
        labelled: bool,
        motion: &crate::motion::owned::Owned,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let store = self.workspace_store.read(cx);
        let session_id = self.session_id.as_deref();
        let Some((quick, items)) = store.chat_git_controls_for(session_id, cx) else {
            let error = store.chat_git_error_for(session_id, cx)?;
            return Some(self.render_git_error(error, motion, cx));
        };
        let border = cx.theme().border;

        let label: SmolStr = tr_s!(git_action_label_key(quick.label)).into();
        let main_icon = quick
            .action
            .map(git_action_icon)
            .unwrap_or_else(|| Icon::empty().path("icons/git-branch.svg"));
        let mut main = Button::new("git-main")
            .motion(motion)
            .dbg("git-main")
            .ghost_sm()
            .rounded_corners(segment_corners(true, cx))
            .disabled(quick.disabled)
            .aria_label(label.clone())
            .icon(main_icon)
            .when(labelled, |main| main.label(label.clone()));
        if quick.disabled {
            if let Some(hint) = quick.hint {
                main = main.tooltip(tr!(git_hint_key(hint)));
            }
        } else if let Some(action) = quick.action {
            main = main
                .when(!labelled, |main| main.tooltip(label.clone()))
                .on_activate(cx.handler(move |this, _, window, cx| {
                    this.trigger_git_action(action, window, cx);
                }));
        }

        let chat = cx.owner();
        let chevron = crate::material::overlay_popover("git-menu", cx)
            .anchor(Anchor::TopRight)
            .trigger(
                Button::new("git-menu-trigger")
                    .motion(motion)
                    .ghost_sm()
                    .rounded_corners(segment_corners(false, cx))
                    .icon(IconName::ChevronDown),
            )
            .content(move |_state, _window, cx| {
                let muted = cx.theme().muted_foreground;
                let popover = cx.owner();
                let mut menu = vstack().width(210.).pad(4.0).gap(2.0);
                for (index, item) in items.clone().into_iter().enumerate() {
                    let label: SmolStr = tr_s!(git_action_label_key(item.action)).into();
                    let action = item.action;
                    let disabled = item.disabled;
                    let popover = popover.clone();
                    let chat = chat.clone();
                    let fill = if disabled {
                        crate::material::ItemFill::Inert
                    } else {
                        crate::material::ItemFill::Hover
                    };
                    let frame = kids!(
                        crate::material::menu_item_frame(false, fill, cx)
                            .fill_width()
                            .items_center()
                            .text_body(false, cx),
                        git_action_icon(action).ink(muted),
                        block().grow().child(fade_text(label.clone()))
                    );
                    let row = if disabled {
                        let mut row = frame
                            .id(("git-menu-item", index))
                            .role(Role::MenuItem)
                            .aria_label(label)
                            .ink(muted);
                        if let Some(hint) = item.hint {
                            let text: SmolStr = tr!(git_menu_hint_key(action, hint)).into();
                            row = row.with_text_tooltip(text);
                        }
                        row.widget()
                    } else {
                        crate::material::accessible_clickable(
                            frame,
                            ("git-menu-item", index),
                            Role::MenuItem,
                            label,
                            cx,
                        )
                        .pointer()
                        .on_activate(move |_, window, cx| {
                            popover.update(cx, |st, cx| st.dismiss(window, cx));
                            chat.update(cx, |this, cx| this.trigger_git_action(action, window, cx));
                        })
                        .widget()
                    };
                    menu = menu.child(row);
                }
                menu.widget()
            });

        Self::split_action_group(border, main, chevron, cx)
    }

    fn split_action_group(
        border: fuju::Color,
        main: impl IntoWidget,
        chevron: impl IntoWidget,
        cx: &ClientUi,
    ) -> Option<Widget> {
        Some(
            kids!(
                hstack()
                    .fixed()
                    .on_press(crate::scene::PointerButton::Primary, |_, _, cx| cx
                        .stop_propagation())
                    .items_center()
                    .round(crate::material::radius_input(cx))
                    .text_body(false, cx)
                    .border(1.)
                    .border_color(border)
                    .clip(),
                main,
                block().width(1.).height(16.).background(border),
                chevron
            )
            .widget(),
        )
    }

    fn render_git_error(
        &self,
        error: String,
        motion: &crate::motion::owned::Owned,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        hstack()
            .fixed()
            .items_center()
            .round(crate::material::radius_input(cx))
            .border(1.)
            .border_color(cx.theme().border)
            .clip()
            .child(
                Button::new("git-main")
                    .motion(motion)
                    .dbg("git-main")
                    .ghost_sm()
                    .disabled(true)
                    .aria_label(SmolStr::from(error.clone()))
                    .icon(Icon::empty().path("icons/git-branch.svg"))
                    .tooltip(error),
            )
            .on_press(crate::scene::PointerButton::Primary, |_, _, cx| {
                cx.stop_propagation()
            })
            .widget()
    }

    fn trigger_git_action(
        &mut self,
        action: GitAction,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        if action.opens_commit_dialog() {
            self.open_commit_dialog(session_id, action, window, cx);
        } else {
            self.workspace_store.update(cx, |store, _cx| {
                store.run_git_action_for(session_id, action, None, None, None)
            });
        }
    }

    fn open_commit_dialog(
        &mut self,
        session_id: String,
        action: GitAction,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let dialog = cx.model(|cx| {
            CommitDialog::new(self.workspace_store.clone(), session_id, action, window, cx)
        });
        self.commit_dialog = Some(dialog.clone());
        window.open_dialog(cx, move |dlg, window, cx| {
            let content = dialog.clone();
            let footer_dialog = dialog.clone();
            dlg.title(tr_s!("git.commit.title"))
                .wide()
                .content(move |content_el, _window, _cx| content_el.child(content.clone()))
                .footer(render_commit_footer(&footer_dialog, window, cx))
        });
    }

    fn render_open_button(
        &self,
        cwd: PathBuf,
        zed: &'static str,
        host: crate::store::HostKey,
        labelled: bool,
        motion: &crate::motion::owned::Owned,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let border = cx.theme().border;
        let main_cwd = cwd.clone();
        let menu_cwd = cwd.to_string_lossy().into_owned();
        let chevron = Button::new("open-menu-trigger")
            .motion(motion)
            .ghost_sm()
            .rounded_corners(segment_corners(false, cx))
            .icon(IconName::ChevronDown)
            .dropdown_menu(move |menu, _, _| directory_items(menu, &menu_cwd, Some(zed), &host));

        Self::split_action_group(
            border,
            Button::new("open-main")
                .motion(motion)
                .ghost_sm()
                .rounded_corners(segment_corners(true, cx))
                .aria_label(tr!("chat.open"))
                .icon(crate::muted_icon(IconName::ExternalLink, cx))
                .map_view(|main| {
                    if labelled {
                        main.label(tr!("chat.open"))
                    } else {
                        main.tooltip(tr!("chat.open"))
                    }
                })
                .on_activate(cx.handler(move |this, _, window, cx| {
                    let store = this.workspace_store.clone();
                    crate::remote::open_host_path_in_zed(&store, &main_cwd, window, cx);
                })),
            chevron,
            cx,
        )
        .unwrap()
    }
}

fn directory_items(
    menu: PopupMenu,
    cwd: &str,
    zed: Option<&'static str>,
    host: &crate::store::HostKey,
) -> PopupMenu {
    use crate::widgets::menu::{CopyText, OpenPathInZed, RevealPath};
    menu.when_some(zed, |menu, label| {
        menu.menu_with_icon(
            tr_s!(label),
            IconName::ExternalLink,
            OpenPathInZed {
                path: cwd.to_owned(),
                host: Some(host.clone()),
            },
        )
    })
    .menu_with_icon(
        tr_s!("chat.reveal_in_file_manager"),
        IconName::FolderOpen,
        RevealPath(cwd.to_owned()),
    )
    .menu_with_icon(
        tr_s!("chat.copy_path"),
        IconName::Copy,
        CopyText(cwd.to_owned()),
    )
}

fn git_action_icon(action: GitAction) -> Icon {
    match action {
        GitAction::Push => Icon::new(IconName::ArrowUp),
        GitAction::Pull => Icon::empty().path("icons/download.svg"),
        _ => Icon::empty().path("icons/git-branch.svg"),
    }
}

fn render_commit_footer(
    dialog: &Model<CommitDialog>,
    _window: &mut Surface,
    cx: &mut ClientUi,
) -> impl IntoWidget {
    let confirm_label = dialog.update(cx, |d, cx| d.confirm_label(cx));
    let confirm_dialog = dialog.clone();
    kids!(
        crate::overlay::DialogActions::new(),
        Button::new("commit-cancel")
            .ghost()
            .label(tr!("git.commit.cancel"))
            .on_activate(move |_, window, cx| window.close_dialog(cx)),
        Button::new("commit-confirm")
            .primary()
            .label(confirm_label)
            .on_activate(move |_, window, cx| {
                let should_close = confirm_dialog.update(cx, |d, cx| d.confirm(window, cx));
                if should_close {
                    window.close_dialog(cx);
                }
            })
    )
}

fn segment_corners(leading: bool, cx: &ClientUi) -> fuju::Corners {
    let (radius, flat) = (crate::material::radius_input(cx), 0.);
    if leading {
        fuju::Corners {
            top_left: radius,
            top_right: flat,
            bottom_right: flat,
            bottom_left: radius,
        }
    } else {
        fuju::Corners {
            top_left: flat,
            top_right: radius,
            bottom_right: radius,
            bottom_left: flat,
        }
    }
}
