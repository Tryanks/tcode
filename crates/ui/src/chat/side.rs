use crate::motion::Instant;
use crate::motion::STEP;
use crate::ui_prelude::*;
use std::time::Duration;

use crate::scene::Interactive as _;
use crate::scene::fraction;
use crate::session::WeakModel;
use crate::widgets::split::{GripStatus, drag_band};

use super::ChatView;
use crate::conversation_ui::SideTarget;
use crate::material::CHAT_SIDE_GRIP;
use crate::motion::Colour;
use crate::motion::owned::Owned;
use crate::store::WorkspaceStore;

pub(crate) fn agent_host(
    chat: &WeakModel<ChatView>,
    lead: Option<&WeakModel<ChatView>>,
    shows_thread: bool,
    window_state: &Model<crate::window_state::WindowState>,
    cx: &ClientUi,
) -> Option<Model<ChatView>> {
    if window_state.read(cx).compact {
        return None;
    }
    match lead {
        Some(lead) => lead.upgrade(),
        None => shows_thread.then(|| chat.upgrade()).flatten(),
    }
}

impl ChatView {
    pub(super) fn agent_host(&self, cx: &mut ModelCx<Self>) -> Option<Model<ChatView>> {
        agent_host(
            &cx.owner().downgrade(),
            self.side_of.as_ref().map(|of| &of.lead),
            self.session_id.is_some(),
            &self.window_state,
            cx,
        )
    }
}

crate::shortcut::commands!(tcode_chat, [CloseSide]);

pub(crate) const SIDE_CONTEXT: &str = "ChatSide";

const SIDE_SHARE: f32 = 1. / 3.;
const SLIDE: Duration = Duration::from_millis(250);
const EXPAND: Duration = Duration::from_millis(400);
const EXPAND_BACK: Duration = Duration::from_millis(300);
const EXPAND_REST: f32 = 0.001;
const OPEN_SURFACE: f32 = 0.4;
const OPEN_CONTENT: (f32, f32) = (0.3, 0.8);
const BACK_FADE: f32 = 0.45;
const LEAVE_FADE: Duration = Duration::from_millis(120);
const CROSS_SWAP: f32 = 0.5;
const CROSS_LOW: f32 = 0.25;
const SURFACE: &str = "chat-side-surface";
const HELD: &str = "chat-side-held";
const SHEET_INSET: f32 = 8.;
const SHEET_SCRIM: f32 = 0.15;
const BACK_WIDEST: f32 = 160.;
const GRIP_LENGTH: f32 = 36.;
const GRIP_WIDTH: f32 = 4.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SideMode {
    Slot,
    Overlay,
}

struct SideHost {
    target: SideTarget,
    lead: String,
    thread: Option<SideThread>,
    terminal: Option<Model<crate::terminal_drawer::TerminalDrawer>>,
    origin: Option<SmolStr>,
}

struct SideThread {
    chat: Model<ChatView>,
    frame: Model<super::ChatFrame>,
    opened: bool,
}

impl SideHost {
    fn session_id(&self) -> Option<&str> {
        match &self.target {
            SideTarget::Thread(id) => Some(id),
            SideTarget::Question(_) | SideTarget::NewQuestion | SideTarget::Terminal(_) => None,
        }
    }
}

struct Expand {
    origin: Option<SmolStr>,
    from: Option<(fuju::Rect, f32)>,
    held: Option<(fuju::Rect, f32)>,
    laid: Option<fuju::Rect>,
    phase: ExpandPhase,
}

#[derive(Clone, Copy)]
struct Shown {
    surface: f32,
    content: f32,
}

impl Shown {
    const FULLY: Self = Self {
        surface: 1.,
        content: 1.,
    };
    const NOT: Self = Self {
        surface: 0.,
        content: 0.,
    };
}

#[derive(Clone, Copy)]
enum ExpandPhase {
    Open {
        at: Instant,
        grown: f32,
        shown: Shown,
    },
    Closing {
        at: Instant,
        grown: f32,
        shown: Shown,
        drawn: bool,
    },
    Leaving {
        at: Instant,
        shown: Shown,
    },
    Crossing {
        at: Instant,
        shown: Shown,
        leaves: SideMode,
    },
    Swapping {
        at: Instant,
        leaves: SideMode,
    },
}

fn spring_left(elapsed: Duration, response: Duration) -> f32 {
    let omega = std::f32::consts::TAU / response.as_secs_f32();
    let t = omega * elapsed.as_secs_f32();
    (1. + t) * (-t).exp()
}

fn ramp(way: f32, from: f32, to: f32) -> f32 {
    ((way - from) / (to - from)).clamp(0., 1.)
}

