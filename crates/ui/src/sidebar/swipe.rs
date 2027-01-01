use crate::motion::Instant;
use std::collections::{HashSet, VecDeque};

use std::time::Duration;

use super::arrange::DragAction;
use super::*;
use crate::edge_back::{EDGE_WIDTH, SETTLE};
use crate::motion::owned::SpringState;
use fuju::{Point, Rect, Touch};

const SPEED_WINDOW: Duration = Duration::from_millis(40);
const STOPPED: Duration = Duration::from_millis(40);
const SHORTEST_SPAN: Duration = Duration::from_millis(4);
const PROJECTION: f32 = 0.12;
const SHORTEST_FLICK: f32 = 32.;
const RETURNING: f32 = 100.;
const BAND_STIFFNESS: f32 = 0.55;
const WRONG_WAY: f32 = 72.;
const BOUNCE: f32 = 8.;
const LANDED: f32 = 8.;
const AT_REST: f32 = 0.5;
const FLIGHT_STEP: Duration = Duration::from_millis(4);

fn action_width(width: f32) -> f32 {
    width / 3.
}

fn rubber(distance: f32, extent: f32) -> f32 {
    let extent = extent.max(1.);
    extent * (1. - 1. / (distance / extent * BAND_STIFFNESS + 1.))
}

fn unrubber(shown: f32, extent: f32) -> f32 {
    let extent = extent.max(1.);
    let shown = shown.min(extent * 0.99);
    extent / BAND_STIFFNESS * (shown / (extent - shown))
}

fn banded(travel: f32, reach: f32, width: f32) -> f32 {
    if travel < 0. {
        -rubber(-travel, WRONG_WAY)
    } else if travel <= reach {
        travel
    } else {
        reach + rubber(travel - reach, width - reach)
    }
}

fn commits(offset: f32, speed: f32, width: f32) -> bool {
    speed > -RETURNING
        && offset >= SHORTEST_FLICK
        && offset + (speed.max(0.) * PROJECTION) >= action_width(width)
}

#[derive(Default)]
struct FingerSpeed {
    samples: VecDeque<(Instant, f32)>,
}

impl FingerSpeed {
    fn push(&mut self, at: Instant, travel: f32) {
        self.samples.push_back((at, travel));
        while self
            .samples
            .front()
            .is_some_and(|(first, _)| at.saturating_duration_since(*first) > SPEED_WINDOW)
        {
            self.samples.pop_front();
        }
    }

    fn at(&self, now: Instant) -> f32 {
        let Some(&(last, travel)) = self.samples.back() else {
            return 0.;
        };
        if now.saturating_duration_since(last) > STOPPED {
            return 0.;
        }
        let (mut first, mut from) = (last, travel);
        for &(at, travelled) in self.samples.iter().rev().skip(1) {
            if first.saturating_duration_since(at) > STOPPED {
                break;
            }
            (first, from) = (at, travelled);
        }
        let span = last.saturating_duration_since(first);
        if span < SHORTEST_SPAN {
            return 0.;
        }
        f32::from(travel - from) / span.as_secs_f32()
    }
}

struct Drag {
    start: f32,
    reach: f32,
    moved: f32,
    speed: FingerSpeed,
    felt: bool,
}

impl Drag {
    fn from(offset: f32, width: f32) -> Self {
        Self {
            start: if offset < 0. {
                -unrubber(-offset, WRONG_WAY)
            } else {
                offset
            },
            reach: action_width(width).max(offset).min(width),
            moved: 0.,
            speed: FingerSpeed::default(),
            felt: false,
        }
    }

    fn offset(&self, width: f32) -> f32 {
        banded(self.start + self.moved, self.reach, width).min(width)
    }

    fn give(&self, width: f32) -> f32 {
        let travel = self.start + self.moved;
        (banded(travel + 1., self.reach, width) - banded(travel, self.reach, width)) / 1.
    }
}

#[derive(Clone, Copy)]
pub(super) struct Flight {
    from: SpringState,
    target: f32,
    at: Instant,
    width: f32,
}

impl Flight {
    fn new(from: SpringState, target: f32, width: f32, at: Instant, cx: &ClientUi) -> Self {
        let from = if cx.reduce_motion() {
            SpringState {
                position: target,
                velocity: 0.,
            }
        } else {
            from
        };
        Self {
            from,
            target,
            at,
            width,
        }
    }

