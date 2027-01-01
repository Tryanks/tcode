//! Window-local pointer state. Scroll ownership is chosen once for a pan
//! or phased wheel gesture, and is independent of the current hover path.
use super::*;
use std::time::{Duration, Instant};

struct Click {
    at: Instant,
    point: Point,
    kind: PointerKind,
    button: Button,
    count: u8,
    target: Option<NodeId>,
}

struct Contact {
    id: u64,
    target: Option<NodeId>,
    origin: Point,
    last: Point,
    started: Instant,
    at: Instant,
    hold: Option<Timer>,
    claimed: bool,
    scroller: Option<NodeId>,
    velocity: Point,
}
struct Pair {
    other: u64,
    point: Point,
    span: f32,
    angle: f32,
    rotation: f32,
    active: bool,
}

struct Trackpad {
    target: NodeId,
    origin: Point,
    travel: Point,
    claimed: bool,
}

#[derive(Default)]
pub(super) struct Pointers {
    pub kind: PointerKind,
    pub device: Option<InputDevice>,
    pub present: bool,
    pub keyboard: bool,
    pub target: Option<NodeId>,
    pub prevent: bool,
    pub prevented: bool,
    pub suppress_tap: bool,
    pub dismissed_button: Option<Button>,
    pub capture: Option<NodeId>,
    pub scroll_target: Option<NodeId>,
    position: Point,
    modifiers: Modifiers,
    clicks: u8,
    click: Option<Click>,
    source: ScrollSource,
    settings: GestureSettings,
    primary: Option<Contact>,
    pair: Option<Pair>,
    pinch_target: Option<NodeId>,
    wheel_target: Option<NodeId>,
    trackpad: Option<Trackpad>,
    incoming: Option<(PointerKind, u8)>,
    pub middle: Option<PanOrigin>,
    motion: Option<Timer>,
    serial: u64,
}
impl Pointers {
    pub(super) fn locate(&mut self, position: Point, kind: PointerKind) {
        self.position = position;
        self.kind = kind;
        self.device = Some(InputDevice::Pointer(kind));
        self.present = true;
    }

    pub fn info(
        &self,
        pressed: Option<NodeId>,
        hovered: Option<NodeId>,
        id: NodeId,
        capture: bool,
    ) -> EventInfo {
        EventInfo {
            target: self.target.unwrap_or(id),
            current: id,
            bounds: Rect::default(),
            text_hit: None,
            capture,
            position: self.position,
            pointer: self.kind,
            modifiers: self.modifiers,
            clicks: self.clicks,
            scroll_source: self.source,
            pressed: pressed.is_some(),
            hovered,
        }
    }
}

fn distance(p: Point) -> f32 {
    p.x.hypot(p.y)
}
fn times(p: Point, v: f32) -> Point {
    Point::new(p.x * v, p.y * v)
}

