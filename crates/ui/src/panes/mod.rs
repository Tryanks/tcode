use crate::motion::Instant;
use crate::motion::Interpolate as _;
use crate::motion::STEP;
use crate::overlay::Placement;
use crate::scene::Build as _;
use crate::scene::{Axis, Block, Focusable};
use crate::session::{Focus, Subscription, WeakModel};
use crate::ui_prelude::*;
use dock::{Along, NodeId, PaneNode, PaneRef, PanelId};
use fuju::{Point, Rect, Size};
pub(crate) mod dock;
use serde::Deserialize;
use std::cell::Cell;
use std::rc::Rc;

mod drawer;
mod glide;
mod layout_swap;
mod zoom;

pub(crate) use drawer::{CloseRightPanel, Drawer, RIGHT_PANEL_CONTEXT, panel_covers};
pub(crate) use glide::{Before, Glides, Held, window_jumped};
pub(crate) use layout_swap::LayoutSwap;
pub(crate) use zoom::{PaneZoom, Zoom};

use crate::chat::{ChatView, WindowEdges};
use crate::shell::PaneCommand;
use crate::store::{HostKey, ThreadKey, WorkspaceStore};

const ROW_HOVERED_FILL: f32 = 0.6;

crate::shortcut::commands!(
    tcode,
    [SplitRight, SplitDown, ClosePane, CloseOtherPanes, ZoomPane]
);

pub(crate) const WAITING_CONTEXT: &str = "WaitingPane";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub(crate) enum Side {
    Left,
    Right,
    Up,
    Down,
}

impl Side {
    pub(crate) const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Up, Self::Down];

    pub(crate) fn icon(self) -> IconName {
        match self {
            Self::Left => IconName::ArrowLeft,
            Self::Right => IconName::ArrowRight,
            Self::Up => IconName::ArrowUp,
            Self::Down => IconName::ArrowDown,
        }
    }
}

crate::actions!(tcode @copy =>
    pub(crate) enum FocusPane { Left, Right, Up, Down, Next, Previous }
    pub(crate) struct SwapPane(pub(crate) Side);
    pub(crate) struct MoveThreadToPane(pub(crate) Side);
    pub(crate) enum PaneLayout { Columns, Grid, OneBesideTwo, Single, SpreadAgents }
);
crate::actions!(tcode @debug => pub(crate) struct OpenInNewPane(pub(crate) ThreadKey););

impl FocusPane {
    pub(crate) fn side(self) -> Option<Side> {
        match self {
            Self::Left => Some(Side::Left),
            Self::Right => Some(Side::Right),
            Self::Up => Some(Side::Up),
            Self::Down => Some(Side::Down),
            Self::Next | Self::Previous => None,
        }
    }
}

impl SwapPane {
    pub(crate) fn label(self) -> std::borrow::Cow<'static, str> {
        match self.0 {
            Side::Left => tr!("panes.swap_left"),
            Side::Right => tr!("panes.swap_right"),
            Side::Up => tr!("panes.swap_up"),
            Side::Down => tr!("panes.swap_down"),
        }
    }
}

impl MoveThreadToPane {
    pub(crate) fn label(self) -> std::borrow::Cow<'static, str> {
        match self.0 {
            Side::Left => tr!("panes.move_left"),
            Side::Right => tr!("panes.move_right"),
            Side::Up => tr!("panes.move_up"),
            Side::Down => tr!("panes.move_down"),
        }
    }
}

impl PaneLayout {
    pub(crate) const ALL: [Self; 5] = [
        Self::Columns,
        Self::Grid,
        Self::OneBesideTwo,
        Self::Single,
        Self::SpreadAgents,
    ];

    pub(crate) fn splits(self, count: usize) -> Vec<(usize, Placement)> {
        match self {
            Self::Single => Vec::new(),
            Self::Columns => vec![(0, Placement::Right)],
            Self::Grid => vec![
                (0, Placement::Right),
                (0, Placement::Bottom),
                (1, Placement::Bottom),
            ],
            Self::OneBesideTwo => vec![(0, Placement::Right), (1, Placement::Bottom)],
            Self::SpreadAgents => (0..count.saturating_sub(1))
                .map(|ix| match ix {
                    0 => (0, Placement::Right),
                    ix => (ix, Placement::Bottom),
                })
                .collect(),
        }
    }