    fn resting(offset: f32, width: f32, at: Instant) -> Self {
        let position = f32::from(offset);
        Self {
            from: SpringState {
                position,
                velocity: 0.,
            },
            target: position,
            at,
            width,
        }
    }

    fn state(&self, now: Instant) -> SpringState {
        let elapsed = now.saturating_duration_since(self.at).as_secs_f32();
        self.from.advance(self.target, SETTLE, elapsed)
    }

    fn offset(&self, now: Instant) -> f32 {
        let position = self.state(now).position;
        if position < 0. && self.from.position >= 0. {
            -rubber(-position, BOUNCE)
        } else {
            position
        }
    }

    fn at_rest(&self, now: Instant) -> bool {
        self.state(now).settled(self.target, AT_REST)
    }

    fn lands_after(&self) -> Duration {
        (0..128u32)
            .map(|step| FLIGHT_STEP * step)
            .find(|elapsed| {
                let state = self
                    .from
                    .advance(self.target, SETTLE, elapsed.as_secs_f32());
                state.position >= self.target - LANDED
            })
            .unwrap_or(FLIGHT_STEP * 128)
    }
}

enum Motion {
    Dragged(Drag),
    Home(Flight),
    Off { flight: Flight, sent: bool },
}

pub(super) struct RowSwipe {
    thread: ThreadKey,
    width: f32,
    action: Option<DragAction>,
    finger: Option<Point>,
    motion: Motion,
}

impl RowSwipe {
    fn state(&self, now: Instant) -> SpringState {
        match &self.motion {
            Motion::Dragged(drag) => SpringState {
                position: f32::from(drag.offset(self.width)),
                velocity: drag.speed.at(now) * drag.give(self.width),
            },
            Motion::Home(flight) | Motion::Off { flight, .. } => flight.state(now),
        }
    }

    fn offset(&self, now: Instant) -> f32 {
        match &self.motion {
            Motion::Dragged(drag) => drag.offset(self.width),
            Motion::Home(flight) | Motion::Off { flight, .. } => flight.offset(now),
        }
    }

    fn flight(&self, now: Instant) -> Flight {
        match &self.motion {
            Motion::Dragged(drag) => Flight::resting(drag.offset(self.width), self.width, now),
            Motion::Home(flight) | Motion::Off { flight, .. } => *flight,
        }
    }

    fn at_rest(&self, now: Instant) -> bool {
        matches!(&self.motion, Motion::Home(flight) if flight.at_rest(now))
    }

    fn sent(&self) -> bool {
        matches!(self.motion, Motion::Off { sent: true, .. })
    }

    fn unsettles(&self) -> bool {
        self.action == Some(DragAction::Unsettle)
    }

    fn send_home(&mut self, now: Instant, cx: &ClientUi) {
        self.motion = Motion::Home(Flight::new(self.state(now), 0., self.width, now, cx));
    }

    fn take(&mut self, finger: Point, now: Instant) {
        let offset = self.offset(now);
        self.finger = Some(finger);
        let mut drag = Drag::from(offset, self.width);
        drag.felt = self.action.is_some() && drag.offset(self.width) >= action_width(self.width);
        self.motion = Motion::Dragged(drag);
    }

    fn follow(&mut self, moved: f32, sampled: bool, now: Instant) {
        let Motion::Dragged(drag) = &mut self.motion else {
            return;
        };
        drag.moved = moved;
        if sampled {
            drag.speed.push(now, moved);
        }
        self.feel();
    }

    fn shows(&mut self, action: Option<DragAction>, now: Instant, cx: &ClientUi) {
        let was = std::mem::replace(&mut self.action, action);
        match self.motion {
            Motion::Off { sent: false, .. } if was != action => self.send_home(now, cx),
            Motion::Dragged(_) => self.feel(),
            _ => {}
        }
    }

    fn feel(&mut self) {
        let (width, acts) = (self.width, self.action.is_some());
        let Motion::Dragged(drag) = &mut self.motion else {
            return;
        };
        let past = drag.offset(width) >= action_width(width);
        if past && acts && !drag.felt {
            crate::haptics::threshold();
            drag.felt = true;
        } else if !past && drag.felt {
            if acts {
                crate::haptics::threshold();
            }
            drag.felt = false;
        }
    }
}

#[derive(Default)]
pub(super) struct RowSwipes {
    rows: Vec<RowSwipe>,
    pending: Option<Point>,
}

impl RowSwipes {
    fn row(&mut self, thread: &ThreadKey) -> Option<&mut RowSwipe> {
        self.rows.iter_mut().find(|swipe| swipe.thread == *thread)
    }