fn mix(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

impl Expand {
    fn left(&self, now: Instant) -> f32 {
        match self.phase {
            ExpandPhase::Open { at, .. } => spring_left(now.saturating_duration_since(at), EXPAND),
            ExpandPhase::Closing { at, .. } => {
                spring_left(now.saturating_duration_since(at), EXPAND_BACK)
            }
            _ => 1.,
        }
    }

    fn at(&self, now: Instant) -> (f32, Shown) {
        let left = self.left(now);
        let way = 1. - left;
        match self.phase {
            ExpandPhase::Open { grown, shown, .. } => {
                let surface = mix(shown.surface, 1., ramp(way, 0., OPEN_SURFACE));
                let content = if self.origin.is_some() {
                    let (from, to) = OPEN_CONTENT;
                    mix(shown.content, 1., ramp(way, from, to))
                } else if way < CROSS_SWAP {
                    mix(shown.content, CROSS_LOW, ramp(way, 0., CROSS_SWAP))
                } else {
                    mix(CROSS_LOW, 1., ramp(way, CROSS_SWAP, 1.))
                };
                (1. - (1. - grown) * left, Shown { surface, content })
            }
            ExpandPhase::Closing { grown, shown, .. } => {
                let fade = 1. - ramp(way, BACK_FADE, 1.);
                (
                    grown * left,
                    Shown {
                        surface: shown.surface * fade,
                        content: shown.content * fade,
                    },
                )
            }
            ExpandPhase::Leaving { at, shown } => {
                let since = now.saturating_duration_since(at).as_secs_f32();
                let out = (since / LEAVE_FADE.as_secs_f32()).min(1.);
                (
                    1.,
                    Shown {
                        content: shown.content * (1. - out),
                        ..shown
                    },
                )
            }
            ExpandPhase::Crossing { shown, .. } => (1., shown),
            ExpandPhase::Swapping { .. } => (1., Shown::FULLY),
        }
    }
}

pub(super) struct Side {
    host: Option<SideHost>,
    leaving: Option<SideHost>,
    share: f32,
    slot: SideMode,
    width: f32,
    sync_pending: bool,
    expand: Option<Expand>,
    sheet_trap: crate::session::Focus,
    pub(super) panel_focus: crate::session::Focus,
}

impl Side {
    pub(super) fn new(cx: &mut ClientUi) -> Self {
        Self {
            sheet_trap: cx.focus_handle(),
            panel_focus: cx.focus_handle(),
            host: None,
            leaving: None,
            share: SIDE_SHARE,
            slot: SideMode::Slot,
            width: 0.,
            sync_pending: false,
            expand: None,
        }
    }
}

#[derive(Default)]
pub(super) struct SideFrame {
    pub(super) card: Option<Widget>,
    sheet: Option<Widget>,
    slide: f32,
    opacity: f32,
    scrim: Option<fuju::Color>,
    below_card: std::rc::Rc<std::cell::Cell<f32>>,
}

#[derive(Clone, Copy)]
struct Morphing {
    from: Option<(fuju::Rect, f32)>,
    growth: f32,
    held: Option<(fuju::Rect, f32)>,
    laid: Option<fuju::Rect>,
    surface: f32,
}

struct ExpandFrame {
    morph: Option<Morphing>,
    content: f32,
    presence: Option<f32>,
    fading: bool,
    crossing: bool,
    swap: Option<SideMode>,
}

impl Default for ExpandFrame {
    fn default() -> Self {
        Self {
            morph: None,
            content: 1.,
            presence: None,
            fading: false,
            crossing: false,
            swap: None,
        }
    }
}

pub(super) struct SideOf {
    lead: WeakModel<ChatView>,
    lead_session: String,
    mode: SideMode,
}

impl ChatView {
    fn new_side(
        workspace_store: Model<WorkspaceStore>,
        window_state: Model<crate::window_state::WindowState>,
        lead: WeakModel<ChatView>,
        lead_session: String,
        session_id: String,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let mut chat = Self::new(workspace_store, window_state, Some(session_id), window, cx);
        chat.timeline
            .update(cx, |timeline, _| timeline.set_lead(lead.clone()));
        chat.rail.update(cx, |rail, _| rail.set_lead(lead.clone()));
        chat.side_of = Some(SideOf {
            lead,
            lead_session,
            mode: SideMode::Slot,
        });
        chat
    }

    pub(super) fn is_side(&self) -> bool {
        self.side_of.is_some()
    }

    pub(super) fn show_agent_in_drawer(&mut self, agent: String, cx: &mut ModelCx<Self>) {
        let shown = self.drawer_subject().map(str::to_owned);
        self.workspace_store.update(cx, |store, cx| {
            if shown.as_ref() != Some(&agent) {
                store.close_right_panel_for(shown.as_deref(), cx);
            }
        });
        self.drawer_agent = Some(agent);
        cx.changed();
    }

    pub(super) fn close_drawer_agent(&mut self, cx: &mut ModelCx<Self>) {
        if let Some(agent) = self.drawer_agent.take() {
            self.workspace_store.update(cx, |store, cx| {
                store.close_right_panel_for(Some(&agent), cx)
            });
            cx.changed();
        }
    }

    pub(crate) fn side_session_id(&self) -> Option<&str> {
        self.side.host.as_ref().and_then(SideHost::session_id)
    }

    pub(super) fn side_chat(&self) -> Option<&Model<ChatView>> {
        let host = self.side.host.as_ref()?;
        Some(&host.thread.as_ref()?.chat)
    }

    pub(super) fn side_covers(&self, cx: &ClientUi) -> bool {
        self.side.host.is_some()
            && self.side.slot == SideMode::Overlay
            && !self.window_state.read(cx).compact
    }

    pub(super) fn side_targets(&self) -> impl Iterator<Item = &SideTarget> {
        [&self.side.host, &self.side.leaving]
            .into_iter()
            .flatten()
            .map(|host| &host.target)
    }

    pub(super) fn side_share(&self, cx: &ClientUi) -> Option<f32> {
        (self.side.host.is_some() && !self.window_state.read(cx).compact).then_some(self.side.share)
    }

    fn wanted_side(&self, cx: &ClientUi) -> Option<SideTarget> {
        if self.window_state.read(cx).compact {
            return None;
        }
        let lead = self.session_id.as_deref()?;
        let store = self.workspace_store.read(cx);
        store.side_target_for(lead).filter(|side| match side {
            SideTarget::Terminal(id) => store.offers_terminal(Some(lead), *id, cx),
            SideTarget::Thread(id) => self.side_of.is_none() && id != lead,
            SideTarget::Question(_) | SideTarget::NewQuestion => self.side_of.is_none(),
        })
    }

    fn side_in_sync(&self, cx: &ClientUi) -> bool {
        let hosted = self
            .side
            .host
            .as_ref()
            .map(|host| (host.lead.as_str(), &host.target));
        let wanted = self.wanted_side(cx);
        hosted == self.session_id.as_deref().zip(wanted.as_ref())
    }

    pub(super) fn request_side_sync(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if self.side.sync_pending || self.side_in_sync(cx) {
            return;
        }
        self.side.sync_pending = true;
        cx.defer_in(window, |this, window, cx| {
            this.side.sync_pending = false;
            this.sync_side(window, cx);
        });
    }

    fn sync_side(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if self.side_in_sync(cx) {
            return;
        }
        let wanted = self.wanted_side(cx);
        let store = self.workspace_store.clone();
        let orphans_keyboard = wanted.is_none()
            && matches!(&self.side.host, Some(host) if host.terminal.is_some())
            && self.side_has_keyboard(window, cx);
        if let Some(host) = self.side.host.take() {
            if let Some(session_id) = host.session_id()
                && self.drawer_agent.as_deref() == Some(session_id)
            {
                if self.window_state.read(cx).compact {
                    self.close_drawer_agent(cx);
                } else {
                    store.update(cx, |store, cx| {
                        store.close_right_panel_for(Some(session_id), cx)
                    });
                }
            }
            close_side_thread(&store, &host, cx);
            let stays = !self.window_state.read(cx).compact
                && Some(host.lead.as_str()) == self.session_id.as_deref();
            if stays {
                if let Some(earlier) = self.side.leaving.replace(host) {
                    release_side_host(&store, earlier, cx);
                }
            } else {
                release_side_host(&store, host, cx);
                self.side.expand = None;
            }
        }
        if let (Some(target), Some(lead)) = (wanted, self.session_id.clone()) {
            let host = match self.side.leaving.take() {
                Some(host) if host.target == target && host.lead == lead => Some(host),
                other => {
                    self.side.leaving = other;
                    None
                }
            };
            let mut host = host.unwrap_or_else(|| SideHost {
                thread: match &target {
                    SideTarget::Thread(id) => {
                        let (window_state, me) =
                            (self.window_state.clone(), cx.owner().downgrade());
                        let chat = cx.model(|cx| {
                            ChatView::new_side(
                                store.clone(),
                                window_state,
                                me,
                                lead.clone(),
                                id.clone(),
                                window,
                                cx,
                            )
                        });
                        store.update(cx, |store, _| store.lease_timeline(id));
                        Some(SideThread {
                            frame: chat.read(cx).frame(),
                            chat,
                            opened: false,
                        })
                    }
                    SideTarget::Question(_) | SideTarget::NewQuestion | SideTarget::Terminal(_) => {
                        None
                    }
                },
                terminal: match &target {
                    SideTarget::Terminal(id) => self.new_terminal_pane(*id, window, cx),
                    _ => None,
                },
                target: target.clone(),
                lead: lead.clone(),
                origin: None,
            });
            if let (SideTarget::Thread(id), Some(thread)) = (&target, &mut host.thread) {
                thread.opened = store.update(cx, |store, cx| {
                    let opens = !store.is_thread_open(id);
                    if opens {
                        store.open_thread(id, cx);
                    }
                    opens
                });
            }
            self.side.host = Some(host);
        }
        self.drop_unshown_side_draft();
        if orphans_keyboard {
            self.focus_composer(window, cx);
        }
        cx.changed();
    }

    fn drop_unshown_side_draft(&mut self) {
        let shown = [&self.side.host, &self.side.leaving]
            .into_iter()
            .flatten()
            .any(|host| host.target == SideTarget::NewQuestion);
        if !shown {
            self.side_questions.draft = None;
        }
    }

    pub(super) fn release_side(&mut self, cx: &mut ClientUi) {
        let store = self.workspace_store.clone();
        if let Some(host) = self.side.host.take() {
            close_side_thread(&store, &host, cx);
            release_side_host(&store, host, cx);
        }
        if let Some(host) = self.side.leaving.take() {
            release_side_host(&store, host, cx);
        }
    }

    pub(crate) fn side_origins(&self) -> &crate::motion::expand::Origins {
        &self.side_origins
    }

    fn resolve_origin(&self, origin: &str) -> Option<(fuju::Rect, f32)> {
        self.side_origins
            .resolve(origin)
            .or_else(|| self.timeline_origins.resolve(origin))
            .or_else(|| self.rail_origins.resolve(origin))
    }

    pub(crate) fn open_side(
        &mut self,
        id: String,
        origin: Option<SmolStr>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.open_side_target(SideTarget::Thread(id), origin, window, cx);
        self.focus_side(window, cx);
    }

    pub(super) fn open_side_target(
        &mut self,
        target: SideTarget,
        origin: Option<SmolStr>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let Some(lead) = self.session_id.clone() else {
            return;
        };
        let shown = self.side.host.is_some();
        self.workspace_store.update(cx, |store, cx| {
            store.set_side_target(&lead, Some(target), cx)
        });
        self.sync_side(window, cx);
        if let Some(host) = &mut self.side.host {
            host.origin = origin.clone();
        }
        if !shown && self.side.host.is_some() {
            let from = origin
                .as_ref()
                .filter(|_| !cx.reduce_motion())
                .and_then(|origin| self.resolve_origin(origin));
            let now = cx.clock().now();
            match (origin, from) {
                (Some(origin), Some(from)) => {
                    let (grown, shown) = self
                        .side
                        .expand
                        .as_ref()
                        .filter(|expand| expand.origin.as_ref() == Some(&origin))
                        .map_or((0., Shown::NOT), |expand| expand.at(now));
                    self.side.expand = Some(Expand {
                        origin: Some(origin),
                        from: Some(from),
                        held: None,
                        laid: None,
                        phase: ExpandPhase::Open {
                            at: now,
                            grown,
                            shown,
                        },
                    });
                }
                _ => self.side.expand = None,
            }
        }
    }

    pub(crate) fn focus_side(&self, window: &mut Surface, cx: &mut ClientUi) {
        let Some(host) = &self.side.host else {
            return;
        };
        if let Some(pane) = &host.terminal {
            self.focus_terminal_window(pane, window, cx);
            return;
        }
        match (&host.thread, &self.side_questions.draft) {
            (Some(thread), _) => {
                let focus = thread.chat.read(cx).focus_handle.clone();
                focus.focus(window, cx);
            }
            (None, Some(draft)) if host.target == SideTarget::NewQuestion => {
                draft.input.update(cx, |input, cx| input.focus(window, cx));
            }
            (None, _) => self.side.panel_focus.focus(window, cx),
        }
    }

    fn side_has_keyboard(&self, window: &Surface, cx: &ClientUi) -> bool {
        self.side
            .host
            .as_ref()
            .is_some_and(|host| match &host.thread {
                Some(thread) => thread
                    .chat
                    .read(cx)
                    .focus_handle
                    .contains_focused(window, cx),
                None => self.side.panel_focus.contains_focused(window, cx),
            })
    }

    pub(super) fn close_side(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(lead) = self.session_id.clone() else {
            return;
        };
        let had_keyboard = self.side_has_keyboard(window, cx);
        self.workspace_store
            .update(cx, |store, cx| store.set_side_target(&lead, None, cx));
        self.sync_side(window, cx);
        let origin = self
            .side
            .leaving
            .as_ref()
            .and_then(|host| host.origin.clone())
            .filter(|_| !cx.reduce_motion());
        let now = cx.clock().now();
        let was = self.side.expand.take();
        let crossing = was
            .as_ref()
            .is_some_and(|expand| expand.origin.is_none() && !cx.reduce_motion());
        let drawn = self.side_origins.resolve(SURFACE);
        let laid = was.as_ref().and_then(|was| was.laid);
        let (from, grown, shown, held) = match was {
            Some(was) if was.origin.is_some() && was.origin == origin => {
                let (grown, shown) = was.at(now);
                (was.from, grown, shown, None)
            }
            Some(was) => (None, 1., was.at(now).1, drawn),
            None => (None, 1., Shown::FULLY, None),
        };
        self.side.expand = (origin.is_some() || crossing).then_some(Expand {
            origin,
            from,
            held,
            laid,
            phase: ExpandPhase::Closing {
                at: now,
                grown,
                shown,
                drawn: false,
            },
        });
        if had_keyboard {
            self.focus_composer(window, cx);
        }
    }

    pub(super) fn render_side(
        &mut self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> SideFrame {
        let compact = self.window_state.read(cx).compact;
        let mode = if self.body.side() {
            SideMode::Slot
        } else {
            SideMode::Overlay
        };
        let open = self.side.host.is_some() && !compact;
        if compact {
            self.side.expand = None;
        }
        if open {
            self.cross_to(mode, cx);
        }
        if self.body.side() {
            self.side.width = self.body.side_width();
        }
        let presence = self.body.side_presence();
        let expand = self.step_expand(window, cx);
        if open {
            self.side.slot = match self.side.expand {
                Some(Expand {
                    phase: ExpandPhase::Crossing { leaves, .. },
                    ..
                }) => leaves,
                _ => mode,
            };
        }
        let slot = self.side.slot;
        let over = self.motion.appear_with(
            "side-overlay",
            open && slot == SideMode::Overlay,
            SLIDE,
            window,
            cx,
        );
        let swap = self.side.host.as_ref().map_or(1., |host| {
            self.motion
                .entered("side-swap", host.target.clone(), window, cx)
        });
        let settled = match self.side.host {
            Some(_) => swap >= 1.,
            None => presence <= 0. && over <= 0. && self.side.expand.is_none(),
        };
        if (settled || compact)
            && let Some(left) = self.side.leaving.take()
        {
            let store = self.workspace_store.clone();
            cx.defer(move |_, cx| release_side_host(&store, left, cx));
            self.drop_unshown_side_draft();
        }

        if let Some(thread) = self
            .side
            .host
            .as_ref()
            .and_then(|host| host.thread.as_ref())
        {
            thread.chat.update(cx, |chat, _| {
                if let Some(of) = &mut chat.side_of {
                    of.mode = slot;
                }
            });
        }
        let mut live = Some(
            block()
                .fill()
                .opacity(expand.content)
                .child(self.render_side_surface(swap, window, cx))
                .widget(),
        );
        let empty = || block().fill().widget();
        let morph = expand.morph;
        let fade = expand.swap.map(|_| expand.presence.unwrap_or(1.));
        let ghost = |place: SideMode| expand.swap == Some(place);
        let card = if slot == SideMode::Slot && (presence > 0. || expand.presence.is_some()) {
            let presence = expand.presence.unwrap_or(presence);
            let content = live.take().unwrap_or_else(empty);
            Some(self.render_side_card(content, presence, fade, morph, true, cx))
        } else if ghost(SideMode::Slot) {
            let gone = fade.map(|fade| 1. - fade);
            Some(self.render_side_card(empty(), 1., gone, None, false, cx))
        } else {
            None
        };
        let in_sheet = slot == SideMode::Overlay && (over > 0. || open || morph.is_some());
        let (sheet, slide, opacity, dim) = if in_sheet {
            let content = live.take().unwrap_or_else(empty);
            let (slide, opacity, dim) = match (fade, morph) {
                (Some(fade), _) => (1., fade, fade),
                (None, Some(_)) if expand.fading => {
                    let presence = expand.presence.unwrap_or(1.);
                    (presence, 1., presence)
                }
                (None, Some(morph)) => (1., 1., morph.growth),
                (None, None) => (over, if open { over } else { 1. }, over),
            };
            let sheet = self.render_side_sheet(content, morph, true, cx);
            (Some(sheet), slide, opacity, dim)
        } else if ghost(SideMode::Overlay) {
            let gone = fade.map_or(0., |fade| 1. - fade);
            let sheet = self.render_side_sheet(empty(), None, false, cx);
            (Some(sheet), 1., gone, gone)
        } else {
            let dim = match morph {
                Some(morph) if expand.crossing => 1. - morph.growth,
                _ => 0.,
            };
            (None, 1., 1., dim)
        };
        let scrim =
            (sheet.is_some() || dim > 0.).then(|| crate::material::scrim(SHEET_SCRIM * dim, cx));
        SideFrame {
            card,
            sheet,
            slide,
            opacity,
            scrim,
            below_card: self.composer_below_card.clone(),
        }
    }

    fn cross_to(&mut self, mode: SideMode, cx: &ClientUi) {
        let leaves = self.side.slot;
        let crossing = self
            .side
            .expand
            .as_ref()
            .is_some_and(|expand| matches!(expand.phase, ExpandPhase::Crossing { .. }));
        if leaves == mode || crossing {
            return;
        }
        let Some(drawn) = self.side_origins.resolve(SURFACE) else {
            return;
        };
        let now = cx.clock().now();
        let was = self.side.expand.take();
        let shown = was.as_ref().map_or(Shown::FULLY, |was| was.at(now).1);
        self.side.expand = Some(Expand {
            origin: None,
            from: None,
            held: was.is_some().then_some(drawn),
            laid: was.and_then(|was| was.laid),
            phase: if cx.reduce_motion() {
                ExpandPhase::Swapping { at: now, leaves }
            } else {
                ExpandPhase::Crossing {
                    at: now,
                    shown,
                    leaves,
                }
            },
        });
    }

    fn step_expand(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> ExpandFrame {
        let now = cx.clock().now();
        let Some(expand) = &mut self.side.expand else {
            return ExpandFrame::default();
        };
        let on_screen = expand.origin.as_ref().and_then(|origin| {
            self.side_origins
                .resolve(origin)
                .or_else(|| self.timeline_origins.resolve(origin))
                .or_else(|| self.rail_origins.resolve(origin))
        });
        if let Some(from) = on_screen {
            expand.from = Some(from);
        }
        if let ExpandPhase::Crossing { at, shown, .. } = expand.phase
            && now > at
        {
            expand.from = expand
                .held
                .take()
                .or_else(|| self.side_origins.resolve(SURFACE));
            expand.laid = self.side_origins.resolve(HELD).map(|(laid, _)| laid);
            expand.phase = ExpandPhase::Open {
                at: now,
                grown: 0.,
                shown,
            };
        }
        if let ExpandPhase::Closing { drawn, .. } = &mut expand.phase
            && !*drawn
        {
            *drawn = true;
        } else if let ExpandPhase::Closing { grown, .. } = expand.phase
            && on_screen.is_none()
        {
            let shown = expand.at(now).1;
            if grown < 1. || expand.from.is_some() {
                expand.held = self.side_origins.resolve(SURFACE);
            }
            expand.phase = ExpandPhase::Leaving { at: now, shown };
        }
        let (growth, shown) = expand.at(now);
        let crossing = expand.origin.is_none();
        let left = expand.left(now);
        if crossing && matches!(expand.phase, ExpandPhase::Open { .. }) && 1. - left >= CROSS_SWAP {
            expand.laid = None;
        }
        let moving = |from, growth, held| Morphing {
            from,
            growth,
            held,
            laid: expand.laid,
            surface: shown.surface,
        };
        let (frame, done) = match expand.phase {
            ExpandPhase::Open { .. } => (
                ExpandFrame {
                    morph: Some(moving(expand.from, growth, None)),
                    content: shown.content,
                    presence: Some(1.),
                    crossing,
                    ..ExpandFrame::default()
                },
                left < EXPAND_REST || (crossing && expand.from.is_none()),
            ),
            ExpandPhase::Leaving { at, .. } => {
                let gone =
                    crate::motion::Curve::new(STEP).progress(now.saturating_duration_since(at));
                (
                    ExpandFrame {
                        morph: Some(moving(None, 1., expand.held)),
                        content: shown.content,
                        presence: Some(1. - gone),
                        fading: true,
                        ..ExpandFrame::default()
                    },
                    gone >= 1.,
                )
            }
            ExpandPhase::Closing { .. } => (
                ExpandFrame {
                    morph: Some(moving(expand.from, growth, expand.held)),
                    content: shown.content,
                    presence: Some(1.),
                    ..ExpandFrame::default()
                },
                left < EXPAND_REST,
            ),
            ExpandPhase::Crossing { .. } => (
                ExpandFrame {
                    morph: Some(moving(None, 1., expand.held)),
                    content: shown.content,
                    presence: Some(1.),
                    crossing,
                    ..ExpandFrame::default()
                },
                false,
            ),
            ExpandPhase::Swapping { at, leaves } => {
                let shown =
                    crate::motion::Curve::new(STEP).progress(now.saturating_duration_since(at));
                (
                    ExpandFrame {
                        presence: Some(shown),
                        swap: Some(leaves),
                        ..ExpandFrame::default()
                    },
                    shown >= 1.,
                )
            }
        };
        if done {
            let closed = matches!(
                expand.phase,
                ExpandPhase::Closing { .. } | ExpandPhase::Leaving { .. }
            );
            self.side.expand = None;
            return if closed {
                ExpandFrame {
                    presence: Some(0.),
                    ..ExpandFrame::default()
                }
            } else {
                ExpandFrame::default()
            };
        }
        window.request_animation_frame();
        frame
    }

    fn side_surface(
        &self,
        content: Widget,
        morph: Option<Morphing>,
        live: bool,
        cx: &ModelCx<Self>,
    ) -> crate::motion::expand::Morph {
        let lead = cx.owner();
        let surface = crate::material::card_raised(cx)
            .intercept_pointer()
            .on_drop(move |item: &crate::store::ThreadKey, window, cx| {
                crate::shell::drop_on_pane_of(&lead, item, window, cx)
            })
            .pad(0.0)
            .gap(0.0);
        let surface = crate::motion::expand::Morph::new(
            surface,
            crate::material::radius_card(cx),
            1.,
            content,
        )
        .from(
            morph.and_then(|morph| morph.from),
            morph.map_or(1., |morph| morph.growth),
        )
        .held(morph.and_then(|morph| morph.held))
        .laid(morph.and_then(|morph| morph.laid))
        .surface(morph.map_or(1., |morph| morph.surface));
        if live {
            surface.mark(&self.side_origins, SURFACE, HELD)
        } else {
            surface
        }
    }

    fn render_side_card(
        &self,
        content: Widget,
        presence: f32,
        fade: Option<f32>,
        morph: Option<Morphing>,
        live: bool,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let shown = self.body.side();
        let edge = (shown && morph.is_none() && live).then(|| {
            let motion = self.motion.clone();
            let reset = cx.weak();
            let resize = cx.weak();
            drag_band(
                "chat-side-edge",
                crate::scene::Axis::Horizontal,
                move |_, _, cx| {
                    let _ = reset.update(cx, |this, cx| {
                        if this.side.share != SIDE_SHARE {
                            this.side.share = SIDE_SHARE;
                            cx.changed();
                        }
                    });
                },
                move |delta, _, cx| {
                    let _ = resize.update(cx, |this, cx| {
                        let share = this.body.side_share_at(this.side.width - delta);
                        if this.side.share != share {
                            this.side.share = share;
                            cx.changed();
                        }
                    });
                },
            )
            .absolute()
            .top(0.)
            .bottom(0.)
            .left(-CHAT_SIDE_GRIP / 2.)
            .width(CHAT_SIDE_GRIP)
            .center()
            .prepare(move |b, w, cx| {
                let activity: std::rc::Rc<std::cell::Cell<GripStatus>> = w.remember("activity");
                b.child(side_grip(&motion, activity.get(), w, cx))
            })
            .on_wheel(cx.handler(|this, event: &crate::scene::Wheel, _, cx| {
                this.list_state.scroll_by(event.delta.y);
                this.timeline.update(cx, |_, cx| cx.changed());
            }))
        });
        let card = self.side_surface(content, morph, live, cx);
        kids!(super::rail::slot(self.side.width, fade.map_or(presence, |_| 1.))
            .when_some(fade, |slot, fade| slot.opacity(fade))
, card, ..edge, if !shown => crate::motion::shield())
        .widget()
    }

    fn render_side_sheet(
        &self,
        content: Widget,
        morph: Option<Morphing>,
        live: bool,
        cx: &ModelCx<Self>,
    ) -> Widget {
        let sheet = block()
            .absolute()
            .top(0.0)
            .left(SHEET_INSET)
            .right(SHEET_INSET)
            .bottom(0.0)
            .child(self.side_surface(content, morph, live, cx));
        if live {
            sheet
                .id("side-sheet")
                .tab_scope(&self.side.sheet_trap)
                .widget()
        } else {
            sheet.widget()
        }
    }

    pub(super) fn cover_with_side(&self, main: Widget, side: SideFrame) -> Widget {
        let SideFrame {
            sheet,
            slide,
            opacity,
            scrim,
            below_card,
            ..
        } = side;
        block()
            .fill()
            .clip()
            .child(block().fill_abs().child(main))
            .when_some(scrim, |body, scrim| {
                body.child(block().fill_abs().background(scrim).intercept_pointer())
            })
            .when_some(sheet, |body, sheet| {
                body.child(
                    block()
                        .absolute()
                        .top(0.0)
                        .bottom(0.0)
                        .left(fraction(1. - slide))
                        .right(fraction(slide - 1.))
                        .opacity(opacity)
                        .child(super::rail::Slots {
                            below_card,
                            slots: vec![sheet],
                        }),
                )
            })
            .child_if(slide > 0. && slide < 1., || {
                block().fill_abs().intercept_pointer()
            })
            .widget()
    }

    fn render_side_surface(
        &self,
        swap: f32,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> impl IntoWidget {
        let current = self.side.host.as_ref().or(self.side.leaving.as_ref());
        let under = self
            .side
            .host
            .as_ref()
            .and(self.side.leaving.as_ref())
            .filter(|_| swap < 1.);
        let mut content = |host: &SideHost| match (&host.thread, &host.target, &host.terminal) {
            (Some(thread), ..) => thread.frame.clone().widget(),
            (None, SideTarget::Terminal(id), Some(pane)) => {
                self.render_terminal_window(*id, pane, window, cx)
            }
            (None, target, _) => self.render_side_question_panel(target, window, cx),
        };
        let (under, current) = (under.map(&mut content), current.map(&mut content));
        let crossing = under.is_some();
        kids!(
            block().fill().shortcuts(SIDE_CONTEXT).on_action(cx.handler(
                |this, _: &CloseSide, window, cx| {
                    let hosted = this.side.host.as_ref();
                    let inner = hosted
                        .and_then(|host| host.thread.as_ref())
                        .map(|thread| thread.chat.clone())
                        .filter(|chat| chat.read(cx).side.host.is_some());
                    match inner {
                        Some(chat) => chat.update(cx, |chat, cx| chat.close_side(window, cx)),
                        None => this.close_side(window, cx),
                    }
                }
            )),
            ..under.map(|under| block().fill_abs().child(under)),
            ..current.map(|current| {
                block()
                    .fill_abs()
                    .when(crossing, |layer| layer.opacity(swap))
                    .child(current)
            })
        )
    }

    pub(super) fn render_side_header(
        &self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let of = self.side_of.as_ref()?;
        let session = self.session_id.clone()?;
        let (heading, title, up, up_title) = {
            let store = self.workspace_store.read(cx);
            let parent = store
                .thread_meta(&session)
                .and_then(|meta| meta.parent_session_id.clone())
                .unwrap_or_else(|| of.lead_session.clone());
            let agents = crate::agents_panel::Agents::of(store, &parent, cx);
            (
                agents.heading(&session),
                agents.title(store, &session),
                (parent != of.lead_session).then(|| parent.clone()),
                store
                    .thread_meta(&parent)
                    .map(|meta| meta.title.clone())
                    .filter(|title| !title.trim().is_empty()),
            )
        };
        let state = heading.as_ref().map(|heading| heading.state);
        let key = heading.map_or_else(|| session.clone(), |heading| heading.key);

        let close = clone_move!(lead = of.lead => move |_: &crate::scene::Activation, window: &mut Surface, cx: &mut ClientUi| {
            let _ = lead.update(cx, |lead, cx| lead.close_side(window, cx));
        });
        let go_back = clone_move!(lead = of.lead, up, close => move |event: &crate::scene::Activation, window: &mut Surface, cx: &mut ClientUi| match &up {
            Some(up) => {
                let _ =
                    lead.update(cx, |lead, cx| lead.open_side(up.clone(), None, window, cx));
            }
            None => close(event, window, cx),
        });
        let on_sheet = of.mode == SideMode::Overlay;
        let nested = up.is_some();
        let back = self
            .motion
            .shown("side-back", (on_sheet || nested).then_some(()), window, cx)
            .map(|shown| {
                let name: SmolStr = match &up_title {
                    Some(title) => tr!("agents.back_to_parent", title = title.as_str()),
                    None => tr!("settings.back"),
                }
                .into_owned()
                .into();
                let label = up_title.clone().map(|title| {
                    block()
                        .dbg("side-back-title")
                        .clip_min()
                        .child(fade_text(title))
                });
                shown.fold_across(
                    block().min_width(0.0).child(
                        Button::new("side-back")
                            .motion(&self.motion)
                            .dbg("side-back")
                            .ghost_xs()
                            .icon(IconName::ArrowLeft)
                            .max_width(BACK_WIDEST)
                            .children(label)
                            .aria_label(name.clone())
                            .tooltip(name)
                            .on_activate(go_back),
                    ),
                )
            });
        let badge = self
            .motion
            .shown("side-badge", on_sheet.then_some(()), window, cx)
            .map(|shown| {
                shown.fold_across(
                    crate::material::chip(tr_s!("agents.side_badge"), cx).dbg("chat-side-badge"),
                )
            });
        let close = self
            .motion
            .shown(
                "side-close",
                (!on_sheet || nested).then_some(()),
                window,
                cx,
            )
            .map(|shown| {
                let name: SmolStr = tr!("agents.close_side").into();
                shown.fold_across(
                    Button::new("side-close")
                        .motion(&self.motion)
                        .dbg("side-close")
                        .ghost_xs()
                        .icon_aria_tip(IconName::Close, name)
                        .on_activate(close),
                )
            });
        Some(
            kids!(
                crate::material::bar("chat-side-header", crate::material::Bar::Toolbar, false, cx)
                    .dbg("chat-side-header")
                    .items_center(),
                ..back,
                ..badge,
                block().fixed().child(crate::agents_panel::status_mark(
                    crate::motion::Clock::Element,
                    &key,
                    state,
                    window,
                    cx,
                )),
                block()
                    .dbg("chat-side-title")
                    .grow_clip()
                    .text_body(false, cx)
                    .child(fade_text(title)),
                ..close
            )
            .widget(),
        )
    }
}

fn side_grip(
    motion: &Owned,
    handle: GripStatus,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> impl IntoWidget {
    let muted = cx.theme().muted_foreground;
    let fill = muted.opacity(if handle.held() {
        0.6
    } else if handle.active() {
        0.3
    } else {
        0.
    });
    let fill = motion.transition_with(
        "side-grip",
        Colour(fill),
        crate::material::HOVER,
        window,
        cx,
    );
    block()
        .fixed()
        .fill_height()
        .width(GRIP_WIDTH)
        .pointer_events(fuju::PointerEvents::None)
        .horizontal()
        .items_center()
        .child(
            block()
                .fill_width()
                .height(GRIP_LENGTH)
                .pill()
                .background(fill.0),
        )
}

fn close_side_thread(store: &Model<WorkspaceStore>, host: &SideHost, cx: &mut ClientUi) {
    let (Some(session_id), Some(thread)) = (host.session_id(), &host.thread) else {
        return;
    };
    if thread.opened
        && store.read(cx).is_thread_open(session_id)
        && !crate::shell::shown_in_pane(&store.read(cx).thread_key(session_id), cx)
    {
        store.update(cx, |store, cx| store.close_thread(session_id, cx));
    }
}

fn release_side_host(store: &Model<WorkspaceStore>, host: SideHost, cx: &mut ClientUi) {
    if let Some(session_id) = host.session_id() {
        store.update(cx, |store, cx| store.release_timeline(session_id, cx));
    }
}
