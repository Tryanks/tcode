use crate::motion::STEP;
use crate::ui_prelude::*;
use std::{
    any::TypeId,
    collections::HashMap,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use gpui::{DismissEvent, EventEmitter, FocusHandle, Subscription};
use gpui_base::{
    Toast as BaseToast, ToastManager, ToastMotion, ToastOptions, ToastStack, ToastStackState,
    ToastTransitionStatus,
};

use crate::widgets::Button;
use gpui_base::StyledExt as _;

const DEFAULT_WIDTH: gpui::Pixels = px(356.);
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
    fn icon(self, cx: &App) -> Icon {
        match self {
            Self::Info => Icon::new(IconName::Info).text_color(cx.theme().info_foreground),
            Self::Success => {
                Icon::new(IconName::CircleCheck).text_color(cx.theme().success_foreground)
            }
            Self::Warning => {
                Icon::new(IconName::TriangleAlert).text_color(cx.theme().warning_foreground)
            }
            Self::Error => Icon::new(IconName::CircleX).text_color(cx.theme().danger_foreground),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum NotificationId {
    Type(TypeId),
    Key(TypeId, ElementId),
}

impl From<(TypeId, ElementId)> for NotificationId {
    fn from((kind, key): (TypeId, ElementId)) -> Self {
        Self::Key(kind, key)
    }
}

struct AnonymousNotification;
struct DismissRequest;

type ContentBuilder =
    Rc<dyn Fn(&mut Notification, &mut Window, &mut Context<Notification>) -> AnyElement>;
type ActionBuilder =
    Rc<dyn Fn(&mut Notification, &mut Window, &mut Context<Notification>) -> Button>;

pub struct Notification {
    id: NotificationId,
    type_: Option<NotificationType>,
    message: Option<SharedString>,
    title: Option<SharedString>,
    compact_message: Option<SharedString>,
    icon: Option<Icon>,
    autohide: bool,
    content: Option<ContentBuilder>,
    action: Option<ActionBuilder>,
    transition_status: ToastTransitionStatus,
    motion: crate::motion::owned::Owned,
}

impl Notification {
    pub fn new() -> Self {
        Self {
            id: NotificationId::Key(
                TypeId::of::<AnonymousNotification>(),
                ElementId::NamedInteger(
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
            transition_status: ToastTransitionStatus::Starting,
            motion: Default::default(),
        }
    }
    pub fn info(message: impl Into<SharedString>) -> Self {
        Self::new()
            .message(message)
            .with_type(NotificationType::Info)
    }
    pub fn success(message: impl Into<SharedString>) -> Self {
        Self::new()
            .message(message)
            .with_type(NotificationType::Success)
    }
    pub fn warning(message: impl Into<SharedString>) -> Self {
        Self::new()
            .message(message)
            .with_type(NotificationType::Warning)
    }
    pub fn error(message: impl Into<SharedString>) -> Self {
        Self::new()
            .message(message)
            .with_type(NotificationType::Error)
    }
    crate::builders!(opt_str => pub message, pub title);
    crate::builders!(some => pub(crate) compact_message(SharedString));
    crate::builders!(into into => pub icon(impl Into<Icon>));
    crate::builders!(val => pub autohide(bool));
    crate::builders!(rc =>
        pub content(impl Fn(&mut Self, &mut Window, &mut Context<Self>) -> AnyElement + 'static),
        pub action(impl Fn(&mut Self, &mut Window, &mut Context<Self>) -> Button + 'static),
    );
    pub fn with_type(mut self, type_: NotificationType) -> Self {
        self.type_ = Some(type_);
        self
    }
    pub fn id<T: Sized + 'static>(mut self) -> Self {
        self.id = NotificationId::Type(TypeId::of::<T>());
        self
    }
    pub fn id1<T: Sized + 'static>(mut self, key: impl Into<ElementId>) -> Self {
        self.id = NotificationId::Key(TypeId::of::<T>(), key.into());
        self
    }
    fn is_error(&self) -> bool {
        matches!(self.type_, Some(NotificationType::Error))
    }

    pub(super) fn dialog_title(&self) -> Option<SharedString> {
        self.title.clone().or_else(|| self.message.clone())
    }

    pub(super) fn dialog_content(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content = self.content.clone().map(|build| build(self, window, cx));
        let action = self.action.clone().map(|build| build(self, window, cx));
        div()
            .flex()
            .flex_col()
            .gap_3()
            .when(self.title.is_some(), |el| el.children(self.message.clone()))
            .children(content)
            .when_some(action, |el, action| {
                el.child(
                    div()
                        .id("notification-dialog-action")
                        .on_click(|_, window, cx| {
                            use super::OverlayExt as _;
                            window.close_dialog(cx);
                        })
                        .child(action),
                )
            })
            .into_any_element()
    }

    pub fn dismiss(&mut self, _: &mut Window, cx: &mut Context<Self>) {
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
impl From<SharedString> for Notification {
    fn from(value: SharedString) -> Self {
        Self::new().message(value)
    }
}
impl From<&str> for Notification {
    fn from(value: &str) -> Self {
        Self::new().message(value)
    }
}
impl EventEmitter<DismissRequest> for Notification {}
impl EventEmitter<DismissEvent> for Notification {}

impl Render for Notification {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let present = self.transition_status != ToastTransitionStatus::Ending;
        let progress = self.motion.appear("presence", present, window, cx);
        if !present && progress <= 0. {
            return crate::empty();
        }
        let cover = (!present).then(|| div().fill_abs().occlude());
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
                crate::material::raised(div())
                    .id_dbg("compact-toast")
                    .role(gpui::Role::Alert)
                    .occlude()
                    .flex()
                    .items_center()
                    .gap(spacing.sm)
                    .min_h(px(crate::material::TOUCH_TARGET))
                    .max_w_full()
                    .py(spacing.md)
                    .px(spacing.lg)
                    .text_body(true, cx)
                    .rounded(px(crate::material::TOUCH_TARGET / 2.))
                    .bg(cx.theme().popover)
                    .shadow_lg()
                    .fg(cx)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dismiss(window, cx);
                        if this.is_error() {
                            let note = cx.entity();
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
                    div()
                        .dbg(format!("toast-says-{says}"))
                        .min_w_0()
                        .when(self.is_error(), |text| text.line_clamp(2))
                        .child(says)
                },
                ..action,
                ..cover
            )
            .opacity(progress)
            .relative()
            .top(lift)
            .into_any_element();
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
            crate::material::raised(
                BaseToast::new("notification")
                    .dbg("wide-toast")
                    .transition_status(self.transition_status),
            )
            .flex()
            .items_start()
            .gap(spacing.md)
            .relative()
            .top(lift)
            .opacity(progress)
            .occlude()
            .w_full()
            .p(spacing.lg)
            .text_body(false, cx)
            .rounded(crate::material::radius_overlay(cx))
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().popover)
            .shadow_lg()
            .when_some(icon, |el, icon| el.child(icon))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .grow_min()
                    .gap(spacing.xs)
                    .child_opt(self.title.clone(), |title| {
                        div()
                            .dbg(format!("toast-says-{title}"))
                            .font_semibold()
                            .child(title)
                    })
                    .child_opt(self.message.clone(), |message| {
                        div().dbg(format!("toast-says-{message}")).child(message)
                    })
                    .child_opt(content, |content| content),
            )
            .child_opt(action, |action| action),
            div().absolute().top_1().right_1().child(
                Button::new("notification-close")
                    .ghost_xs()
                    .icon(IconName::Close)
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.dismiss(window, cx);
                    })),
            ),
            ..cover
        )
        .into_any_element()
    }
}

