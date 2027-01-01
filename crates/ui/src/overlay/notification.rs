use crate::motion::STEP;
use crate::ui_prelude::*;
use std::{
    any::TypeId,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use crate::scene::Dismiss;
use crate::session::Task;
use crate::session::{Emits, Focus, Subscription};
use std::time::Instant;

use crate::widgets::Button;

const DEFAULT_WIDTH: f32 = 356.;
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, Default)]
pub enum NotificationType {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

impl NotificationType {
    fn icon(self, cx: &ClientUi) -> Icon {
        match self {
            Self::Info => Icon::new(IconName::Info).ink(cx.theme().info_foreground),
            Self::Success => Icon::new(IconName::CircleCheck).ink(cx.theme().success_foreground),
            Self::Warning => Icon::new(IconName::TriangleAlert).ink(cx.theme().warning_foreground),
            Self::Error => Icon::new(IconName::CircleX).ink(cx.theme().danger_foreground),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum NotificationId {
    Type(TypeId),
    Key(TypeId, ViewKey),
}

impl From<(TypeId, ViewKey)> for NotificationId {
    fn from((kind, key): (TypeId, ViewKey)) -> Self {
        Self::Key(kind, key)
    }
}

struct AnonymousNotification;
struct DismissRequest;

type ContentBuilder =
    Rc<dyn Fn(&mut Notification, &mut Surface, &mut ModelCx<Notification>) -> Widget>;
type ActionBuilder =
    Rc<dyn Fn(&mut Notification, &mut Surface, &mut ModelCx<Notification>) -> Button>;

pub struct Notification {
    id: NotificationId,
    type_: Option<NotificationType>,
    message: Option<SmolStr>,
    title: Option<SmolStr>,
    compact_message: Option<SmolStr>,
    icon: Option<Icon>,
    autohide: bool,
    content: Option<ContentBuilder>,
    action: Option<ActionBuilder>,
    leaving: bool,
    motion: crate::motion::owned::Owned,
}

impl Notification {
    pub fn new() -> Self {
        Self {
            id: NotificationId::Key(
                TypeId::of::<AnonymousNotification>(),
                ViewKey::Indexed(
                    "notification".into(),
                    NEXT_ID.fetch_add(1, Ordering::Relaxed),
                ),
            ),
            type_: None,
            message: None,
            title: None,
            compact_message: None,
            icon: None,
            autohide: true,
            content: None,
            action: None,
            leaving: false,
            motion: Default::default(),
        }
    }
    pub fn info(message: impl Into<SmolStr>) -> Self {
        Self::new()
            .message(message)
            .with_type(NotificationType::Info)
    }
    pub fn success(message: impl Into<SmolStr>) -> Self {
        Self::new()
            .message(message)
            .with_type(NotificationType::Success)
    }
    pub fn warning(message: impl Into<SmolStr>) -> Self {
        Self::new()
            .message(message)
            .with_type(NotificationType::Warning)
    }
    pub fn error(message: impl Into<SmolStr>) -> Self {
        Self::new()
            .message(message)
            .with_type(NotificationType::Error)
    }
    crate::builders!(opt_str => pub message, pub title);
    crate::builders!(some => pub(crate) compact_message(SmolStr));
    crate::builders!(into into => pub icon(impl Into<Icon>));
    crate::builders!(val => pub autohide(bool));
    crate::builders!(rc =>
        pub content(impl Fn(&mut Self, &mut Surface, &mut ModelCx<Self>) -> Widget + 'static),
        pub action(impl Fn(&mut Self, &mut Surface, &mut ModelCx<Self>) -> Button + 'static),
    );
    pub fn with_type(mut self, type_: NotificationType) -> Self {
        self.type_ = Some(type_);
        self
    }
    pub fn id<T: Sized + 'static>(mut self) -> Self {
        self.id = NotificationId::Type(TypeId::of::<T>());
        self
    }
    pub fn id1<T: Sized + 'static>(mut self, key: impl Into<ViewKey>) -> Self {
        self.id = NotificationId::Key(TypeId::of::<T>(), key.into());
        self
    }
    fn is_error(&self) -> bool {
        matches!(self.type_, Some(NotificationType::Error))
    }

    pub(super) fn dialog_title(&self) -> Option<SmolStr> {
        self.title.clone().or_else(|| self.message.clone())
    }

    pub(super) fn dialog_content(
        &mut self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let content = self.content.clone().map(|build| build(self, window, cx));
        let action = self.action.clone().map(|build| build(self, window, cx));
        block()
            .vertical()
            .gap(12.0)
            .when(self.title.is_some(), |el| el.children(self.message.clone()))
            .children(content)
            .when_some(action, |el, action| {
                el.child(
                    block()
                        .id("notification-dialog-action")
                        .on_activate(|_, window, cx| {
                            use super::OverlayExt as _;
                            window.close_dialog(cx);
                        })
                        .child(action),
                )
            })
            .widget()
    }

    pub fn dismiss(&mut self, _: &mut Surface, cx: &mut ModelCx<Self>) {
        cx.emit(DismissRequest);
    }
}

impl Default for Notification {
    fn default() -> Self {
        Self::new()
    }
}
impl From<String> for Notification {
    fn from(value: String) -> Self {
        Self::new().message(value)
    }
}
impl From<SmolStr> for Notification {
    fn from(value: SmolStr) -> Self {
        Self::new().message(value)
    }
}
impl From<&str> for Notification {
    fn from(value: &str) -> Self {
        Self::new().message(value)
    }
}
impl Emits<DismissRequest> for Notification {}
impl Emits<Dismiss> for Notification {}

impl Component for Notification {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let present = !self.leaving;
        let progress = self.motion.appear("presence", present, window, cx);
        if !present && progress <= 0. {
            return crate::empty();
        }
        let cover = (!present).then(|| block().fill_abs().intercept_pointer());
        let lift = crate::motion::lift(progress);
        if crate::window_seam::window_is_compact(window, cx) {
            let action = self
                .action
                .clone()
                .filter(|_| !self.is_error())
                .map(|build| build(self, window, cx).ghost());
            let icon = self.icon.clone().or_else(|| {
                self.type_.and_then(|kind| {
                    (!matches!(kind, NotificationType::Info)).then(|| kind.icon(cx))
                })
            });
            let spacing = &cx.theme().tokens.spacing;
            return kids!(
                block()
                    .id_dbg("compact-toast")
                    .role(fuju::Role::Alert)
                    .intercept_pointer()
                    .horizontal()
                    .items_center()
                    .gap(spacing.sm)
                    .min_height(crate::material::TOUCH_TARGET)
                    .max_width(crate::scene::fraction(1.))
                    .pad_y(spacing.md)
                    .pad_x(spacing.lg)
                    .text_body(true, cx)
                    .round(crate::material::TOUCH_TARGET / 2.)
                    .background(cx.theme().popover)
                    .shadow_lg()
                    .fg(cx)
                    .on_activate(cx.handler(|this, _, window, cx| {
                        this.dismiss(window, cx);
                        if this.is_error() {
                            let note = cx.owner();
                            window.defer(cx, move |window, cx| {
                                super::open_notification_dialog(note, window, cx);
                            });
                        }
                    })),
                ..icon,
                {
                    let says = self
                        .compact_message
                        .clone()
                        .or_else(|| self.message.clone())
                        .or_else(|| self.title.clone())
                        .unwrap_or_default();
                    block()
                        .dbg(format!("toast-says-{says}"))
                        .min_width(0.0)
                        .when(self.is_error(), |text| text.line_clamp(2))
                        .child(says)
                },
                ..action,
                ..cover
            )
            .opacity(progress)
            .top(lift)
            .widget();
        }
        let content = self
            .content
            .clone()
            .map(|builder| builder(self, window, cx));
        let action = self
            .action
            .clone()
            .map(|builder| builder(self, window, cx).small());
        let icon = self
            .icon
            .clone()
            .or_else(|| self.type_.map(|kind| kind.icon(cx)));
        let spacing = &cx.theme().tokens.spacing;
        kids!(
            block()
                .id("notification")
                .dbg("wide-toast")
                .role(fuju::Role::Status)
                .horizontal()
                .items_start()
                .gap(spacing.md)
                .top(lift)
                .opacity(progress)
                .intercept_pointer()
                .fill_width()
                .pad(spacing.lg)
                .text_body(false, cx)
                .round(crate::material::radius_overlay(cx))
                .border(1.)
                .border_color(cx.theme().border)
                .background(cx.theme().popover)
                .shadow_lg()
                .when_some(icon, |el, icon| el.child(icon))
                .child(
                    block()
                        .vertical()
                        .grow_min()
                        .gap(spacing.xs)
                        .child_opt(self.title.clone(), |title| {
                            block()
                                .dbg(format!("toast-says-{title}"))
                                .font_semibold()
                                .child(title)
                        })
                        .child_opt(self.message.clone(), |message| {
                            block().dbg(format!("toast-says-{message}")).child(message)
                        })
                        .child_opt(content, |content| content),
                )
                .child_opt(action, |action| action),
            block().absolute().top(4.0).right(4.0).child(
                Button::new("notification-close")
                    .ghost_xs()
                    .icon(IconName::Close)
                    .on_activate(cx.handler(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.dismiss(window, cx);
                    })),
            ),
            ..cover
        )
        .widget()
    }
}

fn timeout(note: &Notification, compact: bool) -> Option<Duration> {
    if compact {
        Some(Duration::from_secs(if note.action.is_some() {
            5
        } else {
            3
        }))
    } else {
        note.autohide.then_some(Duration::from_secs(5))
    }
}

struct Entry {
    id: NotificationId,
    note: Model<Notification>,
    remaining: Option<Duration>,
    leaving: bool,
    _dismiss: Subscription,
}

impl Entry {
    fn is_type(&self, kind: TypeId) -> bool {
        matches!(self.id,NotificationId::Type(id)|NotificationId::Key(id,_) if id==kind)
    }
    fn close(&mut self, cx: &mut ClientUi) {
        if self.leaving {
            return;
        }
        self.leaving = true;
        self.remaining = Some(STEP);
        self.note.update(cx, |note, cx| {
            note.leaving = true;
            cx.changed()
        });
    }
}

pub(crate) struct NotificationList {
    items: Vec<Entry>,
    compact: bool,
    expanded: bool,
    paused: bool,
    last: Instant,
    timer: Option<Task<()>>,
    focus_handle: Focus,
}

impl NotificationList {
    pub fn new(cx: &mut ModelCx<Self>) -> Self {
        Self {
            items: Vec::new(),
            compact: false,
            expanded: false,
            paused: false,
            last: cx.clock().now(),
            timer: None,
            focus_handle: cx.focus_handle().tab_stop(true),
        }
    }
    fn advance(&mut self, cx: &mut ModelCx<Self>) {
        let now = cx.clock().now();
        let elapsed = now.saturating_duration_since(self.last);
        self.last = now;
        let mut changed = false;
        self.items.retain_mut(|item| {
            if (self.paused && !item.leaving) || item.remaining.is_none() {
                return true;
            }
            let remaining = item.remaining.as_mut().unwrap();
            *remaining = remaining.saturating_sub(elapsed);
            if !remaining.is_zero() {
                return true;
            }
            changed = true;
            if item.leaving {
                item.note.update(cx, |_, cx| cx.emit(Dismiss));
                false
            } else {
                item.close(cx);
                true
            }
        });
        if self.items.is_empty() {
            self.expanded = false;
        }
        if changed {
            cx.changed();
        }
    }
    fn schedule(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        self.paused = !self.compact && (self.expanded || !window.is_active());
        let delay = self
            .items
            .iter()
            .filter(|i| i.leaving || !self.paused)
            .filter_map(|i| i.remaining)
            .min();
        self.timer = delay.map(|d| {
            cx.spawn_in_after(window, d, |list, _, cx| {
                list.advance(cx);
                cx.changed();
            })
        });
    }
    pub fn push(&mut self, note: Notification, window: &mut Surface, cx: &mut ModelCx<Self>) {
        self.advance(cx);
        let compact = crate::window_seam::window_is_compact(window, cx);
        self.sync_layout(compact, cx);
        let id = note.id.clone();
        let remaining = timeout(&note, compact);
        let item = if let Some(at) = self.items.iter().position(|item| item.id == id) {
            let mut item = self.items.remove(at);
            item.note.update(cx, |old, cx| {
                let motion = old.motion.clone();
                *old = note;
                old.motion = motion;
                cx.changed();
            });
            item.remaining = remaining;
            item.leaving = false;
            item
        } else {
            let note = cx.model(|_| note);
            let dismiss = id.clone();
            let subscription =
                cx.subscribe_in(&note, window, move |list, _, _: &DismissRequest, w, cx| {
                    list.close(dismiss.clone(), w, cx)
                });
            Entry {
                id,
                note,
                remaining,
                leaving: false,
                _dismiss: subscription,
            }
        };
        if compact {
            self.items.clear();
        }
        self.items.push(item);
        cx.changed();
    }
    fn sync_layout(&mut self, compact: bool, cx: &mut ModelCx<Self>) {
        if compact == self.compact {
            return;
        }
        self.compact = compact;
        self.expanded = false;
        let latest = self
            .items
            .iter()
            .rposition(|i| !i.leaving)
            .map(|i| self.items.remove(i));
        self.items.clear();
        if let Some(mut item) = latest {
            item.remaining = timeout(item.note.read(cx), compact);
            self.items.push(item);
        }
    }
    fn clear(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        self.advance(cx);
        for item in &mut self.items {
            item.close(cx);
        }
        if self.focus_handle.contains_focused(window, cx) {
            window.blur(cx);
            crate::shell::return_keyboard(window, cx);
        }
        cx.changed();
    }