impl App {
    pub fn gesture_settings(&mut self) -> &mut GestureSettings {
        &mut self.pointer.settings
    }
    pub fn cursor(&self) -> Cursor {
        if self.pointer.middle.is_some() {
            return Cursor::Move;
        }
        if self.drag_data().is_some() {
            return Cursor::Grabbing;
        }
        let tree = self.tree.borrow();
        self.path(self.pressed.or(self.hover))
            .into_iter()
            .find_map(|id| {
                tree.nodes
                    .get(id)
                    .filter(|n| n.effective_enabled)
                    .and_then(|n| {
                        n.custom
                            .as_ref()
                            .and_then(|el| {
                                n.world
                                    .inverse()
                                    .and_then(|inv| el.cursor(inv.point(self.pointer.position)))
                            })
                            .or(n.cursor)
                    })
            })
            .unwrap_or_default()
    }
    pub fn modifiers(&self) -> Modifiers {
        self.pointer.modifiers
    }
    pub fn pointer_position(&self) -> Point {
        self.pointer.position
    }
    /// Supply the platform click count when known. Zero lets the window
    /// count clicks on the same target using its gesture settings.
    pub fn pointer_event(&mut self, kind: PointerKind, clicks: u8, event: Event) -> bool {
        self.pointer.incoming = Some((kind, clicks));
        self.event(event)
    }
    pub(super) fn input_started(&mut self, event: &Event) {
        let (kind, count) = self.pointer.incoming.take().unwrap_or_default();
        let old = self.pointer.keyboard;
        match *event {
            Event::PointerDown {
                position,
                button,
                modifiers,
            } => {
                self.cancel_scroll();
                let target = self.hit_test(position);
                let p = &mut self.pointer;
                p.locate(position, kind);
                p.modifiers = modifiers;
                p.keyboard = false;
                let at = Instant::now();
                let count = if count > 0 {
                    count
                } else if let Some(c) = &p.click
                    && c.button == button
                    && c.kind == kind
                    && c.target == target
                    && at.duration_since(c.at) <= p.settings.double_click
                    && distance(c.point - position) <= p.settings.click_distance
                {
                    c.count.saturating_add(1)
                } else {
                    1
                };
                p.clicks = count;
                p.click = Some(Click {
                    at,
                    point: position,
                    kind,
                    button,
                    count,
                    target,
                });
            }
            Event::PointerMove(position) | Event::PointerUp { position, .. } => {
                self.pointer.locate(position, kind);
                if let Event::PointerUp { modifiers, .. } = *event {
                    self.pointer.modifiers = modifiers;
                    self.pointer.present = kind != PointerKind::Touch;
                }
            }
            Event::Scroll { position, .. } => {
                self.pointer.locate(position, kind);
                self.pointer.source = ScrollSource::Trackpad;
            }
            Event::PointerLeave | Event::PointerCancel => self.pointer.present = false,
            Event::WindowFocus(false) => {
                self.pointer.present = false;
                self.pointer.modifiers = Modifiers::default();
            }
            Event::ModifiersChanged(m) => self.pointer.modifiers = m,
            Event::Key {
                modifiers, down, ..
            } => {
                self.pointer.modifiers = modifiers;
                if down {
                    self.pointer.device = Some(InputDevice::Keyboard);
                    self.pointer.keyboard = true;
                }
            }
            _ => (),
        }
        if old != self.pointer.keyboard
            && let Some(id) = self.focus
        {
            self.interaction(id)
        }
    }

    pub(super) fn report_scroll(&mut self) -> bool {
        let mut changes = Vec::new();
        let mut t = self.tree.borrow_mut();
        for (id, n) in &mut t.nodes {
            if n.scrollable && n.layout.visible {
                let source = std::mem::take(&mut n.scroll_source);
                let offset = (n.scroll.x, n.vertical_scroll().0);
                if n.reported_scroll != offset {
                    n.reported_scroll = offset;
                    if !n.events.is_empty() || n.custom.is_some() {
                        changes.push((
                            id,
                            Event::Scrolled {
                                offset: n.scroll,
                                source,
                            },
                        ))
                    }
                }
            }
        }
        drop(t);
        for (id, event) in &changes {
            self.send(*id, event, false);
        }
        !changes.is_empty()
    }

    /// A wheel delta is in logical pixels. Supply a phase for a continuous
    /// trackpad gesture and its momentum, and None for independent events.
    pub fn wheel(
        &mut self,
        position: Point,
        mut delta: Point,
        modifiers: Modifiers,
        notched: bool,
        phase: Option<Touch>,
    ) -> bool {
        self.flush();
        self.cancel_scroll();
        self.pointer.locate(position, PointerKind::Mouse);
        self.pointer.modifiers = modifiers;
        self.pointer.source = if notched {
            ScrollSource::Wheel
        } else {
            ScrollSource::Trackpad
        };
        if notched && modifiers.shift && delta.x == 0. {
            delta = Point::new(delta.y, 0.)
        }
        if phase.is_none() || phase == Some(Touch::Start) {
            self.pointer.wheel_target = None
        }
        let hit = self
            .hit_test(position)
            .filter(|&id| self.in_scope(id) && self.available(id));
        self.set_hover(hit);
        if !notched && let Some(phase) = phase {
            if phase == Touch::Start {
                self.cancel_trackpad();
                self.pointer.trackpad = hit.map(|target| Trackpad {
                    target,
                    origin: position,
                    travel: Point::ZERO,
                    claimed: false,
                });
            }
            if let Some(mut pan) = self.pointer.trackpad.take()
                && self.in_scope(pan.target)
                && self.available(pan.target)
            {
                pan.travel = pan.travel - delta;
                pan.claimed |= self.route(
                    &self.path(Some(pan.target)),
                    &Event::Pan {
                        phase,
                        origin: pan.origin,
                        travel: pan.travel,
                    },
                );
                let taken = pan.claimed;
                if !matches!(phase, Touch::End | Touch::Cancel) {
                    self.pointer.trackpad = Some(pan);
                }
                if taken {
                    self.pointer.wheel_target = None;
                    self.flush();
                    return true;
                }
            }
        } else {
            self.cancel_trackpad();
        }
        if self
            .pointer
            .wheel_target
            .is_some_and(|id| !self.in_scope(id) || !self.available(id))
        {
            self.pointer.wheel_target = None;
        }
        let path = self.path(self.pointer.wheel_target.or(hit));
        let owner = self
            .pointer
            .wheel_target
            .or_else(|| self.scroll_target(&path, delta, false));
        self.pointer.scroll_target = owner;
        self.pointer.wheel_target = if matches!(phase, Some(Touch::Move | Touch::Start)) {
            owner
        } else {
            None
        };
        let handled =
            phase != Some(Touch::Cancel) && self.route(&path, &Event::Scroll { position, delta });
        self.flush();
        handled
    }
    fn cancel_trackpad(&mut self) {
        if let Some(pan) = self.pointer.trackpad.take()
            && self.available(pan.target)
        {
            self.route(
                &self.path(Some(pan.target)),
                &Event::Pan {
                    phase: Touch::Cancel,
                    origin: pan.origin,
                    travel: pan.travel,
                },
            );
        }
    }