    pub(crate) fn icon(self) -> IconName {
        match self {
            Self::Columns => IconName::Columns2,
            Self::Grid | Self::OneBesideTwo => IconName::LayoutDashboard,
            Self::Single => IconName::Square,
            Self::SpreadAgents => IconName::Users,
        }
    }

    pub(crate) fn label(self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::Columns => tr!("panes.layout_columns"),
            Self::Grid => tr!("panes.layout_grid"),
            Self::OneBesideTwo => tr!("panes.layout_one_beside_two"),
            Self::Single => tr!("panes.layout_single"),
            Self::SpreadAgents => tr!("panes.spread_agents"),
        }
    }
}

pub(crate) const MAX_PANES: usize = 6;

type Entered = Rc<dyn Fn(Model<ThreadPanel>, &mut Surface, &mut ClientUi)>;

pub(crate) struct ThreadPanel {
    chat: Model<ChatView>,
    frame: Model<crate::chat::ChatFrame>,
    drawer: Model<Drawer>,
    split: Model<drawer::Split>,
    preview: Rc<std::cell::RefCell<Option<Model<crate::preview_panel::PreviewPanel>>>>,
    conversation: Rc<Cell<Rect>>,
    session_id: Option<String>,
    store: Model<WorkspaceStore>,
    moved_away: Option<MovedAway>,
    focus_handle: Focus,
    bounds: Rc<Cell<Rect>>,
    slot: Rc<Cell<Rect>>,
    among_others: bool,
    row_hovered: bool,
    zoom: PaneZoom,
    closing: bool,
    lease: Option<(Model<WorkspaceStore>, String)>,
    fading_out: bool,
    awaiting: bool,
    held: Held,
    flight: Option<(Rect, Instant)>,
    motion: crate::motion::owned::Owned,
    on_entered: Entered,
    _focus: Subscription,
    _focus_in: Subscription,
    _release: Subscription,
}

