mod dialog;
mod notification;
mod tooltip;

pub(crate) use dialog::DIALOG_LIST_HEIGHT;
pub use dialog::{AlertDialog, ConfirmSpec, Dialog, DialogActions, DialogButtons, DialogContent};
#[cfg(test)]
pub(crate) use notification::AnonymousNotification;
pub use notification::{Notification, NotificationType};
pub(crate) use tooltip::{TooltipBuilder, TooltipHost, TooltipOwner};

use crate::dsl::StyledUiExt as _;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Div, ElementId, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Refineable as _, Render, Stateful, StyleRefinement, Styled as _, Window,
    div, prelude::FluentBuilder as _, px,
};

use crate::theme::ActiveTheme as _;
use dialog::ActiveDialog;
use notification::NotificationList;

#[derive(Clone, Default)]
pub(crate) struct OutsideDismissal(Rc<std::cell::Cell<bool>>);

impl OutsideDismissal {
    pub(crate) fn new(id: ElementId, window: &mut Window, cx: &mut App) -> Self {
        window
            .use_keyed_state((id, "outside-dismissal"), cx, |_, _| Self::default())
            .read(cx)
            .clone()
    }

    pub(crate) fn dismissed(&self) {
        self.0.set(true);
    }

    pub(crate) fn consume(&self, window: &mut Window, cx: &mut App) {
        self.dismissed();
        window.prevent_default();
        cx.stop_propagation();
    }

    pub(crate) fn release_listener(&self) -> impl IntoElement {
        let armed = self.0.clone();
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let disarm = armed.clone();
                window.on_mouse_event(move |_: &gpui::MouseDownEvent, phase, _, _| {
                    if phase.capture() {
                        disarm.set(false);
                    }
                });
                window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, window, cx| {
                    if phase.capture() && armed.replace(false) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }
}

pub(crate) struct Overlays {
    dialogs: Vec<ActiveDialog>,
    next_dialog_id: usize,
    sheets: Vec<gpui::WeakEntity<SheetBack>>,
    notifications: Entity<NotificationList>,
    toast_place: crate::motion::reflow::ReflowState,
}

pub(crate) fn init(cx: &mut App) {
    gpui_base::Root::register_plugin(cx, Overlays::new);
    gpui_base::Root::register_plugin(cx, TooltipHost::new);
}

impl Overlays {
    fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            dialogs: Vec::new(),
            next_dialog_id: 0,
            sheets: Vec::new(),
            notifications: cx.new(NotificationList::new),
            toast_place: Default::default(),
        }
    }

    fn update<R>(
        window: &mut Window,
        cx: &mut App,
        f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) -> R,
    ) -> R {
        let overlays = gpui_base::Root::read(window, cx)
            .plugin::<Self>()
            .expect("tcode_ui::overlay::init must run before the window opens");
        overlays.update(cx, |overlays, cx| f(overlays, window, cx))
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self.dialogs.iter_mut().rev().find(|dialog| !dialog.closing) {
            dialog.closing = true;
            if dialog.focus_handle.contains_focused(window, cx) {
                match dialog
                    .previous_focus_handle
                    .as_ref()
                    .and_then(|focus| focus.upgrade())
                {
                    Some(previous) => previous.focus(window, cx),
                    None => {
                        window.blur(cx);
                        crate::shell::return_keyboard(window, cx);
                    }
                }
            }
            cx.notify();
        }
    }

    fn close_all_dialogs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self
            .dialogs
            .iter()
            .find(|dialog| !dialog.closing)
            .and_then(|dialog| dialog.previous_focus_handle.clone())
            .and_then(|focus| focus.upgrade());
        let focused = self
            .dialogs
            .iter()
            .any(|dialog| dialog.focus_handle.contains_focused(window, cx));
        for dialog in &mut self.dialogs {
            dialog.closing = true;
        }
        match previous {
            Some(previous) => previous.focus(window, cx),
            None if focused => {
                window.blur(cx);
                crate::shell::return_keyboard(window, cx);
            }
            None => {}
        }
        cx.notify();
    }

    fn open_dialogs(&self) -> usize {
        self.dialogs.iter().filter(|dialog| !dialog.closing).count()
    }
}