    fn route_contact(
        &mut self,
        target: Option<NodeId>,
        id: u64,
        phase: Touch,
        position: Point,
        origin: Point,
    ) -> bool {
        let path = self.path(target);
        self.route(
            &path,
            &Event::Touch {
                id,
                phase,
                position,
            },
        ) || self.route(
            &path,
            &Event::Pan {
                phase,
                origin,
                travel: position - origin,
            },
        )
    }

    pub(super) fn scroll_target(
        &self,
        path: &[NodeId],
        delta: Point,
        touch: bool,
    ) -> Option<NodeId> {
        let m = self.pointer.modifiers;
        if !touch && !m.alt && (m.ctrl || m.meta) {
            return None;
        }
        let vertical = delta.y.abs() >= delta.x.abs();
        let t = self.tree.borrow();
        let mut fallback = None;
        for &id in path {
            let n = &t.nodes[id];
            if !n.user_scroll
                || !n.effective_enabled
                || !n.scrollable
                || n.scroll_max == Point::ZERO
            {
                continue;
            }
            let can = |p: f64, d: f32, max: f64| (d < 0. && p > 0.) || (d > 0. && p < max);
            let x = can(n.scroll.x.into(), delta.x, n.scroll_max.x.into());
            let (position, limit) = n.vertical_scroll();
            let y = can(position, delta.y, limit);
            if if vertical { y } else { x } {
                return Some(id);
            }
            if x || y || touch {
                fallback.get_or_insert(id);
            }
        }
        fallback
    }