impl ThreadPanel {
    pub(crate) fn new(
        chat: Model<ChatView>,
        drawer: Drawer,
        on_entered: impl Fn(Model<ThreadPanel>, &mut Surface, &mut ClientUi) + 'static,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let focus = cx.on_focus(&focus_handle, window, |panel, window, cx| {
            if panel.session_id.is_some() {
                panel
                    .chat
                    .update(cx, |chat, cx| chat.focus_composer(window, cx));
            }
        });
        let on_entered: Entered = Rc::new(on_entered);
        let focus_in = cx.on_focus_in(
            &focus_handle,
            window,
            clone_move!(on_entered => move |_, window, cx| {
                let (pane, on_entered) = (cx.owner(), on_entered.clone());
                window.defer(cx, move |window, cx| on_entered(pane, window, cx));
            }),
        );
        let session_id = chat.read(cx).session_id().map(str::to_owned);
        let store = chat.read(cx).workspace_store().clone();
        let frame = chat.read(cx).frame();
        let release = cx.on_release(|panel: &mut Self, cx| panel.hold(None, cx));
        let preview = drawer.preview();
        let drawer = {
            let pane = cx.weak();
            cx.model(|_| drawer.in_pane(pane))
        };
        let mut panel = Self {
            session_id: None,
            store,
            moved_away: None,
            chat,
            frame,
            preview,
            split: drawer::Split::new(
                drawer.downgrade(),
                |drawer: &mut Drawer, width| drawer.set_pane_width(width),
                cx,
            ),
            drawer,
            conversation: Rc::default(),
            focus_handle,
            bounds: Rc::default(),
            slot: Rc::default(),
            among_others: false,
            row_hovered: false,
            zoom: PaneZoom::default(),
            closing: false,
            lease: None,
            fading_out: false,
            awaiting: false,
            held: Held::default(),
            flight: None,
            motion: Default::default(),
            on_entered,
            _focus: focus,
            _focus_in: focus_in,
            _release: release,
        };
        panel.hold(session_id.as_deref(), cx);
        panel.session_id = session_id;
        panel
    }

    fn hold(&mut self, session_id: Option<&str>, cx: &mut ClientUi) {
        let lease = session_id.map(|session_id| {
            let store = self.chat.read(cx).workspace_store().clone();
            (store, session_id.to_owned())
        });
        if self.lease == lease {
            return;
        }
        if let Some((store, session_id)) = &lease {
            store.update(cx, |store, _| store.lease_timeline(session_id));
        }
        if let Some((store, released)) = std::mem::replace(&mut self.lease, lease) {
            store.update(cx, |store, cx| store.release_timeline(&released, cx));
        }
    }

    pub(crate) fn chat(&self) -> Model<ChatView> {
        self.chat.clone()
    }

    pub(crate) fn frame(&self) -> Model<crate::chat::ChatFrame> {
        self.frame.clone()
    }

    pub(crate) fn shows_moved_away(&self) -> bool {
        self.moved_away.is_some()
    }

    pub(crate) fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub(crate) fn store(&self) -> &Model<WorkspaceStore> {
        &self.store
    }

    pub(crate) fn host(&self, cx: &ClientUi) -> HostKey {
        self.store.read(cx).host_key()
    }

    pub(crate) fn thread(&self, cx: &ClientUi) -> Option<ThreadKey> {
        Some(self.store.read(cx).thread_key(self.session_id.as_deref()?))
    }

    pub(crate) fn replace_chat(
        &mut self,
        chat: Model<ChatView>,
        from: Option<Rect>,
        cx: &mut ModelCx<Self>,
    ) -> Model<ChatView> {
        let session_id = chat.read(cx).session_id().map(str::to_owned);
        self.store = chat.read(cx).workspace_store().clone();
        self.frame = chat.read(cx).frame();
        self.fading_out = false;
        if session_id.is_some() {
            self.moved_away = None;
        }
        self.await_chat(false, cx);
        let replaced = std::mem::replace(&mut self.chat, chat);
        self.hold(session_id.as_deref(), cx);
        self.session_id = session_id;
        self.flight = from
            .filter(|from| !cx.reduce_motion() && *from != self.conversation_bounds())
            .map(|from| (from, cx.clock().now()));
        cx.changed();
        replaced
    }

    pub(crate) fn chat_drawn(&self, cx: &ClientUi) -> Rect {
        let to = self.conversation_bounds();
        match self.flight {
            Some((from, at)) => from.interpolate(to, flight_progress(at, cx)),
            None => to,
        }
    }

    pub(crate) fn set_session(&mut self, session_id: Option<String>, cx: &mut ModelCx<Self>) {
        let fading_out = session_id.is_none()
            && self.among_others
            && (self.session_id.is_some() || self.fading_out);
        let waited = self.among_others && self.session_id.is_none() && !self.fading_out;
        if session_id.is_some() {
            self.moved_away = None;
        }
        self.session_id = session_id.clone();
        self.fading_out = fading_out;
        self.await_chat(waited && session_id.is_some(), cx);
        if !fading_out {
            self.hold(session_id.as_deref(), cx);
            self.chat
                .update(cx, |chat, cx| chat.set_session(session_id, cx));
        }
        cx.changed();
    }

    pub(crate) fn show_moved_away(&mut self, moved: MovedAway, cx: &mut ModelCx<Self>) {
        self.set_session(None, cx);
        self.moved_away = Some(moved);
        cx.changed();
    }

    fn await_chat(&mut self, awaiting: bool, cx: &mut ModelCx<Self>) {
        if self.awaiting != awaiting {
            self.awaiting = awaiting;
            ChatView::set_held(&self.chat, awaiting, cx);
        }
    }

    pub(crate) fn set_among_others(this: &Model<Self>, among_others: bool, cx: &mut ClientUi) {
        if this.read(cx).among_others != among_others {
            this.update(cx, |pane, cx| {
                pane.among_others = among_others;
                cx.changed();
            });
        }
    }

    pub(crate) fn set_row_hovered(this: &Model<Self>, hovered: bool, cx: &mut ClientUi) {
        if this.read(cx).row_hovered != hovered {
            this.update(cx, |pane, cx| {
                pane.row_hovered = hovered;
                cx.changed();
            });
        }
    }

    pub(crate) fn set_zoom(this: &Model<Self>, zoom: PaneZoom, cx: &mut ClientUi) {
        if this.read(cx).zoom != zoom {
            this.update(cx, |pane, cx| {
                pane.zoom = zoom;
                pane.set_preview_covered(zoom.beneath, cx);
                cx.changed();
            });
        }
    }

    pub(crate) fn slot(&self) -> Rect {
        self.slot.get()
    }

    pub(crate) fn is_closing(&self) -> bool {
        self.closing
    }

    pub(crate) fn set_closing(&mut self, cx: &mut ModelCx<Self>) {
        self.closing = true;
        cx.changed();
    }

    pub(crate) fn set_held(this: &Model<Self>, held: Held, cx: &mut ClientUi) {
        if this.read(cx).held != held {
            this.update(cx, |pane, cx| {
                pane.held = held;
                cx.changed();
            });
        }
    }

    pub(crate) fn bounds(&self) -> Rect {
        self.bounds.get()
    }

    fn act(&self, command: PaneCommand, cx: &mut ModelCx<Self>) {
        crate::shell::pane_command(cx.owner(), command, cx);
    }

    fn flying_chat(&self, cx: &ClientUi) -> Widget {
        let at = self.chat_drawn(cx);
        let size = self.conversation_bounds().size();
        let session = self.session_id.clone().unwrap_or_default();
        block()
            .fill()
            .child(
                block()
                    .popup(crate::overlay::floating(
                        fuju::PopupMode::Passive,
                        fuju::Placement::At(at.origin()),
                    ))
                    .dbg(format!("flying-chat-{session}"))
                    .width(at.width)
                    .height(at.height)
                    .clip()
                    .background(
                        crate::material::opaque_canvas(cx)
                            .blend(crate::material::content_surface(cx)),
                    )
                    .shadow_small()
                    .child(
                        block()
                            .width(size.width)
                            .height(size.height)
                            .child(self.frame.clone()),
                    ),
            )
            .widget()
    }
}