impl gpui_base::RootPlugin for Overlays {
    fn style(&self, surface: &mut Stateful<Div>, _window: &mut Window, cx: &mut App) {
        surface.style().refine(
            &StyleRefinement::default()
                .bg(crate::material::canvas(cx))
                .fg(cx)
                .font_family(cx.theme().font_family.clone()),
        );
        surface.text_style().font_fallbacks = crate::i18n::cjk_font_fallbacks();
        crate::i18n::fetch_locale_font(cx);
    }
}

impl Render for Overlays {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut samples = self
            .dialogs
            .iter()
            .map(|active| {
                crate::motion::appear(
                    ElementId::from(("tcode-dialog", active.id)),
                    !active.closing,
                    window,
                    cx,
                )
            })
            .collect::<Vec<_>>()
            .into_iter();
        let mut presences = Vec::with_capacity(self.dialogs.len());
        self.dialogs.retain(|_| {
            let sample = samples.next().expect("one sample per dialog");
            let keep = sample.should_render();
            if keep {
                presences.push(sample);
            }
            keep
        });
        let topmost = self.dialogs.iter().rposition(|active| !active.closing);
        let dialogs = self
            .dialogs
            .iter()
            .zip(presences)
            .enumerate()
            .map(|(index, (active, presence))| {
                div().id(("tcode-dialog-slot", active.id)).child(
                    (active.builder)(Dialog::new(cx), window, cx)
                        .layer(active.layer, topmost == Some(index))
                        .focus_handle(active.focus_handle.clone())
                        .presence(presence),
                )
            })
            .collect::<Vec<_>>();

        let compact = crate::window_seam::window_is_compact(window, cx);
        let seam = crate::window_seam::content_insets_gliding("overlay-seam", None, window, cx);
        let inset = px(crate::material::COMPACT_PAGE_INSET);
        let place = self.toast_place.scope(u64::from(compact)).in_window();
        let toasts = div()
            .absolute()
            .when(compact, |el| {
                el.left(seam.left + inset)
                    .right(seam.right + inset)
                    .bottom(seam.bottom + inset)
                    .flex()
                    .justify_center()
            })
            .when(!compact, |el| {
                el.top_0()
                    .right_0()
                    .mt(seam.top + inset)
                    .mr(seam.right + inset)
            });
        let toasts = if self.notifications.read(cx).is_empty() {
            toasts.child(self.notifications.clone()).into_any_element()
        } else {
            gpui::deferred(toasts.child(place.part("toasts", self.notifications.clone())))
                .into_any_element()
        };
        let root = crate::kids!(div()
            .fill_abs(), if !dialogs.is_empty() => div()
                        .fill_abs()
                        .when(crate::window_seam::is_mobile(cx), |el| el.occlude())
                        .pt(seam.top)
                        .pb(seam.bottom)
                        .pl(seam.left)
                        .pr(seam.right)
                        .children(dialogs)
                        .child(crate::scroll::still_surface()), toasts);
        place.render(root)
    }
}

fn open_notification_dialog(note: Entity<Notification>, window: &mut Window, cx: &mut App) {
    let title = note.read(cx).dialog_title();
    window.open_dialog(cx, move |dialog, _, _| {
        let note = note.clone();
        dialog
            .when_some(title.clone(), |dialog, title| dialog.title(title))
            .content(move |content, window, cx| {
                content.child(note.update(cx, |note, cx| note.dialog_content(window, cx)))
            })
    });
}