fn toast_manager(compact: bool) -> ToastManager<NotificationId, Entity<Notification>> {
    let sonner = ToastMotion::sonner();
    ToastManager::new(ToastMotion {
        duration: if compact { STEP } else { sonner.duration },
        exit_duration: STEP,
        ..sonner
    })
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

pub(crate) struct NotificationList {
    manager: ToastManager<NotificationId, Entity<Notification>>,
    stack_state: ToastStackState,
    compact: bool,
    focus_handle: FocusHandle,
    subscriptions: HashMap<NotificationId, Subscription>,
    ticking: bool,
}

impl NotificationList {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            manager: toast_manager(false),
            stack_state: ToastStackState::default(),
            compact: false,
            focus_handle: cx.focus_handle().tab_stop(true),
            subscriptions: HashMap::new(),
            ticking: false,
        }
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ticking || !self.changes_with_time(cx) {
            return;
        }
        self.ticking = true;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let ticking = this.update_in(cx, |list, window, cx| {
                    list.advance(window, cx);
                    list.ticking = list.changes_with_time(cx);
                    list.ticking
                });
                if !matches!(ticking, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn changes_with_time(&self, cx: &App) -> bool {
        self.manager.iter().any(|(_, note, status)| {
            status != ToastTransitionStatus::Present || self.compact || note.read(cx).autohide
        })
    }

    pub fn push(&mut self, note: Notification, window: &mut Window, cx: &mut Context<Self>) {
        let compact = crate::window_seam::window_is_compact(window, cx);
        self.sync_layout(compact, cx);
        let id = note.id.clone();
        let existing = self.manager.get(&id).cloned();
        if compact {
            self.manager = toast_manager(true);
            self.subscriptions
                .retain(|kept, _| existing.is_some() && *kept == id);
        }
        let timeout = timeout(&note, compact);
        let entity = match existing {
            Some(entity) => {
                entity.update(cx, |current, cx| {
                    let motion = current.motion.clone();
                    *current = note;
                    current.motion = motion;
                    cx.notify();
                });
                entity
            }
            None => {
                let entity = cx.new(|_| note);
                let dismiss_id = id.clone();
                self.subscriptions.insert(
                    id.clone(),
                    cx.subscribe_in(
                        &entity,
                        window,
                        move |this, _, _: &DismissRequest, window, cx| {
                            this.dismiss(&dismiss_id, window, cx);
                        },
                    ),
                );
                entity
            }
        };
        self.manager.push(
            id,
            entity,
            ToastOptions { timeout },
            cx.background_executor().now(),
        );
        self.tick(window, cx);
        cx.notify();
    }

    fn sync_layout(&mut self, compact: bool, cx: &mut Context<Self>) {
        if self.compact == compact {
            return;
        }
        self.compact = compact;
        let latest = self
            .manager
            .iter()
            .rev()
            .find(|(_, _, status)| *status != ToastTransitionStatus::Ending)
            .map(|(id, note, _)| (id.clone(), note.clone()));
        self.manager = toast_manager(compact);
        self.subscriptions
            .retain(|id, _| latest.as_ref().is_some_and(|(latest, _)| latest == id));
        if let Some((id, note)) = latest {
            let timeout = timeout(note.read(cx), compact);
            self.manager.push(
                id,
                note,
                ToastOptions { timeout },
                cx.background_executor().now(),
            );
        }
    }

    fn dismiss(&mut self, id: &NotificationId, window: &mut Window, cx: &mut Context<Self>) {
        if self.manager.dismiss(id, cx.background_executor().now())
            && let Some(note) = self.manager.get(id)
        {
            note.update(cx, |note, cx| {
                note.transition_status = ToastTransitionStatus::Ending;
                cx.notify();
            });
        }
        self.tick(window, cx);
        cx.notify();
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for id in self.manager.dismiss_all(cx.background_executor().now()) {
            if let Some(note) = self.manager.get(&id) {
                note.update(cx, |note, cx| {
                    note.transition_status = ToastTransitionStatus::Ending;
                    cx.notify();
                });
            }
        }
        if self.focus_handle.contains_focused(window, cx) {
            window.blur(cx);
            crate::shell::return_keyboard(window, cx);
        }
        self.tick(window, cx);
        cx.notify();
    }

    fn clear_button(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let several = self
            .manager
            .iter()
            .filter(|(_, _, status)| *status != ToastTransitionStatus::Ending)
            .nth(1)
            .is_some();
        let presence = crate::motion::appear(
            "clear-notifications-presence",
            several && self.stack_state.is_expanded(),
            window,
            cx,
        );
        presence.should_render().then(|| {
            h_flex()
                .justify_end()
                .text_body(false, cx)
                .opacity(presence.progress)
                .child(
                    crate::material::raised(div())
                        .occlude()
                        .rounded_full()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().popover)
                        .shadow_lg()
                        .child(
                            Button::new("clear-notifications")
                                .dbg("clear-notifications")
                                .ghost_sm()
                                .rounded(px(12.))
                                .label(tr!("toast.clear_all"))
                                .click(cx, |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.clear(window, cx);
                                }),
                        ),
                )
                .into_any_element()
        })
    }

    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let changes = self.manager.advance(
            cx.background_executor().now(),
            !crate::window_seam::window_is_compact(window, cx)
                && (self.stack_state.is_expanded() || !window.is_window_active()),
        );
        for id in changes.presented {
            if let Some(note) = self.manager.get(&id) {
                note.update(cx, |note, cx| {
                    note.transition_status = ToastTransitionStatus::Present;
                    cx.notify();
                });
            }
        }
        for id in changes.ending {
            if let Some(note) = self.manager.get(&id) {
                note.update(cx, |note, cx| {
                    note.transition_status = ToastTransitionStatus::Ending;
                    cx.notify();
                });
            }
        }
        for (id, note) in changes.removed {
            self.subscriptions.remove(&id);
            note.update(cx, |_, cx| cx.emit(DismissEvent));
        }
        if changes.changed {
            cx.notify();
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.manager.is_empty()
    }

    pub fn contains(&self, id: &NotificationId) -> bool {
        self.manager
            .iter()
            .any(|(known, _, status)| known == id && status != ToastTransitionStatus::Ending)
    }

    pub fn contains_type(&self, kind: TypeId) -> bool {
        self.manager.iter().any(|(id, _, status)| {
            status != ToastTransitionStatus::Ending
                && matches!(
                    id,
                    NotificationId::Type(value) | NotificationId::Key(value, _) if *value == kind
                )
        })
    }

    pub fn close(
        &mut self,
        id: impl Into<NotificationId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss(&id.into(), window, cx);
    }
    pub fn close_by_type(&mut self, kind: TypeId, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self
            .manager
            .iter()
            .filter_map(|(id, _, _)| match id {
                NotificationId::Type(value) | NotificationId::Key(value, _) if *value == kind => {
                    Some(id.clone())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        for id in ids {
            self.dismiss(&id, window, cx);
        }
    }
}

impl Render for NotificationList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = crate::window_seam::window_is_compact(window, cx);
        self.sync_layout(compact, cx);
        self.tick(window, cx);
        if compact {
            return div()
                .max_w_full()
                .children(
                    self.manager
                        .iter()
                        .next_back()
                        .map(|(_, note, _)| note.clone()),
                )
                .into_any_element();
        }
        let clear = self.clear_button(window, cx);
        let items = self
            .manager
            .visible(5)
            .map(|(id, note, _)| (id.clone(), note.clone()))
            .collect::<Vec<_>>();
        items
            .into_iter()
            .fold(
                ToastStack::new("notification-list", self.stack_state.clone())
                    .when_some(clear, |stack, clear| {
                        stack.item("clear-notifications-item", clear)
                    }),
                |stack, (id, note)| stack.item(format!("{id:?}"), note),
            )
            .focus_handle(self.focus_handle.clone())
            .w(DEFAULT_WIDTH)
            .max_h(window.viewport_size().height)
            .into_any_element()
    }
}