    /// Deliver a finger contact. A listener that consumes the raw touch
    /// takes ownership of that contact instead of the built-in tap or pan.
    pub fn touch(&mut self, id: u64, phase: Touch, position: Point) -> bool {
        self.contact(id, PointerKind::Touch, phase, position, Instant::now())
    }
    pub fn contact(
        &mut self,
        id: u64,
        kind: PointerKind,
        phase: Touch,
        position: Point,
        at: Instant,
    ) -> bool {
        self.flush();
        self.pointer.locate(position, kind);
        self.pointer.present = !matches!(phase, Touch::Cancel | Touch::End);
        self.pointer.modifiers = Modifiers::default();
        self.pointer.source = ScrollSource::Touch;
        let hit = self
            .hit_test(position)
            .filter(|&n| self.in_scope(n) && self.available(n));
        if phase == Touch::Start && self.pointer.primary.is_none() {
            self.cancel_scroll();
            self.set_hover(None);
            let claimed = self.route_contact(hit, id, phase, position, position);
            let mut hold = None;
            if !claimed {
                self.pointer_event(
                    kind,
                    0,
                    Event::PointerDown {
                        position,
                        button: Button::Primary,
                        modifiers: Modifiers::default(),
                    },
                );
                if let Some(scope) =
                    hit.and_then(|n| self.tree.borrow().nodes.get(n).map(|n| n.scope))
                {
                    let queue = self.tree.borrow().requests;
                    let delay = self.pointer.settings.long_press;
                    hold = Some(self.rt.run(scope, |cx| {
                        cx.after(delay, move |cx| {
                            queue.update(cx, |q| q.push(ui::Request::Hold(id)))
                        })
                    }));
                }
            }
            self.pointer.primary = Some(Contact {
                id,
                target: hit,
                origin: position,
                last: position,
                started: at,
                at,
                hold,
                claimed,
                scroller: None,
                velocity: Point::ZERO,
            });
            self.flush();
            return claimed || hit.is_some();
        }
        let Some(mut primary) = self.pointer.primary.take() else {
            return false;
        };
        if self.pointer.pair.is_some() || id != primary.id {
            let result = self.pair(&mut primary, id, phase, position);
            if self.pointer.pair.is_some()
                || !matches!(phase, Touch::End | Touch::Cancel)
                || id != primary.id
            {
                self.pointer.primary = Some(primary)
            }
            self.flush();
            return result;
        }
        if self.drag_data().is_some() {
            match phase {
                Touch::Start | Touch::Move => {
                    self.drag_move(position);
                    self.pointer.primary = Some(primary);
                }
                Touch::Cancel => {
                    self.finish_drag(None);
                }
                Touch::End => {
                    self.finish_drag(Some(position));
                }
            }
            self.flush();
            return true;
        }
        let target = primary
            .target
            .filter(|&n| self.in_scope(n) && self.available(n));
        let claimed = self.route_contact(target, id, phase, position, primary.origin);
        if claimed && !primary.claimed {
            primary.claimed = true;
            self.cancel_press();
        }
        let offset = position - primary.origin;
        let moving = distance(offset) > self.pointer.settings.touch_slop;
        if (primary.claimed || moving || phase != Touch::Move)
            && let Some(timer) = primary.hold.take()
        {
            self.cancel_timer(timer)
        }
        match phase {
            Touch::Move => {
                let mut delta = primary.last - position;
                if !primary.claimed {
                    if moving && primary.scroller.is_none() {
                        primary.scroller =
                            self.scroll_target(&self.path(target), Point::ZERO - offset, true);
                        if primary.scroller.is_some() {
                            self.cancel_press();
                            delta = Point::ZERO - offset;
                            self.pointer.click = None;
                        }
                    }
                    if let Some(node) = primary.scroller {
                        if self.in_scope(node) && self.available(node) {
                            self.pointer.scroll_target = Some(node);
                            self.route(&self.path(Some(node)), &Event::Scroll { position, delta });
                            let dt = at.saturating_duration_since(primary.at).as_secs_f32();
                            if dt > 0.001 {
                                let v = times(delta, dt.recip());
                                primary.velocity = times(v, (8000. / distance(v)).min(1.));
                            }
                        }
                    } else {
                        self.pointer_event(kind, 0, Event::PointerMove(position));
                    }
                }
                primary.last = position;
                primary.at = at;
                self.pointer.primary = Some(primary);
            }
            Touch::Cancel => {
                self.finish_drag(None);
                self.cancel_press()
            }
            Touch::End => {
                if let Some(node) = primary.scroller {
                    if !primary.claimed
                        && at.saturating_duration_since(primary.at) < Duration::from_millis(100)
                        && at.saturating_duration_since(primary.started) > Duration::from_millis(8)
                        && distance(primary.velocity) > 60.
                    {
                        self.fling(node, primary.velocity)
                    }
                } else if !primary.claimed {
                    let path = self.path(target);
                    if let Some(id) = self.pressed
                        && !self.pointer.suppress_tap
                        && self.path(hit).contains(&id)
                    {
                        let focus = self.press_focus(&path);
                        if let Some(id) = focus
                            && self.focus == Some(id)
                            && self.input_purpose().is_some()
                        {
                            self.queue_window_request(WindowRequest::ShowKeyboard(id));
                        }
                        self.focus_inner(focus);
                    }
                    self.pointer_event(
                        kind,
                        0,
                        Event::PointerUp {
                            position,
                            button: Button::Primary,
                            modifiers: Modifiers::default(),
                        },
                    );
                }
                self.set_hover(None);
            }
            Touch::Start => self.pointer.primary = Some(primary),
        }
        self.flush();
        true
    }
    fn cancel_timer(&mut self, timer: Timer) {
        self.rt.run(self.rt.root(), |cx| timer.cancel(cx));
    }
    pub(super) fn hold(&mut self, id: u64) {
        let Some(c) = &mut self.pointer.primary else {
            return;
        };
        if c.id != id || c.claimed || c.hold.take().is_none() {
            return;
        }
        let target = c.target;
        let position = c.last;
        if let Some(node) = target
            && self.in_scope(node)
            && self.available(node)
            && (self.route(&self.path(Some(node)), &Event::LongPress { position })
                || self.start_drag(position, true))
        {
            self.cancel_press();
            if let Some(c) = self.pointer.primary.as_mut() {
                c.claimed = true
            }
        }
    }
    pub(super) fn cancel_contacts(&mut self) {
        self.cancel_scroll();
        self.pointer.wheel_target = None;
        self.cancel_trackpad();
        if let Some(c) = self.pointer.primary.take() {
            if let Some(timer) = c.hold {
                self.cancel_timer(timer)
            }
            self.route_contact(c.target, c.id, Touch::Cancel, c.last, c.origin);
        }
        self.pointer.pair = None;
        self.pointer.pinch_target = None;
    }