pub trait OverlayExt {
    fn open_dialog<F>(&mut self, cx: &mut App, build: F)
    where
        F: Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static;
    fn open_entity_dialog<V: Render>(
        &mut self,
        cx: &mut App,
        entity: Entity<V>,
        build: impl Fn(Dialog, Entity<V>, &mut Window, &mut App) -> Dialog + 'static,
    );
    fn open_sheet_dialog<V: Render>(
        &mut self,
        cx: &mut App,
        entity: Entity<V>,
        build: impl Fn(Dialog, Entity<V>, &mut Window, &mut App) -> Dialog + 'static,
    );
    fn open_locked_dialog<V: Render>(
        &mut self,
        cx: &mut App,
        entity: Entity<V>,
        is_sending: impl Fn(&V) -> bool + 'static,
        title: impl Fn(&V) -> String + 'static,
    );
    fn open_alert_dialog<F>(&mut self, cx: &mut App, build: F)
    where
        F: Fn(AlertDialog, &mut Window, &mut App) -> AlertDialog + 'static;
    fn confirm_dialog(&mut self, cx: &mut App, spec: ConfirmSpec);
    fn confirm_destructive(
        &mut self,
        cx: &mut App,
        title: impl Into<gpui::SharedString>,
        description: impl Into<gpui::SharedString>,
        ok_text: impl Into<gpui::SharedString>,
        cancel_text: Option<gpui::SharedString>,
        on_ok: impl Fn(&mut Window, &mut App) + 'static,
    );
    fn close_dialog(&mut self, cx: &mut App);
    fn close_all_dialogs(&mut self, cx: &mut App);
    fn push_notification(&mut self, note: impl Into<Notification>, cx: &mut App);
    fn notify_error(&mut self, message: impl Into<gpui::SharedString>, cx: &mut App);
    fn notify_info(&mut self, message: impl Into<gpui::SharedString>, cx: &mut App);
    fn report_err<T: 'static, E: 'static>(
        &mut self,
        task: gpui::Task<Result<T, E>>,
        format_err: impl FnOnce(E) -> gpui::SharedString + 'static,
        cx: &mut App,
    );
    fn remove_notification<T: Sized + 'static>(&mut self, cx: &mut App);
    fn remove_notification1<T: Sized + 'static>(&mut self, key: impl Into<ElementId>, cx: &mut App);
    fn has_notification<T: Sized + 'static>(&mut self, cx: &mut App) -> bool;
    fn has_notification1<T: Sized + 'static>(
        &mut self,
        key: impl Into<ElementId>,
        cx: &mut App,
    ) -> bool;
}

impl OverlayExt for Window {
    fn open_dialog<F>(&mut self, cx: &mut App, build: F)
    where
        F: Fn(Dialog, &mut Window, &mut App) -> Dialog + 'static,
    {
        Overlays::update(self, cx, move |host, window, cx| {
            let focus_handle = cx.focus_handle();
            let previous_focus_handle = window.focused(cx).map(|focus| focus.downgrade());
            focus_handle.focus(window, cx);
            let id = host.next_dialog_id;
            host.next_dialog_id += 1;
            let layer = host.open_dialogs();
            host.dialogs.push(ActiveDialog {
                id,
                closing: false,
                layer,
                focus_handle,
                previous_focus_handle,
                builder: Rc::new(build),
            });
            cx.notify();
        });
    }

    fn open_entity_dialog<V: Render>(
        &mut self,
        cx: &mut App,
        entity: Entity<V>,
        build: impl Fn(Dialog, Entity<V>, &mut Window, &mut App) -> Dialog + 'static,
    ) {
        self.open_dialog(cx, move |dialog, window, cx| {
            let content = entity.clone();
            let dialog = dialog.content(move |body, _, _| body.child(content.clone()));
            build(dialog, entity.clone(), window, cx)
        });
    }

    fn open_sheet_dialog<V: Render>(
        &mut self,
        cx: &mut App,
        entity: Entity<V>,
        build: impl Fn(Dialog, Entity<V>, &mut Window, &mut App) -> Dialog + 'static,
    ) {
        self.open_entity_dialog(cx, entity, move |dialog, entity, window, cx| {
            build(dialog.sheet(), entity, window, cx)
        });
    }