    fn drop_lost_fingers(&mut self, now: Instant, cx: &ClientUi) {
        for swipe in &mut self.rows {
            if swipe.finger.take().is_some() && matches!(swipe.motion, Motion::Dragged(_)) {
                swipe.send_home(now, cx);
            }
        }
    }

    pub(super) fn flight_of(&self, row: Option<&CompactListRow>, cx: &ClientUi) -> Option<Flight> {
        let Some(CompactListRow::Thread(row)) = row else {
            return None;
        };
        let now = cx.clock().now();
        self.rows
            .iter()
            .find(|swipe| swipe.thread == row.state.thread)
            .map(|swipe| swipe.flight(now))
    }
}

#[derive(Clone)]
struct SwipeRow {
    thread: ThreadKey,
    action: Option<DragAction>,
    can_swipe: bool,
    bounds: Rect,
}

fn can_swipe(row: &CompactThreadRow, renaming: Option<&ThreadKey>, view_only: bool) -> bool {
    !view_only && renaming != Some(&row.state.thread)
}

fn action(row: &CompactThreadRow) -> Option<DragAction> {
    if row.state.draft {
        None
    } else if row.meta.is_settled() {
        Some(DragAction::Unsettle)
    } else if row.state.settle_blocked {
        None
    } else {
        Some(DragAction::Settle)
    }
}

#[derive(Clone, PartialEq)]
enum Uncovered {
    Action(DragAction),
    Busy(SmolStr, row::StatusKind),
}

impl Uncovered {
    fn of(row: &CompactThreadRow) -> Self {
        action(row).map_or_else(
            || {
                let state = &row.state;
                let scheduled_only = (state.wakes.scheduled_at.is_some()
                    || state.wakes.harness > 0)
                    && !(state.waiting() || row.working || state.background != (0, 0));
                let status = if scheduled_only {
                    row::RowStatus {
                        kind: row::StatusKind::Waiting,
                        name: None,
                    }
                } else {
                    row::RowStatus::busy(state)
                };
                Self::Busy(status.verb().into(), status.kind)
            },
            Self::Action,
        )
    }

    fn label(&self) -> SmolStr {
        match self {
            Self::Action(action) => action.label().into(),
            Self::Busy(label, _) => label.clone(),
        }
    }

    fn icon(&self) -> Option<IconName> {
        match self {
            Self::Action(action) => Some(action.icon()),
            Self::Busy(..) => None,
        }
    }

