mod dialog;
mod notification;
mod tooltip;

pub(crate) use dialog::DIALOG_LIST_HEIGHT;
pub use dialog::{AlertDialog, ConfirmSpec, Dialog, DialogActions, DialogButtons, DialogContent};
pub use notification::{Notification, NotificationType};
pub(crate) use tooltip::{TooltipBuilder, TooltipHost, TooltipOwner};

use crate::dsl::StyledUiExt as _;
use std::rc::Rc;

use crate::scene::{
    Block, Build as _, Component, Container as _, Decorate as _, Interactive as _, IntoWidget,
    ViewKey, Widget, block,
};
use crate::session::{ClientUi, Model, ModelCx, Surface, WeakModel};

use crate::theme::ActiveTheme as _;
pub(crate) use dialog::PageDialog;
use dialog::{ActiveDialog, DialogFocus};
use notification::NotificationList;

use crate::motion::drag_ghost::DragGhosts;
pub(crate) use fuju::Side as Placement;

pub struct Root {
    content: Box<dyn Fn() -> Widget>,
    overlays: Model<Overlays>,
    tips: Model<TooltipHost>,
    ghosts: Model<DragGhosts>,
}

impl Root {
    pub fn new<T: Component>(
        content: Model<T>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let overlays = cx.model(|cx| Overlays::new(window, cx));
        let tips = cx.model(|cx| TooltipHost::new(window, cx));
        let ghosts = cx.model(|cx| DragGhosts::new(window, cx));
        cx.set_global(overlays.downgrade());
        cx.set_global(tips.downgrade());
        Self {
            content: Box::new(move || content.clone().widget()),
            overlays,
            tips,
            ghosts,
        }
    }
}

impl Component for Root {
    fn view(&mut self, _: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let mut surface = block()
            .fill()
            .background(crate::material::canvas(cx))
            .fg(cx)
            .font_family(cx.theme().font_family.clone());
        surface.style().text.fallbacks = Some(crate::i18n::cjk_font_fallbacks());
        surface
            .on_input(true, hide_tooltip)
            .child((self.content)())
            .child(self.overlays.clone())
            .child(self.tips.clone())
            .child(self.ghosts.clone())
    }
}

fn hide_tooltip(event: &fuju::Event, _: fuju::EventInfo, window: &mut Surface, cx: &mut ClientUi) {
    if matches!(
        event,
        fuju::Event::PointerDown { .. }
            | fuju::Event::Scroll { .. }
            | fuju::Event::Touch {
                phase: fuju::Touch::Start,
                ..
            }
    ) && let Some(tips) = TooltipHost::of(window, cx)
    {
        tips.update(cx, |host, cx| host.hide(cx));
    }
}

pub(crate) fn floating(mode: fuju::PopupMode, placement: fuju::Placement) -> fuju::PopupOptions {
    fuju::PopupOptions {
        mode,
        placement,
        dismiss_on_escape: false,
        dismiss_on_outside: false,
        ..Default::default()
    }
}

pub(crate) fn modal(
    focus: crate::session::Focus,
    enabled: bool,
    close_backdrop: Option<SheetClose>,
    close: SheetClose,
    backdrop: Block,
    panel: impl IntoWidget,
) -> Block {
    block()
        .fill()
        .popup(floating(
            if enabled {
                fuju::PopupMode::Modal
            } else {
                fuju::PopupMode::Passive
            },
            fuju::Placement::At(fuju::Point::ZERO),
        ))
        .focus_target(&focus)
        .on_input(true, hide_tooltip)
        .on_cancel(move |w, cx| close(w, cx))
        .map_view(crate::shell::AppShell::swipe_back_stack)
        .child(
            backdrop.when_some(close_backdrop.clone(), |backdrop, dismiss| {
                backdrop
                    .on_input(false, |event, _, _, cx| {
                        if matches!(event, fuju::Event::Pan { .. }) {
                            cx.stop_propagation();
                        }
                    })
                    .on_activate(move |_, w, cx| dismiss(w, cx))
            }),
        )
        .child(panel.widget().decorate(move |panel, _, _| {
            panel.on_press_outside(move |event, w, cx| {
                if event.pointer == fuju::PointerKind::Touch {
                    return;
                }
                if event.button == fuju::Button::Primary
                    && let Some(dismiss) = &close_backdrop
                {
                    dismiss(w, cx);
                }
                dismiss_outside(w, cx);
            })
        }))
}