    fn pair(&mut self, first: &mut Contact, id: u64, phase: Touch, p: Point) -> bool {
        if phase == Touch::Start && self.pointer.pair.is_none() && !first.claimed {
            let vec = p - first.last;
            self.pointer.pair = Some(Pair {
                other: id,
                point: p,
                span: distance(vec).max(1.),
                angle: vec.y.atan2(vec.x),
                rotation: 0.,
                active: false,
            });
            let common = self.path(first.target);
            self.pointer.pinch_target = self
                .path(self.hit_test(p))
                .into_iter()
                .find(|node| common.contains(node));
            if let Some(timer) = first.hold.take() {
                self.cancel_timer(timer)
            }
            self.route_contact(
                first.target,
                first.id,
                Touch::Cancel,
                first.last,
                first.origin,
            );
            self.cancel_press();
            first.claimed = true;
            return true;
        }
        let Some(mut pair) = self.pointer.pair.take() else {
            return false;
        };
        if id == first.id {
            first.last = p
        } else if id == pair.other {
            pair.point = p
        } else {
            self.pointer.pair = Some(pair);
            return false;
        }
        let vec = pair.point - first.last;
        let angle = vec.y.atan2(vec.x);
        let delta = angle - pair.angle;
        pair.rotation += delta.sin().atan2(delta.cos());
        pair.angle = angle;
        let center = times(first.last + pair.point, 0.5);
        let scale = distance(vec) / pair.span;
        let ending = matches!(phase, Touch::End | Touch::Cancel);
        if let Some(node) = self.pointer.pinch_target
            && self.available(node)
            && self.in_scope(node)
        {
            let path = self.path(Some(node));
            if !pair.active && !ending {
                self.route(
                    &path,
                    &Event::Pinch {
                        phase: Touch::Start,
                        center,
                        scale: 1.,
                        rotation: 0.,
                    },
                );
                pair.active = true;
            }
            if pair.active {
                self.route(
                    &path,
                    &Event::Pinch {
                        phase,
                        center,
                        scale,
                        rotation: pair.rotation,
                    },
                );
            }
        }
        if ending {
            self.pointer.pinch_target = None;
        } else {
            self.pointer.pair = Some(pair);
        }
        true
    }
    pub(super) fn route_pinch(&mut self, phase: Touch, center: Point, event: &Event) -> bool {
        if phase == Touch::Start || self.pointer.pinch_target.is_none() {
            self.pointer.pinch_target = self
                .hit_test(center)
                .filter(|&id| self.available(id) && self.in_scope(id));
        }
        let target = self.pointer.pinch_target;
        if matches!(phase, Touch::End | Touch::Cancel) {
            self.pointer.pinch_target = None
        }
        self.route(&self.path(target), event)
    }

    pub(super) fn start_middle(&mut self, path: &[NodeId], position: Point) -> bool {
        if self.pointer.kind != PointerKind::Mouse
            || self.pressed.is_some()
            || self.drag_data().is_some()
        {
            return false;
        }
        let t = self.tree.borrow();
        for &target in path {
            let n = &t.nodes[target];
            if n.editor.is_some()
                || n.role == Role::TextInput
                || n.custom.as_ref().is_some_and(|e| e.text_input().is_some())
            {
                return false;
            }
            if let Some(origin) = PanOrigin::new(target, n, position) {
                self.pointer.middle = Some(origin);
                return true;
            }
        }
        false
    }