    fn open_locked_dialog<V: Render>(
        &mut self,
        cx: &mut App,
        entity: Entity<V>,
        is_sending: impl Fn(&V) -> bool + 'static,
        title: impl Fn(&V) -> String + 'static,
    ) {
        self.open_entity_dialog(cx, entity, move |dialog, entity, _, cx| {
            let state = entity.read(cx);
            let sending = is_sending(state);
            dialog
                .title(title(state))
                .keyboard(!sending)
                .close_button(!sending)
                .overlay_closable(!sending)
                .footer(DialogActions::new())
        });
    }

    fn open_alert_dialog<F>(&mut self, cx: &mut App, build: F)
    where
        F: Fn(AlertDialog, &mut Window, &mut App) -> AlertDialog + 'static,
    {
        self.open_dialog(cx, move |_, window, cx| {
            build(AlertDialog::new(cx), window, cx).build_surface(window, cx)
        });
    }

    fn confirm_dialog(&mut self, cx: &mut App, spec: ConfirmSpec) {
        self.open_alert_dialog(cx, move |mut alert, _, _| {
            let on_ok = spec.on_ok.clone();
            let mut props = DialogButtons::default()
                .ok_variant(spec.ok_variant)
                .ok_text(spec.ok_text.clone())
                .show_cancel(true);
            if let Some(cancel) = &spec.cancel_text {
                props = props.cancel_text(cancel.clone());
            }
            if let Some(desc) = &spec.description {
                alert = alert.description(desc.clone());
            }
            alert = alert
                .title(spec.title.clone())
                .button_props(props)
                .on_ok(move |_, window, cx| on_ok(window, cx));
            if let Some(on_cancel) = &spec.on_cancel {
                let on_cancel = on_cancel.clone();
                alert = alert.on_cancel(move |_, window, cx| on_cancel(window, cx));
            }
            alert
        });
    }

    fn confirm_destructive(
        &mut self,
        cx: &mut App,
        title: impl Into<gpui::SharedString>,
        description: impl Into<gpui::SharedString>,
        ok_text: impl Into<gpui::SharedString>,
        cancel_text: Option<gpui::SharedString>,
        on_ok: impl Fn(&mut Window, &mut App) + 'static,
    ) {
        let mut spec = ConfirmSpec::new(title, description, ok_text, move |window, cx| {
            on_ok(window, cx);
            true
        })
        .danger();
        if let Some(cancel) = cancel_text {
            spec = spec.cancel_text(cancel);
        }
        self.confirm_dialog(cx, spec);
    }

    fn close_dialog(&mut self, cx: &mut App) {
        Overlays::update(self, cx, |host, window, cx| host.close_dialog(window, cx));
    }

    fn close_all_dialogs(&mut self, cx: &mut App) {
        Overlays::update(self, cx, |host, window, cx| {
            host.close_all_dialogs(window, cx)
        });
    }

    fn push_notification(&mut self, note: impl Into<Notification>, cx: &mut App) {
        let note = note.into();
        Overlays::update(self, cx, |host, window, cx| {
            host.notifications
                .update(cx, |list, cx| list.push(note, window, cx));
        });
    }

    fn notify_error(&mut self, message: impl Into<gpui::SharedString>, cx: &mut App) {
        self.push_notification(Notification::error(message), cx);
    }

    fn notify_info(&mut self, message: impl Into<gpui::SharedString>, cx: &mut App) {
        self.push_notification(Notification::info(message), cx);
    }

    fn report_err<T: 'static, E: 'static>(
        &mut self,
        task: gpui::Task<Result<T, E>>,
        format_err: impl FnOnce(E) -> gpui::SharedString + 'static,
        cx: &mut App,
    ) {
        self.spawn(cx, async move |cx| {
            if let Err(error) = task.await {
                let message = format_err(error);
                let _ = cx.update(|window, cx| window.notify_error(message, cx));
            }
        })
        .detach();
    }