pub(crate) fn dismiss_outside(window: &mut Surface, cx: &mut ClientUi) {
    window.prevent_default();
    cx.stop_propagation();
}

pub(crate) struct Overlays {
    dialogs: Vec<ActiveDialog>,
    next_dialog_id: usize,
    sheets: Vec<crate::session::WeakModel<SheetBack>>,
    notifications: Model<NotificationList>,
    toast_place: crate::motion::reflow::ReflowState,
}

impl Overlays {
    fn new(_: &mut Surface, cx: &mut ModelCx<Self>) -> Self {
        Self {
            dialogs: Vec::new(),
            next_dialog_id: 0,
            sheets: Vec::new(),
            notifications: cx.model(NotificationList::new),
            toast_place: Default::default(),
        }
    }

    fn update<R: Default>(
        window: &mut Surface,
        cx: &mut ClientUi,
        f: impl FnOnce(&mut Self, &mut Surface, &mut ModelCx<Self>) -> R,
    ) -> R {
        let overlays = cx.global::<WeakModel<Overlays>>().clone();
        overlays
            .update(cx, |overlays, cx| f(overlays, window, cx))
            .unwrap_or_default()
    }

    fn close_dialog(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if let Some(dialog) = self.dialogs.iter_mut().rev().find(|dialog| !dialog.closing) {
            dialog.closing = true;
            dialog.focus.restore(window, cx);
            cx.changed();
        }
    }

    fn close_all_dialogs(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let previous = self
            .dialogs
            .iter()
            .find(|dialog| !dialog.closing)
            .and_then(|dialog| dialog.focus.previous.clone())
            .and_then(|focus| focus.upgrade());
        let focused = self
            .dialogs
            .iter()
            .any(|dialog| dialog.focus.handle.contains_focused(window, cx));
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
        cx.changed();
    }

    fn open_dialogs(&self) -> usize {
        self.dialogs.iter().filter(|dialog| !dialog.closing).count()
    }
}

impl Component for Overlays {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let mut samples = self
            .dialogs
            .iter()
            .map(|active| {
                crate::motion::appear(
                    ViewKey::from(("tcode-dialog", active.id)),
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
                block().id(("tcode-dialog-slot", active.id)).child(
                    (active.builder)(Dialog::new(cx), window, cx)
                        .layer(active.layer, topmost == Some(index))
                        .focus_handle(active.focus.handle.clone())
                        .presence(presence),
                )
            })
            .collect::<Vec<_>>();

        let compact = crate::window_seam::window_is_compact(window, cx);
        let seam = crate::window_seam::content_insets_gliding("overlay-seam", None, window, cx);
        let inset = crate::material::COMPACT_PAGE_INSET;
        let place = self.toast_place.scope(u64::from(compact)).in_window();
        let toasts = block()
            .absolute()
            .when(compact, |el| {
                el.left(seam.left + inset)
                    .right(seam.right + inset)
                    .bottom(seam.bottom + inset)
                    .horizontal()
                    .justify_center()
            })
            .when(!compact, |el| {
                el.top(0.0)
                    .right(0.0)
                    .margin_top(seam.top + inset)
                    .margin_right(seam.right + inset)
            });
        #[cfg(all(
            preview_backend,
            not(any(target_os = "windows", target_os = "android"))
        ))]
        let toasts = toasts
            .on_layout(|bounds, _, cx| crate::preview_panel::document::notice_bounds(bounds, cx));
        let toasts = if self.notifications.read(cx).is_empty() {
            toasts.child(self.notifications.clone()).widget()
        } else {
            toasts
                .child(place.part("toasts", self.notifications.clone()))
                .widget()
        };
        let root = crate::kids!(block()
            .fill_abs().pointer_events(fuju::PointerEvents::Children), if !dialogs.is_empty() => block()
                        .fill_abs().when(crate::window_seam::is_mobile(cx), |el| el.intercept_pointer())
                        .pad_top(seam.top)
                        .pad_bottom(seam.bottom)
                        .pad_left(seam.left)
                        .pad_right(seam.right)
                        .children(dialogs), toasts);
        place.render(root)
    }
}