fn flight_progress(at: Instant, cx: &ClientUi) -> f32 {
    crate::motion::Curve::new(STEP).progress(cx.clock().now().saturating_duration_since(at))
}

impl Focusable for ThreadPanel {
    fn focus_handle(&self, _: &ClientUi) -> Focus {
        self.focus_handle.clone()
    }
}

pub(crate) type OpenMachine = Rc<dyn Fn(&mut Surface, &mut ClientUi)>;

#[derive(Clone)]
pub(crate) struct MovedAway {
    pub machine: String,
    pub open: Option<(String, OpenMachine)>,
    pub project: bool,
}

impl ThreadPanel {
    fn waiting(&self) -> bool {
        self.among_others && (self.session_id.is_none() || self.awaiting)
    }

    pub(super) fn conversation(
        this: &Model<Self>,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Widget {
        const WAITING: usize = 0;
        const CHAT: usize = 1;
        const MOVED: usize = 2;
        let (waiting, awaiting, fading_out, moved_away, motion) = {
            let pane = this.read(cx);
            (
                pane.waiting(),
                pane.awaiting,
                pane.fading_out,
                pane.moved_away.clone(),
                pane.motion.clone(),
            )
        };
        let content = motion
            .layers(
                "pane-content",
                if moved_away.is_some() {
                    MOVED
                } else if waiting {
                    WAITING
                } else {
                    CHAT
                },
                3,
                window,
                cx,
            )
            .fill();
        let content = if awaiting {
            content.stage(CHAT)
        } else {
            content
        };
        let mut layers = Vec::new();
        if content.shows(MOVED)
            && let Some(moved) = moved_away
        {
            let spacing = cx.theme().tokens.spacing.sm;
            let open = moved.open.map(|(label, open)| {
                Button::new_dbg("moved-away-open")
                    .label(label)
                    .on_activate(move |_, window, cx| open(window, cx))
            });
            layers.push((
                MOVED,
                kids!(vstack()
                    .dbg("moved-away-pane")

                    .fill(), crate::material::empty_state(
                            Icon::new(IconName::ArrowRightLeft),
                            if moved.project {
                                tr!("machines.move.project_moved", machine = moved.machine)
                            } else {
                                tr!("machines.move.thread_moved", machine = moved.machine)
                            },
                            "",
                            cx,
                        )
                        .children(open), if waiting => block()
                                .absolute()
                                .top(spacing)
                                .right(spacing)
                                .child(close_button("moved-away-close", this.downgrade())))
                .widget(),
            ));
        }
        if content.shows(WAITING) {
            let spacing = cx.theme().tokens.spacing.sm;
            layers.push((
                WAITING,
                kids!(
                    vstack().dbg("waiting-pane").fill(),
                    crate::material::empty_state(
                        Icon::new(IconName::Columns2),
                        tr!("panes.waiting"),
                        "",
                        cx,
                    ),
                    block()
                        .absolute()
                        .top(spacing)
                        .right(spacing)
                        .child(close_button("waiting-pane-close", this.downgrade()))
                )
                .widget(),
            ));
        }
        if content.shows(CHAT) {
            let pane = this.read(cx);
            let flying = !cx.reduce_motion()
                && pane
                    .flight
                    .is_some_and(|(_, at)| flight_progress(at, cx) < 1.);
            let landed = !flying && pane.flight.is_some();
            let chat = if flying {
                window.request_animation_frame();
                pane.flying_chat(cx)
            } else {
                pane.frame.clone().widget()
            };
            layers.push((CHAT, chat));
            if landed {
                this.update(cx, |pane, _| pane.flight = None);
            }
        } else if fading_out {
            this.update(cx, |pane, cx| {
                pane.fading_out = false;
                cx.defer_in(window, |panel, _, cx| {
                    if panel.session_id.is_none() && !panel.fading_out {
                        panel.hold(None, cx);
                        panel.chat.update(cx, |chat, cx| chat.set_session(None, cx));
                    }
                });
            });
        }
        content.render(layers).fill().widget()
    }
}

impl Component for ThreadPanel {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let bounds = self.bounds.clone();
        let held = self.held;
        if self.awaiting && self.chat.read(cx).appears(cx) {
            self.await_chat(false, cx);
        }
        if self.awaiting {
            window.request_animation_frame();
        }
        let waiting = self.waiting();
        let (pane, on_entered) = (cx.weak(), self.on_entered.clone());
        let chat = self.chat.clone();
        kids!(block()
            .fill()
            .when(waiting || self.zoom.overlaid, |pane| {
                pane.focus_target(&self.focus_handle)
            })
            .capture_any_mouse_down(move |_,w,cx|{
                if let Some(pane)=pane.upgrade(){on_entered(pane,w,cx);}
            })
            .on_drop(move |thread:&ThreadKey,w,cx|crate::shell::drop_on_pane_of(&chat,thread,w,cx))
            .when(waiting, |pane| pane.shortcuts(WAITING_CONTEXT))
            .on_layout(move |painted,_,_|bounds.set(painted))
            .on_action(cx.handler(|this, _: &SplitRight, _, cx| {
                this.act(PaneCommand::Split(crate::overlay::Placement::Right), cx)
            }))
            .on_action(cx.handler(|this, _: &SplitDown, _, cx| {
                this.act(PaneCommand::Split(crate::overlay::Placement::Bottom), cx)
            }))
            .on_action(cx.handler(|this, _: &ClosePane, _, cx| this.act(PaneCommand::Close, cx)))
            .on_action(cx.handler(|this, _: &CloseOtherPanes, _, cx| {
                this.act(PaneCommand::CloseOthers, cx)
            }))
            .on_action(cx.handler(|this, _: &ZoomPane, _, cx| this.act(PaneCommand::Zoom, cx)))
            .on_action(
                cx.handler(|this, swap: &SwapPane, _, cx| this.act(PaneCommand::Swap(swap.0), cx)),
            )
            .on_action(cx.handler(|this, to: &MoveThreadToPane, _, cx| {
                this.act(PaneCommand::Move(to.0), cx)
            })), block()
                    .clip()
                    .map_view(|content| match held.size.width {
                        Some(width) => content.width(width).fixed(),
                        None => content.fill_width(),
                    })
                    .map_view(|content| match held.size.height {
                        Some(height) => content.height(height).fixed(),
                        None => content.fill_height(),
                    })
                    .opacity(held.opacity)
                    .child(self.split.clone()), if self.closing => crate::motion::shield())
    }
}