    fn remove_notification<T: Sized + 'static>(&mut self, cx: &mut App) {
        Overlays::update(self, cx, |host, window, cx| {
            host.notifications.update(cx, |list, cx| {
                list.close_by_type(std::any::TypeId::of::<T>(), window, cx)
            });
        });
    }

    fn remove_notification1<T: Sized + 'static>(
        &mut self,
        key: impl Into<ElementId>,
        cx: &mut App,
    ) {
        let key = key.into();
        Overlays::update(self, cx, |host, window, cx| {
            host.notifications.update(cx, |list, cx| {
                list.close((std::any::TypeId::of::<T>(), key), window, cx)
            });
        });
    }

    fn has_notification<T: Sized + 'static>(&mut self, cx: &mut App) -> bool {
        Overlays::update(self, cx, |host, _, cx| {
            host.notifications
                .read(cx)
                .contains_type(std::any::TypeId::of::<T>())
        })
    }

    fn has_notification1<T: Sized + 'static>(
        &mut self,
        key: impl Into<ElementId>,
        cx: &mut App,
    ) -> bool {
        let id = (std::any::TypeId::of::<T>(), key.into()).into();
        Overlays::update(self, cx, |host, _, cx| {
            host.notifications.read(cx).contains(&id)
        })
    }
}

type SheetClose = Rc<dyn Fn(&mut Window, &mut App)>;

pub(crate) struct SheetBack {
    pub focus: gpui::FocusHandle,
    pub open: bool,
    pub dragging: bool,
    pub progress: f32,
    pub height: gpui::Pixels,
    pub close: SheetClose,
    pub parent: gpui::EntityId,
}