    fn clear_button(&self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Option<Widget> {
        let several = self.items.iter().filter(|i| !i.leaving).nth(1).is_some();
        let presence = crate::motion::appear(
            "clear-notifications-presence",
            several && self.expanded,
            window,
            cx,
        );
        presence.should_render().then(|| {
            hstack()
                .justify_end()
                .text_body(false, cx)
                .opacity(presence.progress)
                .child(
                    block()
                        .pill()
                        .border(1.)
                        .border_color(cx.theme().border)
                        .background(cx.theme().popover)
                        .shadow_lg()
                        .child(
                            Button::new("clear-notifications")
                                .dbg("clear-notifications")
                                .ghost_sm()
                                .round(12.)
                                .label(tr!("toast.clear_all"))
                                .click(cx, |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.clear(window, cx);
                                }),
                        ),
                )
                .widget()
        })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn contains(&self, id: &NotificationId) -> bool {
        self.items.iter().any(|i| !i.leaving && i.id == *id)
    }
    pub fn contains_type(&self, kind: TypeId) -> bool {
        self.items.iter().any(|i| !i.leaving && i.is_type(kind))
    }
    pub fn close(
        &mut self,
        id: impl Into<NotificationId>,
        _: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.advance(cx);
        let id = id.into();
        if let Some(item) = self.items.iter_mut().find(|i| i.id == id) {
            item.close(cx);
            cx.changed();
        }
    }
    pub fn close_by_type(&mut self, kind: TypeId, _: &mut Surface, cx: &mut ModelCx<Self>) {
        self.advance(cx);
        for item in self.items.iter_mut().filter(|i| i.is_type(kind)) {
            item.close(cx);
        }
        cx.changed();
    }
}

impl Component for NotificationList {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        self.advance(cx);
        let compact = crate::window_seam::window_is_compact(window, cx);
        self.sync_layout(compact, cx);
        self.schedule(window, cx);
        if self.items.is_empty() {
            return crate::empty();
        }
        if compact {
            return block()
                .max_width(crate::scene::fraction(1.))
                .children(self.items.last().map(|i| i.note.clone()))
                .widget();
        }
        let clear = self.clear_button(window, cx);
        let mut stack = vstack()
            .id("notification-list")
            .focus_target(&self.focus_handle)
            .on_hover(cx.handler(|this, expanded: &bool, _, cx| {
                if this.expanded != *expanded {
                    this.advance(cx);
                    this.expanded = *expanded;
                    cx.changed();
                }
            }))
            .width(DEFAULT_WIDTH)
            .max_height(window.viewport_size().height)
            .gap(8.)
            .children(clear);
        let notes = self
            .items
            .iter()
            .rev()
            .take(5)
            .map(|i| i.note.clone())
            .collect::<Vec<_>>();
        if self.expanded {
            return stack.children(notes).overflow_y_scroll_area().widget();
        } else {
            let mut deck = block()
                .fill_width()
                .pad_bottom(6. * notes.len().saturating_sub(1) as f32);
            for (index, note) in notes.into_iter().enumerate().rev() {
                let inset = index as f32 * 5.;
                deck = deck.child(
                    block()
                        .id(note.id())
                        .when(index > 0, |card| {
                            card.absolute()
                                .left(inset)
                                .right(inset)
                                .bottom(0.)
                                .margin_bottom(inset)
                                .opacity((1. - 0.16 * index as f32).max(0.))
                                .pointer_events(fuju::PointerEvents::None)
                        })
                        .child(note),
                );
            }
            stack = stack.child(deck);
        }
        stack.widget()
    }
}