fn open_notification_dialog(note: Model<Notification>, window: &mut Surface, cx: &mut ClientUi) {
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
    fn open_dialog<F>(&mut self, cx: &mut ClientUi, build: F)
    where
        F: Fn(Dialog, &mut Surface, &mut ClientUi) -> Dialog + 'static;
    fn open_entity_dialog<V: Component>(
        &mut self,
        cx: &mut ClientUi,
        entity: Model<V>,
        build: impl Fn(Dialog, Model<V>, &mut Surface, &mut ClientUi) -> Dialog + 'static,
    );
    fn open_sheet_dialog<V: Component>(
        &mut self,
        cx: &mut ClientUi,
        entity: Model<V>,
        build: impl Fn(Dialog, Model<V>, &mut Surface, &mut ClientUi) -> Dialog + 'static,
    );
    fn open_locked_dialog<V: Component>(
        &mut self,
        cx: &mut ClientUi,
        entity: Model<V>,
        is_sending: impl Fn(&V) -> bool + 'static,
        title: impl Fn(&V) -> String + 'static,
    );
    fn open_alert_dialog<F>(&mut self, cx: &mut ClientUi, build: F)
    where
        F: Fn(AlertDialog, &mut Surface, &mut ClientUi) -> AlertDialog + 'static;
    fn confirm_dialog(&mut self, cx: &mut ClientUi, spec: ConfirmSpec);
    fn confirm_destructive(
        &mut self,
        cx: &mut ClientUi,
        title: impl Into<smol_str::SmolStr>,
        description: impl Into<smol_str::SmolStr>,
        ok_text: impl Into<smol_str::SmolStr>,
        cancel_text: Option<smol_str::SmolStr>,
        on_ok: impl Fn(&mut Surface, &mut ClientUi) + 'static,
    );
    fn close_dialog(&mut self, cx: &mut ClientUi);
    fn close_all_dialogs(&mut self, cx: &mut ClientUi);
    fn push_notification(&mut self, note: impl Into<Notification>, cx: &mut ClientUi);
    fn notify_error(&mut self, message: impl Into<smol_str::SmolStr>, cx: &mut ClientUi);
    fn notify_info(&mut self, message: impl Into<smol_str::SmolStr>, cx: &mut ClientUi);
    fn report_err<T: 'static, E: 'static>(
        &mut self,
        task: crate::session::Task<Result<T, E>>,
        format_err: impl FnOnce(E) -> smol_str::SmolStr + 'static,
        cx: &mut ClientUi,
    );
    fn remove_notification<T: Sized + 'static>(&mut self, cx: &mut ClientUi);
    fn remove_notification1<T: Sized + 'static>(
        &mut self,
        key: impl Into<ViewKey>,
        cx: &mut ClientUi,
    );
    fn has_notification<T: Sized + 'static>(&mut self, cx: &mut ClientUi) -> bool;
    fn has_notification1<T: Sized + 'static>(
        &mut self,
        key: impl Into<ViewKey>,
        cx: &mut ClientUi,
    ) -> bool;
}

impl OverlayExt for Surface {
    fn open_dialog<F>(&mut self, cx: &mut ClientUi, build: F)
    where
        F: Fn(Dialog, &mut Surface, &mut ClientUi) -> Dialog + 'static,
    {
        Overlays::update(self, cx, move |host, window, cx| {
            let focus = DialogFocus::take(window, cx);
            let id = host.next_dialog_id;
            host.next_dialog_id += 1;
            let layer = host.open_dialogs();
            host.dialogs.push(ActiveDialog {
                id,
                closing: false,
                layer,
                focus,
                builder: Rc::new(build),
            });
            cx.changed();
        });
    }