pub(crate) fn close_button(id: &'static str, pane: WeakModel<ThreadPanel>) -> Button {
    crate::widgets::button::close_button(id, tr!("panes.close")).on_activate(move |_, _, cx| {
        if let Some(pane) = pane.upgrade() {
            crate::shell::pane_command(pane, PaneCommand::Close, cx);
        }
    })
}

pub(crate) type DropTarget = Rc<dyn Fn(&Surface, &ClientUi) -> Option<Rect>>;

pub(crate) type HandleHeld = Rc<Cell<Option<(Axis, Point)>>>;

pub(crate) type EvenSplit = Rc<dyn Fn(Axis, Point, &mut Surface, &mut ClientUi)>;

fn drop_placeholder(target: Option<Rect>, window: &mut Surface, cx: &mut ClientUi) -> Widget {
    let id = "pane-drop-placeholder";
    let Some(shown) = crate::motion::shown(id, target, window, cx) else {
        return crate::empty();
    };
    let travel = shown.leaving() || shown.progress() > 0.;
    let to = shown.value;
    let mut spring = |channel, target| -> f32 {
        crate::motion::spring(
            (id, channel),
            target,
            crate::motion::Spring::new(STEP)
                .with_epsilon(0.25)
                .with_travel(travel),
            window,
            cx,
        )
    };
    let left = spring("left", to.x);
    let top = spring("top", to.y);
    let width = spring("width", to.width);
    let height = spring("height", to.height);
    let inset = cx.theme().tokens.spacing.sm;
    let accent = cx.theme().primary;
    block()
        .popup(crate::overlay::floating(
            fuju::PopupMode::Passive,
            fuju::Placement::At(Point::new(left + inset, top + inset)),
        ))
        .dbg("pane-drop-indicator")
        .width((width - inset * 2.).max(0.))
        .height((height - inset * 2.).max(0.))
        .opacity(shown.progress())
        .round(crate::material::radius_card(cx))
        .border(1.)
        .border_color(accent.opacity(0.5))
        .background(accent.opacity(0.1))
        .widget()
}
fn render_slot(panel: Model<ThreadPanel>, window: &mut Surface, cx: &mut ClientUi) -> Block {
    let (zoom, slot, motion, hovered) = {
        let pane = panel.read(cx);
        (
            pane.zoom,
            pane.slot.clone(),
            pane.motion.clone(),
            pane.row_hovered,
        )
    };
    let fill = cx.theme().list_active.opacity(ROW_HOVERED_FILL);
    let fill = motion.transition(
        "row-hovered",
        if hovered { fill } else { fill.opacity(0.) },
        window,
        cx,
    );
    block()
        .id(panel.id())
        .fill()
        .on_layout(move |rect, _, _| slot.set(rect))
        .map_view(|this| match zoom.overlaid {
            true => this.child(block().fill()),
            false => this.child(panel),
        })
        .child_if(fill.a > 0, || {
            block().dbg("pane-row-hovered").fill_abs().background(fill)
        })
}