    pub(super) fn refresh_middle(&mut self) -> bool {
        let Some(origin) = self.pointer.middle else {
            return false;
        };
        let next = if self.available(origin.target) && self.in_scope(origin.target) {
            PanOrigin::new(
                origin.target,
                &self.tree.borrow().nodes[origin.target],
                origin.position,
            )
        } else {
            None
        };
        if next == Some(origin) {
            return false;
        }
        self.stop_motion();
        self.pointer.middle = next;
        if let Some(pan) = next {
            self.move_middle(pan);
        }
        true
    }

    pub(super) fn end_middle(&mut self) {
        if self.pointer.middle.take().is_some() {
            self.stop_motion();
        }
    }

    pub(super) fn move_middle(&mut self, pan: PanOrigin) {
        if pan.speed(self.pointer.position) == Point::ZERO {
            self.stop_motion();
        } else if self.pointer.motion.is_none() {
            let pointer = self.window().pointer();
            self.scroll_motion(pan.target, move |cx, dt| {
                let speed = pointer.get(cx).map(|p| pan.speed(p)).unwrap_or_default();
                (times(speed, dt.as_secs_f32().min(0.05)), true)
            });
        }
    }

    fn cancel_scroll(&mut self) {
        self.stop_motion();
        self.pointer.middle = None;
    }

    fn stop_motion(&mut self) {
        if let Some(timer) = self.pointer.motion.take() {
            self.cancel_timer(timer);
            self.pointer.serial += 1;
        }
    }

    fn fling(&mut self, node: NodeId, mut velocity: Point) {
        self.scroll_motion(node, move |_, dt| {
            let retain = (-5.8 * dt.as_secs_f32()).exp();
            let delta = times(velocity, (1. - retain) / 5.8);
            velocity = times(velocity, retain);
            (delta, distance(velocity) > 12.)
        });
    }
    fn scroll_motion(
        &mut self,
        node: NodeId,
        mut step: impl FnMut(&mut Cx, Duration) -> (Point, bool) + 'static,
    ) {
        let Some(scope) = self.tree.borrow().nodes.get(node).map(|n| n.scope) else {
            return;
        };
        self.stop_motion();
        let serial = self.pointer.serial;
        let queue = self.tree.borrow().requests;
        self.pointer.motion = Some(self.rt.run(scope, |cx| {
            cx.on_frame(move |cx, dt| {
                if dt.is_zero() {
                    return true;
                }
                let (delta, keep) = step(cx, dt);
                queue.update(cx, |q| {
                    q.push(ui::Request::ScrollMotion(node, serial, delta))
                });
                keep
            })
        }));
    }
    pub(super) fn apply_motion(&mut self, id: NodeId, serial: u64, delta: Point) {
        if serial != self.pointer.serial {
            return;
        }
        if self.available(id) && self.in_scope(id) {
            let mut t = self.tree.borrow_mut();
            let n = &mut t.nodes[id];
            if n.user_scroll && n.scroll_by(delta) != Point::ZERO {
                n.scroll_source = if self.pointer.middle.is_some() {
                    ScrollSource::MiddleButton
                } else {
                    ScrollSource::Touch
                };
                t.changed = true;
                return;
            }
        }
        self.stop_motion();
    }
}

impl PanOrigin {
    fn new(target: NodeId, node: &Node, position: Point) -> Option<Self> {
        (node.middle_scroll
            && node.user_scroll
            && node.effective_enabled
            && node.scrollable
            && node.scroll_max != Point::ZERO)
            .then_some(Self {
                target,
                position,
                horizontal: node.scroll_max.x > 0.,
                vertical: node.scroll_max.y > 0.,
            })
    }
    fn speed(self, pointer: Point) -> Point {
        let axis = |distance: f32, active| {
            if active {
                distance.signum() * (distance.abs() - 6.).max(0.) * 8.
            } else {
                0.
            }
        };
        let offset = pointer - self.position;
        Point::new(
            axis(offset.x, self.horizontal),
            axis(offset.y, self.vertical),
        )
    }
}