    fn open_entity_dialog<V: Component>(
        &mut self,
        cx: &mut ClientUi,
        entity: Model<V>,
        build: impl Fn(Dialog, Model<V>, &mut Surface, &mut ClientUi) -> Dialog + 'static,
    ) {
        self.open_dialog(cx, move |dialog, window, cx| {
            let content = entity.clone();
            let dialog = dialog.content(move |body, _, _| body.child(content.clone()));
            build(dialog, entity.clone(), window, cx)
        });
    }

    fn open_sheet_dialog<V: Component>(
        &mut self,
        cx: &mut ClientUi,
        entity: Model<V>,
        build: impl Fn(Dialog, Model<V>, &mut Surface, &mut ClientUi) -> Dialog + 'static,
    ) {
        self.open_entity_dialog(cx, entity, move |dialog, entity, window, cx| {
            build(dialog.sheet(), entity, window, cx)
        });
    }

    fn open_locked_dialog<V: Component>(
        &mut self,
        cx: &mut ClientUi,
        entity: Model<V>,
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

    fn open_alert_dialog<F>(&mut self, cx: &mut ClientUi, build: F)
    where
        F: Fn(AlertDialog, &mut Surface, &mut ClientUi) -> AlertDialog + 'static,
    {
        self.open_dialog(cx, move |_, window, cx| {
            build(AlertDialog::new(cx), window, cx).build_surface(window, cx)
        });
    }

    fn confirm_dialog(&mut self, cx: &mut ClientUi, spec: ConfirmSpec) {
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
        cx: &mut ClientUi,
        title: impl Into<smol_str::SmolStr>,
        description: impl Into<smol_str::SmolStr>,
        ok_text: impl Into<smol_str::SmolStr>,
        cancel_text: Option<smol_str::SmolStr>,
        on_ok: impl Fn(&mut Surface, &mut ClientUi) + 'static,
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

    fn close_dialog(&mut self, cx: &mut ClientUi) {
        Overlays::update(self, cx, |host, window, cx| host.close_dialog(window, cx));
    }

    fn close_all_dialogs(&mut self, cx: &mut ClientUi) {
        Overlays::update(self, cx, |host, window, cx| {
            host.close_all_dialogs(window, cx)
        });
    }

    fn push_notification(&mut self, note: impl Into<Notification>, cx: &mut ClientUi) {
        let note = note.into();
        Overlays::update(self, cx, |host, window, cx| {
            host.notifications
                .update(cx, |list, cx| list.push(note, window, cx));
        });
    }

    fn notify_error(&mut self, message: impl Into<smol_str::SmolStr>, cx: &mut ClientUi) {
        self.push_notification(Notification::error(message), cx);
    }

    fn notify_info(&mut self, message: impl Into<smol_str::SmolStr>, cx: &mut ClientUi) {
        self.push_notification(Notification::info(message), cx);
    }

    fn report_err<T: 'static, E: 'static>(
        &mut self,
        task: crate::session::Task<Result<T, E>>,
        format_err: impl FnOnce(E) -> smol_str::SmolStr + 'static,
        cx: &mut ClientUi,
    ) {
        self.spawn(cx, async move |cx| {
            if let Err(error) = task.await {
                let message = format_err(error);
                let _ = cx.with_surface(|window, cx| window.notify_error(message, cx));
            }
        })
        .detach();
    }

    fn remove_notification<T: Sized + 'static>(&mut self, cx: &mut ClientUi) {
        Overlays::update(self, cx, |host, window, cx| {
            host.notifications.update(cx, |list, cx| {
                list.close_by_type(std::any::TypeId::of::<T>(), window, cx)
            });
        });
    }

    fn remove_notification1<T: Sized + 'static>(
        &mut self,
        key: impl Into<ViewKey>,
        cx: &mut ClientUi,
    ) {
        let key = key.into();
        Overlays::update(self, cx, |host, window, cx| {
            host.notifications.update(cx, |list, cx| {
                list.close((std::any::TypeId::of::<T>(), key), window, cx)
            });
        });
    }