pub(crate) fn same_layout(
    now: &PaneNode,
    planned: &PaneNode,
    same: &impl Fn(PanelId, PanelId) -> bool,
    size: Size,
) -> bool {
    match (now.kind(), planned.kind()) {
        (PaneRef::Panel(a), PaneRef::Panel(b)) => same(a, b),
        (
            PaneRef::Split {
                axis,
                children: now,
                sizes: now_sizes,
            },
            PaneRef::Split {
                axis: planned_axis,
                children: planned,
                sizes: planned_sizes,
            },
        ) if axis == planned_axis && now.len() == planned.len() => {
            let extent = size.along(axis);
            let shares = glide::tree_shares(now_sizes, extent);
            let planned_shares = glide::tree_shares(planned_sizes, extent);
            now.iter()
                .zip(planned)
                .zip(shares.iter().zip(&planned_shares))
                .all(|((now, planned), (share, planned_share))| {
                    (extent * (share - planned_share)).abs() < 1.
                        && same_layout(
                            now,
                            planned,
                            same,
                            size.apply_along(axis, |_| extent * *share),
                        )
                })
        }
        _ => false,
    }
}

pub(crate) fn pane_rects(node: &PaneNode, area: Rect, rects: &mut Vec<(PanelId, Rect)>) {
    node.collect_rects(area, rects);
}

pub(crate) fn min_width(
    node: &PaneNode,
    edges: WindowEdges,
    pane_min: &impl Fn(PanelId, WindowEdges) -> f32,
) -> f32 {
    match node.kind() {
        PaneRef::Panel(id) => pane_min(id, edges),
        PaneRef::Split {
            axis: Axis::Horizontal,
            children,
            ..
        } => children
            .iter()
            .enumerate()
            .map(|(ix, child)| min_width(child, column_edges(edges, ix, children.len()), pane_min))
            .sum(),
        PaneRef::Split { children, .. } => children
            .iter()
            .enumerate()
            .map(|(ix, child)| min_width(child, row_edges(edges, ix), pane_min))
            .fold(0., f32::max),
    }
}

pub(crate) fn held_split(
    node: &PaneNode,
    axis: Axis,
    at: Point,
    painted: &impl Fn(PanelId) -> Option<Rect>,
) -> Option<NodeId> {
    let mut nearest = None;
    seams(node, axis, at, painted, &mut nearest);
    nearest.map(|(_, _, split)| split)
}