    fn colors(&self, cx: &ClientUi) -> (fuju::Color, fuju::Color) {
        match self {
            Self::Action(DragAction::Settle) => {
                (cx.theme().success_subtle, cx.theme().success_foreground)
            }
            Self::Action(_) => (cx.theme().primary.opacity(0.12), cx.theme().primary),
            Self::Busy(_, kind) => match kind.tone() {
                Some(tone) => (tone.subtle(cx), tone.foreground(cx)),
                None => (kind.color(cx).opacity(0.12), kind.color(cx)),
            },
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn swiped_surface(
    container: crate::scene::Block,
    id: &str,
    uncovered: Uncovered,
    offset: f32,
    width: f32,
    content: crate::scene::Widget,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> crate::scene::Widget {
    let reveal = (offset / action_width(width).max(1.)).clamp(0., 1.);
    let scale = 0.6 + 0.4 * reveal;
    let under = (offset > 0.).then(|| {
        let key = ss!("row-swipe-{id}");
        let fill = crate::motion::step((key.clone(), "fill"), uncovered.colors(cx).0, window, cx);
        let id = id.to_owned();
        let shown = crate::motion::cross_fade_part(
            (crate::scene::ViewKey::from(key), "uncovered"),
            uncovered,
            window,
            cx,
            move |uncovered, _, cx| {
                let label = uncovered.label();
                hstack()
                    .test_id(|| format!("row-swipe-shows-{label}-{id}"))
                    .items_center()
                    .gap_xs(cx)
                    .ink(uncovered.colors(cx).1)
                    .when_some(uncovered.icon(), |part, icon| {
                        part.child(Icon::new(icon).transform(fuju::Affine::scale(scale, scale)))
                    })
                    .child(fade_text(label))
                    .widget()
            },
        );
        hstack()
            .fill_abs()
            .justify_end()
            .items_center()
            .pad_x(COMPACT_PAGE_INSET)
            .background(fill)
            .text_body(true, cx)
            .child(block().opacity(reveal).child(shown))
    });
    container
        .children(under)
        .child(
            block()
                .left(-offset)
                .background(crate::material::content_surface(cx))
                .child(content),
        )
        .widget()
}

impl SessionsSidebar {
    pub(super) fn swipeable_row(
        &mut self,
        row: &CompactThreadRow,
        content: crate::scene::Widget,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        let thread = row.state.thread.clone();
        let uncovered = Uncovered::of(row);
        let action = action(row);
        let renaming = self.renaming.as_ref().map(|rename| &rename.thread);
        let view_only = self
            .store_of(&thread.host)
            .is_some_and(|store| store.read(cx).view_only());
        let can_swipe = can_swipe(row, renaming, view_only);
        let now = cx.clock().now();
        let swipe = self.row_swipes.row(&thread);
        let (offset, width) = swipe
            .as_ref()
            .map_or((0., 0.), |swipe| (swipe.offset(now), swipe.width));
        if swipe
            .is_some_and(|swipe| !matches!(swipe.motion, Motion::Dragged(_)) && !swipe.at_rest(now))
        {
            window.request_animation_frame();
        }
        let sidebar = cx.owner().downgrade();
        let surface_id = row.state.name.clone();
        swiped_surface(
            block()
                .fill_width()
                .clip()
                .on_input(true, move |event, info, window, cx| {
                    if let fuju::Event::Pan {
                        phase,
                        origin,
                        travel,
                    } = *event
                    {
                        let row = SwipeRow {
                            thread: thread.clone(),
                            action,
                            can_swipe,
                            bounds: info.bounds,
                        };
                        let _ = sidebar.update(cx, |this, cx| {
                            this.on_row_pan(&row, phase, origin, travel, window, cx)
                        });
                    }
                }),
            &surface_id,
            uncovered,
            offset,
            width,
            content,
            window,
            cx,
        )
    }

    pub(super) fn render_left_compact_row(
        &mut self,
        row: &CompactListRow,
        flight: Option<Flight>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        match (row, flight) {
            (CompactListRow::Thread(thread), Some(flight)) => {
                let content = self.compact_thread_content(thread, window, cx);
                let offset = flight.offset(cx.clock().now());
                swiped_surface(
                    block().fill_width().clip(),
                    &thread.state.name,
                    Uncovered::of(thread),
                    offset,
                    flight.width,
                    content,
                    window,
                    cx,
                )
            }
            _ => self.render_compact_row(row, window, cx),
        }
    }

    fn on_row_pan(
        &mut self,
        row: &SwipeRow,
        phase: Touch,
        origin: Point,
        travel: Point,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let now = cx.clock().now();
        let ended = matches!(phase, Touch::End | Touch::Cancel);
        if phase == Touch::Start {
            self.row_swipes.drop_lost_fingers(now, cx);
            self.row_swipes.pending = row.can_swipe.then_some(origin);
            if let Some(swipe) = self.row_swipes.row(&row.thread)
                && !swipe.sent()
                && !matches!(swipe.motion, Motion::Dragged(_))
                && !swipe.at_rest(now)
            {
                swipe.take(origin, now);
                self.row_swipes.pending = None;
            }
        }
        if self.row_swipes.pending == Some(origin)
            && (ended || travel.x.hypot(travel.y) > fuju::GestureSettings::default().touch_slop)
        {
            self.row_swipes.pending = None;
            let back = travel.x > 0. && origin.x - row.bounds.x <= EDGE_WIDTH;
            if !ended && !back && row.can_swipe && travel.x.abs() > travel.y.abs() {
                self.take_row(row, origin, now);
            }
        }
        let Some(index) = self
            .row_swipes
            .rows
            .iter()
            .position(|s| s.thread == row.thread && s.finger == Some(origin))
        else {
            return;
        };
        self.row_swipes.rows[index].follow(-travel.x, !ended, now);
        if ended {
            self.let_go_of_row(index, phase == Touch::End, window, cx);
        }
        cx.stop_propagation();
        cx.changed();
    }

    fn take_row(&mut self, row: &SwipeRow, finger: Point, now: Instant) {
        let swipes = &mut self.row_swipes;
        if swipes.row(&row.thread).is_none() {
            swipes.rows.push(RowSwipe {
                thread: row.thread.clone(),
                width: row.bounds.width,
                action: row.action,
                finger: None,
                motion: Motion::Dragged(Drag::from(0., row.bounds.width)),
            });
        }
        if let Some(swipe) = swipes.row(&row.thread) {
            swipe.action = row.action;
            swipe.take(finger, now);
        }
    }

    fn let_go_of_row(
        &mut self,
        index: usize,
        ended: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let now = cx.clock().now();
        let swipe = &mut self.row_swipes.rows[index];
        swipe.finger = None;
        let Motion::Dragged(drag) = &swipe.motion else {
            return;
        };
        if !ended
            || swipe.action.is_none()
            || !commits(drag.offset(swipe.width), drag.speed.at(now), swipe.width)
        {
            swipe.send_home(now, cx);
            return;
        }
        let flight = Flight::new(
            swipe.state(now),
            f32::from(swipe.width),
            swipe.width,
            now,
            cx,
        );
        swipe.motion = Motion::Off {
            flight,
            sent: false,
        };
        let thread = swipe.thread.clone();
        let lands_after = flight.lands_after();
        if lands_after.is_zero() {
            self.send_swiped_row(&thread, flight.at, window, cx);
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.clock().sleep(lands_after).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.send_swiped_row(&thread, flight.at, window, cx);
            });
        })
        .detach();
    }

    fn send_swiped_row(
        &mut self,
        thread: &ThreadKey,
        flown_at: Instant,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let Some(swipe) = self.row_swipes.row(thread) else {
            return;
        };
        let unsettles = swipe.unsettles();
        match &mut swipe.motion {
            Motion::Off { flight, sent } if !*sent && flight.at == flown_at => *sent = true,
            _ => return,
        }
        self.compact_model_dirty = true;
        if unsettles {
            self.perform_lifecycle(
                &thread.host,
                vec![Command::UnsettleSession {
                    session_id: thread.session_id.clone(),
                }],
                None,
                window,
                cx,
            );
        } else {
            self.settle_thread(thread, window, cx);
        }
        cx.changed();
    }

    pub(super) fn row_swipe_refused(&mut self, thread: &ThreadKey) {
        self.row_swipes
            .rows
            .retain(|swipe| !(swipe.thread == *thread && swipe.sent()));
        self.compact_model_dirty = true;
    }

    fn unmoved(&self, swipe: &RowSwipe, cx: &ClientUi) -> bool {
        self.store_of(&swipe.thread.host).is_some_and(|store| {
            store
                .read(cx)
                .thread_meta(&swipe.thread.session_id)
                .is_some_and(|meta| meta.is_settled() == swipe.unsettles())
        })
    }

    pub(super) fn swiped_off(&self, cx: &ClientUi) -> HashSet<ThreadKey> {
        self.row_swipes
            .rows
            .iter()
            .filter(|swipe| swipe.sent() && self.unmoved(swipe, cx))
            .map(|swipe| swipe.thread.clone())
            .collect()
    }

    pub(super) fn reconcile_row_swipes(&mut self, rows: &[CompactListRow], cx: &ClientUi) {
        let now = cx.clock().now();
        let mut swipes = std::mem::take(&mut self.row_swipes.rows);
        let renaming = self.renaming.as_ref().map(|rename| &rename.thread);
        swipes.retain_mut(|swipe| {
            if swipe.sent() {
                return self.unmoved(swipe, cx);
            }
            let loading = self
                .store_of(&swipe.thread.host)
                .is_none_or(|store| store.read(cx).threads_loading());
            let row = rows.iter().find_map(|row| match row {
                CompactListRow::Thread(row) if row.state.thread == swipe.thread => Some(row),
                _ => None,
            });
            match row.filter(|_| !loading) {
                None => swipe.motion = Motion::Home(Flight::resting(0., swipe.width, now)),
                Some(row)
                    if !can_swipe(
                        row,
                        renaming,
                        self.store_of(&swipe.thread.host)
                            .is_some_and(|store| store.read(cx).view_only()),
                    ) =>
                {
                    swipe.send_home(now, cx)
                }
                Some(row) => swipe.shows(action(row), now, cx),
            }
            swipe.finger.is_some() || !swipe.at_rest(now)
        });
        self.row_swipes.rows = swipes;
    }

    pub(super) fn tidy_row_swipes(&mut self, cx: &ClientUi) {
        let now = cx.clock().now();
        self.row_swipes
            .rows
            .retain(|swipe| swipe.finger.is_some() || !swipe.at_rest(now));
    }
}

#[cfg(test)]
mod tests;