    fn has_notification<T: Sized + 'static>(&mut self, cx: &mut ClientUi) -> bool {
        Overlays::update(self, cx, |host, _, cx| {
            host.notifications
                .read(cx)
                .contains_type(std::any::TypeId::of::<T>())
        })
    }

    fn has_notification1<T: Sized + 'static>(
        &mut self,
        key: impl Into<ViewKey>,
        cx: &mut ClientUi,
    ) -> bool {
        let id = (std::any::TypeId::of::<T>(), key.into()).into();
        Overlays::update(self, cx, |host, _, cx| {
            host.notifications.read(cx).contains(&id)
        })
    }
}

pub(crate) type SheetClose = Rc<dyn Fn(&mut Surface, &mut ClientUi)>;

pub(crate) struct SheetBack {
    pub focus: crate::session::Focus,
    pub open: bool,
    pub dragging: bool,
    pub progress: f32,
    pub height: f32,
    pub close: SheetClose,
    pub parent: crate::session::ModelId,
}

pub(crate) fn bind_sheet(
    id: ViewKey,
    focus: crate::session::Focus,
    open: bool,
    close: impl Fn(&mut Surface, &mut ClientUi) + 'static,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Model<SheetBack> {
    let parent = window.current_view();
    let state = window.local((id, "edge-back"), cx, |_, _| SheetBack {
        focus: focus.clone(),
        open,
        dragging: false,
        progress: 0.,
        height: 0.,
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
    if let Some(overlays) = cx
        .try_global::<WeakModel<Overlays>>()
        .and_then(WeakModel::upgrade)
    {
        overlays.update(cx, |overlays, _| {
            overlays.sheets.retain(|sheet| sheet.upgrade().is_some());
            if !overlays
                .sheets
                .iter()
                .any(|sheet| *sheet == state.downgrade())
            {
                overlays.sheets.push(state.downgrade());
            }
        });
    }
    state
}

pub(crate) fn sheet_max_height(insets: &fuju::Edges, window: &Surface) -> f32 {
    (window.viewport_size().height
        - insets.top
        - (crate::window_caption::CAPTION_STRIP_HEIGHT)
        - insets.bottom)
        .max(0.)
}

pub(crate) fn sheet_anchor(
    binding: Model<SheetBack>,
    drag_progress: f32,
    presence: f32,
    window: &Surface,
    cx: &ClientUi,
) -> crate::scene::Block {
    let sheet = binding.read(cx);
    let lowered = if sheet.open {
        drag_progress
    } else {
        drag_progress.max(1. - presence)
    };
    let offset = crate::edge_back::BackProgress::offset(lowered, sheet.height);
    block()
        .absolute()
        .left(0.0)
        .bottom(-offset)
        .width(window.viewport_size().width)
        .on_children_layout(move |bounds, _, cx| {
            if let Some(bounds) = bounds.first() {
                binding.update(cx, |binding, _| binding.height = bounds.height);
            }
        })
}

pub(crate) fn dialog_open(_window: &Surface, cx: &ClientUi) -> bool {
    cx.try_global::<WeakModel<Overlays>>()
        .and_then(WeakModel::upgrade)
        .is_some_and(|overlays| overlays.read(cx).open_dialogs() > 0)
}

pub(crate) fn active_sheet(window: &Surface, cx: &ClientUi) -> Option<Model<SheetBack>> {
    let overlays = cx.try_global::<WeakModel<Overlays>>()?.upgrade()?;
    overlays
        .read(cx)
        .sheets
        .iter()
        .rev()
        .filter_map(|sheet| sheet.upgrade())
        .find(|sheet| {
            let sheet = sheet.read(cx);
            sheet.open && sheet.focus.contains_focused(window, cx)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_client::{ScriptedHost, open_empty_root, project_at};
    use crate::test_frames::Driver;
    use crate::test_frames::{draw, draw_settled, resize};
    use tcode_protocol::{Command, CommandResponse, Query, QueryResponse};

    fn overlays(root: &Model<crate::overlay::Root>, cx: &mut Driver) -> Model<Overlays> {
        root.read_with(cx, |root, _| root.overlays.clone())
    }

    fn body_window(cx: &mut Driver) -> (Model<crate::overlay::Root>, &mut Driver) {
        cx.with_client(crate::test_client::init);
        cx.with_client(crate::window_seam::force_mobile_layout);
        open_empty_root(cx)
    }

    fn answer_listings(host: &ScriptedHost, cx: &mut Driver) {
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
                cx.flush();
            }
        }
    }

    fn project_dialog_enter(cx: &mut Driver, kind: &str, invalid: bool) {
        let host = ScriptedHost::manual(crate::store::WorkspaceAttachment::Local, cx);
        let seed = |cx: &mut Driver| {
            host.seed_index(
                vec![project_at("project", std::path::Path::new("/host/project"))],
                vec![],
            );
            host.poll();
            cx.flush();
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
        cx.keys("tab");
        cx.keys(if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        });
        cx.type_text(if invalid {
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
        cx.keys("enter");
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
            cx.keys("enter");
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
        cx.flush();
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
        cx: &mut Driver,
    ) -> &mut Driver {
        let (_root, cx) = body_window(cx);
        resize(cx, width, 800.);
        cx.update(|window, cx| {
            window.open_dialog(cx, move |dialog, _, _| {
                let (vetoes, closed) = (vetoes.clone(), closed.clone());
                dialog
                    .sheet()
                    .title("Connect")
                    .child(block().test_id(|| "form".into()).height(120.))
                    .on_cancel(move |_, _, _| !vetoes.get())
                    .on_close(move |_, _, _| closed.set(closed.get() + 1))
            });
        });
        draw_settled(cx);
        cx
    }

    #[test]
    fn a_sheet_dialog_closes_as_a_dialog_does() {
        let cx = &mut crate::test_frames::Driver::new();
        let vetoes = Rc::new(std::cell::Cell::new(true));
        let closed = Rc::new(std::cell::Cell::new(0));
        let cx = open_sheet(vetoes.clone(), closed.clone(), 390., cx);
        let backdrop = fuju::Point::new(195., 20.);

        cx.click_at(backdrop, Default::default());
        draw_settled(cx);
        assert!(cx.bounds("dialog-sheet").is_some());
        assert_eq!(closed.get(), 0);

        vetoes.set(false);
        cx.click_at(backdrop, Default::default());
        draw_settled(cx);
        assert!(cx.bounds("dialog-sheet").is_none());
        assert_eq!(closed.get(), 1);
    }

    #[test]
    fn a_dialog_leaves_enter_to_the_control_with_the_keyboard() {
        let cx = &mut crate::test_frames::Driver::new();
        use crate::widgets::{
            Button,
            input::{Input, InputState},
        };

        cx.with_client(crate::test_client::init);
        let (root, cx) = open_empty_root(cx);
        let applied = Rc::new(std::cell::Cell::new(false));
        let field = cx.update(|window, cx| {
            let field = cx.model(|cx| InputState::new(window, cx));
            let (input, apply) = (field.clone(), applied.clone());
            window.open_dialog(cx, move |dialog, _, _| {
                let apply = apply.clone();
                dialog.child(Input::new(&input)).child(
                    Button::new("apply")
                        .label("Apply")
                        .on_activate(move |_, _, _| apply.set(true)),
                )
            });
            field.update(cx, |field, cx| field.focus(window, cx));
            field
        });
        draw(cx);
        let enter = |cx: &mut Driver| {
            cx.keys("enter");
            draw(cx);
        };

        cx.type_text("typed");
        enter(cx);
        assert_eq!(
            overlays(&root, cx).read_with(cx, |h, _| h.open_dialogs()),
            1,
            "Enter must not close a dialog over what was typed in it"
        );
        field.read_with(cx, |field, _| assert_eq!(field.value(), "typed"));

        cx.keys("tab");
        enter(cx);
        assert!(
            applied.get(),
            "Enter must press the button with the keyboard"
        );
    }

    #[test]
    fn project_dialog_enter_cases() {
        let cx = &mut crate::test_frames::Driver::new();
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