fn seams(
    node: &PaneNode,
    axis: Axis,
    at: Point,
    painted: &impl Fn(PanelId) -> Option<Rect>,
    nearest: &mut Option<(bool, f32, NodeId)>,
) -> Option<Rect> {
    let union = |bounds: &mut dyn Iterator<Item = Rect>| {
        bounds
            .filter(|bounds| !bounds.is_empty())
            .reduce(|all, bounds| all.union(bounds))
    };
    match node.kind() {
        PaneRef::Panel(panel) => painted(panel),
        PaneRef::Split {
            axis: along,
            children,
            ..
        } => {
            let slots: Vec<_> = children
                .iter()
                .map(|child| seams(child, axis, at, painted, nearest))
                .collect();
            let drawn = union(&mut slots.iter().flatten().copied());
            if along == axis
                && let Some(drawn) = drawn
            {
                let (pointer, off) = match axis {
                    Axis::Horizontal => (at.x, at.y < drawn.y || at.y > drawn.bottom()),
                    Axis::Vertical => (at.y, at.x < drawn.x || at.x > drawn.right()),
                };
                let span = |slot: &Rect| match axis {
                    Axis::Horizontal => (slot.x, slot.right()),
                    Axis::Vertical => (slot.y, slot.bottom()),
                };
                for pair in slots.windows(2) {
                    let seam = [
                        pair[0].map(|slot| span(&slot).1),
                        pair[1].map(|slot| span(&slot).0),
                    ];
                    for seam in seam.into_iter().flatten() {
                        let away = (seam - pointer).abs();
                        if nearest
                            .is_none_or(|(was_off, was_away, _)| (off, away) < (was_off, was_away))
                        {
                            *nearest = Some((off, away, node.id()));
                        }
                    }
                }
            }
            drawn
        }
    }
}

pub(crate) fn parent_split(node: &PaneNode, child: NodeId) -> Option<NodeId> {
    let PaneRef::Split { children, .. } = node.kind() else {
        return None;
    };
    if children.iter().any(|held| held.id() == child) {
        return Some(node.id());
    }
    children.iter().find_map(|held| parent_split(held, child))
}

pub(crate) fn edges_of(node: &PaneNode, edges: WindowEdges, panel: PanelId) -> Option<WindowEdges> {
    match node.kind() {
        PaneRef::Panel(id) => (id == panel).then_some(edges),
        PaneRef::Split { axis, children, .. } => {
            children.iter().enumerate().find_map(|(ix, child)| {
                let edges = match axis {
                    Axis::Horizontal => column_edges(edges, ix, children.len()),
                    Axis::Vertical => row_edges(edges, ix),
                };
                edges_of(child, edges, panel)
            })
        }
    }
}

fn column_edges(edges: WindowEdges, ix: usize, count: usize) -> WindowEdges {
    WindowEdges {
        left: edges.left && ix == 0,
        right: edges.right && ix + 1 == count,
    }
}

fn row_edges(edges: WindowEdges, ix: usize) -> WindowEdges {
    WindowEdges {
        left: edges.left && ix == 0,
        right: edges.right && ix == 0,
    }
}

pub(crate) fn neighbour(from: Rect, panes: &[Rect], side: Side) -> Option<usize> {
    let across_rows = |to: &Rect| to.y < from.bottom() && to.bottom() > from.y;
    let across_columns = |to: &Rect| to.x < from.right() && to.right() > from.x;
    let gap = |to: &Rect| -> Option<f32> {
        let (gap, beside) = match side {
            Side::Left => (from.x - to.right(), across_rows(to)),
            Side::Right => (to.x - from.right(), across_rows(to)),
            Side::Up => (from.y - to.bottom(), across_columns(to)),
            Side::Down => (to.y - from.bottom(), across_columns(to)),
        };
        let gap = f32::from(gap);
        (beside && gap >= -1.).then_some(gap)
    };
    let center = from.center();
    let offset = |to: &Rect| {
        let offset = to.center() - center;
        f32::from(offset.x).abs() + f32::from(offset.y).abs()
    };
    panes
        .iter()
        .enumerate()
        .filter(|(_, to)| **to != from)
        .filter_map(|(ix, to)| Some((ix, gap(to)?, offset(to))))
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)))
        .map(|(ix, ..)| ix)
}