pub(crate) fn bind_sheet(
    id: ElementId,
    focus: gpui::FocusHandle,
    open: bool,
    close: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Entity<SheetBack> {
    let parent = window.current_view();
    let state = window.use_keyed_state((id, "edge-back"), cx, |_, _| SheetBack {
        focus: focus.clone(),
        open,
        dragging: false,
        progress: 0.,
        height: gpui::px(0.),
        close: Rc::new(|_, _| {}),
        parent,
    });
    state.update(cx, |state, _| {
        state.focus = focus;
        if open && !state.open {
            state.progress = 0.;
            state.dragging = false;
        }
        state.open = open;
        state.close = Rc::new(close);
        state.parent = parent;
    });
    if let Some(overlays) = window
        .root::<gpui_base::Root>()
        .flatten()
        .and_then(|root| root.read(cx).plugin::<Overlays>())
    {
        overlays.update(cx, |overlays, _| {
            overlays.sheets.retain(|sheet| sheet.upgrade().is_some());
            if !overlays
                .sheets
                .iter()
                .any(|sheet| sheet.entity_id() == state.entity_id())
            {
                overlays.sheets.push(state.downgrade());
            }
        });
    }
    state
}

pub(crate) fn sheet_max_height(
    insets: &gpui::Edges<gpui::Pixels>,
    window: &Window,
) -> gpui::Pixels {
    (window.viewport_size().height
        - insets.top
        - px(crate::window_caption::CAPTION_STRIP_HEIGHT)
        - insets.bottom)
        .max(px(0.))
}

pub(crate) fn sheet_anchor(
    binding: Entity<SheetBack>,
    drag_progress: f32,
    presence: f32,
    window: &Window,
    cx: &App,
) -> gpui::Div {
    let sheet = binding.read(cx);
    let lowered = if sheet.open {
        drag_progress
    } else {
        drag_progress.max(1. - presence)
    };
    let offset = crate::edge_back::BackProgress::offset(lowered, sheet.height);
    div()
        .absolute()
        .left_0()
        .bottom(-offset)
        .w(window.viewport_size().width)
        .on_children_prepainted(move |bounds, _, cx| {
            if let Some(bounds) = bounds.first() {
                binding.update(cx, |binding, _| binding.height = bounds.size.height);
            }
        })
}

pub(crate) fn dialog_open(window: &Window, cx: &App) -> bool {
    window
        .root::<gpui_base::Root>()
        .flatten()
        .and_then(|root| root.read(cx).plugin::<Overlays>())
        .is_some_and(|overlays| overlays.read(cx).open_dialogs() > 0)
}

pub(crate) fn active_sheet(window: &Window, cx: &App) -> Option<Entity<SheetBack>> {
    let trap = gpui_base::active_focus_trap(window, cx)?;
    let overlays = window
        .root::<gpui_base::Root>()
        .flatten()?
        .read(cx)
        .plugin::<Overlays>()?;
    overlays
        .read(cx)
        .sheets
        .iter()
        .rev()
        .filter_map(|sheet| sheet.upgrade())
        .find(|sheet| {
            let sheet = sheet.read(cx);
            sheet.open && sheet.focus == trap
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_client::{ScriptedHost, open_empty_root, project_at};
    use crate::test_frames::{draw, draw_settled, resize};
    use gpui::{TestAppContext, VisualTestContext};
    use tcode_protocol::{Command, CommandResponse, Query, QueryResponse};

    fn overlays(root: &Entity<gpui_base::Root>, cx: &mut VisualTestContext) -> Entity<Overlays> {
        root.read_with(cx, |root, _| root.plugin::<Overlays>().unwrap())
    }

    fn body_window(cx: &mut TestAppContext) -> (Entity<gpui_base::Root>, &mut VisualTestContext) {
        cx.update(crate::test_client::init);
        cx.update(crate::window_seam::force_mobile_layout);
        open_empty_root(cx)
    }

    fn answer_listings(host: &ScriptedHost, cx: &mut VisualTestContext) {
        for (id, query) in host.queries() {
            if let Query::BrowseDirectories { path } = query {
                let directory = std::path::PathBuf::from(path.trim_end_matches('/'));
                host.reply_query(
                    id,
                    Ok(QueryResponse::Directories(
                        tcode_protocol::DirectoryListing {
                            parent: directory.parent().map(std::path::Path::to_path_buf),
                            directory,
                            entries: vec![],
                        },
                    )),
                );
                host.poll();
                cx.run_until_parked();
            }
        }
    }

    fn project_dialog_enter(cx: &mut TestAppContext, kind: &str, invalid: bool) {
        let host = ScriptedHost::manual(crate::store::WorkspaceAttachment::Local, cx);
        let seed = |cx: &mut TestAppContext| {
            host.seed_index(
                vec![project_at("project", std::path::Path::new("/host/project"))],
                vec![],
            );
            host.poll();
            cx.run_until_parked();
        };
        if kind == "change" {
            seed(cx);
        }
        let store = host.store.clone();
        let (root, cx) = open_empty_root(cx);
        cx.update(|window, cx| {
            if kind == "change" {
                crate::change_project_root_dialog::open(
                    store.clone(),
                    "project".into(),
                    window,
                    cx,
                );
            } else {
                crate::add_project_dialog::open(store.clone(), window, cx);
            }
        });
        draw(cx);
        cx.simulate_keystrokes("tab");
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        });
        cx.simulate_input(if invalid {
            "   "
        } else if kind == "create" {
            "New project"
        } else {
            "/host/destination"
        });
        if kind == "create" {
            answer_listings(&host, cx);
        }
        host.commands();
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert_eq!(
            overlays(&root, cx).read_with(cx, |h, _| h.open_dialogs()),
            1,
            "Enter must leave the dialog open until the action succeeds"
        );
        let commands = host.commands();
        if invalid {
            assert!(
                commands.is_empty(),
                "an empty path must not send a command: {commands:?}"
            );
            return;
        }
        let expected = match kind {
            "import" => Command::CreateProject {
                root: "/host/destination".into(),
            },
            "create" => Command::CreateNewProject {
                name: "New project".into(),
                parent: None,
            },
            "change" => Command::SetProjectRoot {
                project_id: "project".into(),
                root: "/host/destination".into(),
                move_files: false,
            },
            _ => unreachable!(),
        };
        assert_eq!(
            commands.len(),
            1,
            "Enter must send the primary action: {commands:?}"
        );
        assert_eq!(commands[0].1, expected);
        if kind == "change" {
            cx.simulate_keystrokes("enter");
            assert!(
                host.commands().is_empty(),
                "a busy action must not be sent twice"
            );
        }
        host.ack(
            commands[0].0,
            Ok(if kind == "change" {
                CommandResponse::Unit
            } else {
                CommandResponse::ProjectId(Some("project".into()))
            }),
        );
        host.poll();
        cx.run_until_parked();
        if kind != "change" {
            assert_eq!(
                overlays(&root, cx).read_with(cx, |h, _| h.open_dialogs()),
                1,
                "a new project opens once it appears in the host index"
            );
            seed(cx);
        }
        draw(cx);
        assert_eq!(
            overlays(&root, cx).read_with(cx, |h, _| h.open_dialogs()),
            0,
            "a successful action closes the dialog"
        );
    }

    fn open_sheet(
        vetoes: Rc<std::cell::Cell<bool>>,
        closed: Rc<std::cell::Cell<usize>>,
        width: f32,
        cx: &mut TestAppContext,
    ) -> &mut VisualTestContext {
        let (_root, cx) = body_window(cx);
        resize(cx, width, 800.);
        cx.update(|window, cx| {
            window.open_dialog(cx, move |dialog, _, _| {
                let (vetoes, closed) = (vetoes.clone(), closed.clone());
                dialog
                    .sheet()
                    .title("Connect")
                    .child(div().debug_selector(|| "form".into()).h(px(120.)))
                    .on_cancel(move |_, _, _| !vetoes.get())
                    .on_close(move |_, _, _| closed.set(closed.get() + 1))
            });
        });
        draw_settled(cx);
        cx
    }

    #[gpui::test]
    fn a_sheet_dialog_closes_as_a_dialog_does(cx: &mut TestAppContext) {
        let vetoes = Rc::new(std::cell::Cell::new(true));
        let closed = Rc::new(std::cell::Cell::new(0));
        let cx = open_sheet(vetoes.clone(), closed.clone(), 390., cx);
        let backdrop = gpui::point(px(195.), px(20.));

        cx.simulate_click(backdrop, Default::default());
        draw_settled(cx);
        assert!(cx.debug_bounds("dialog-sheet").is_some());
        assert_eq!(closed.get(), 0);

        vetoes.set(false);
        cx.simulate_click(backdrop, Default::default());
        draw_settled(cx);
        assert!(cx.debug_bounds("dialog-sheet").is_none());
        assert_eq!(closed.get(), 1);
    }

    #[gpui::test]
    fn a_dialog_leaves_enter_to_the_control_with_the_keyboard(cx: &mut TestAppContext) {
        use crate::widgets::{
            Button,
            input::{Input, InputState},
        };

        cx.update(crate::test_client::init);
        let (root, cx) = open_empty_root(cx);
        let applied = Rc::new(std::cell::Cell::new(false));
        let field = cx.update(|window, cx| {
            let field = cx.new(|cx| InputState::new(window, cx));
            let (input, apply) = (field.clone(), applied.clone());
            window.open_dialog(cx, move |dialog, _, _| {
                let apply = apply.clone();
                dialog.child(Input::new(&input)).child(
                    Button::new("apply")
                        .label("Apply")
                        .on_click(move |_, _, _| apply.set(true)),
                )
            });
            field.update(cx, |field, cx| field.focus(window, cx));
            field
        });
        draw(cx);
        let enter = |cx: &mut VisualTestContext| {
            cx.simulate_keystrokes("enter");
            cx.simulate_event(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse("enter").unwrap(),
            });
            draw(cx);
        };

        cx.simulate_input("typed");
        enter(cx);
        assert_eq!(
            overlays(&root, cx).read_with(cx, |h, _| h.open_dialogs()),
            1,
            "Enter must not close a dialog over what was typed in it"
        );
        field.read_with(cx, |field, _| assert_eq!(field.value(), "typed"));

        cx.simulate_keystrokes("tab");
        enter(cx);
        assert!(
            applied.get(),
            "Enter must press the button with the keyboard"
        );
    }

    #[gpui::test]
    fn project_dialog_enter_cases(cx: &mut TestAppContext) {
        for (kind, invalid) in [
            ("create", false),
            ("change", false),
            ("import", true),
            ("change", true),
        ] {
            project_dialog_enter(cx, kind, invalid);
        }
    }
}
