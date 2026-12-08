use crate::ContextSpawnExt as _;
use crate::dsl::StyledUiExt as _;
use crate::motion::STEP;
use crate::overlay::{DialogActions, OverlayExt as _};
use crate::scroll::AutoscrollTarget as _;
use crate::theme::ActiveTheme as _;
use crate::widgets::button::{Button, ButtonVariants as _};
use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div,
};
use gpui_base::v_flex;
use tcode_protocol::Command;

use crate::store::WorkspaceStore;

pub(crate) struct MoveThreadDialog {
    store: Entity<WorkspaceStore>,
    session_id: String,
    selected: Option<String>,
    busy: bool,
    error: Option<String>,
}

pub(crate) fn open(
    store: Entity<WorkspaceStore>,
    session_id: String,
    window: &mut Window,
    cx: &mut App,
) {
    let dialog = cx.new(|_| MoveThreadDialog {
        store,
        session_id,
        selected: None,
        busy: false,
        error: None,
    });
    window.open_sheet_dialog(cx, dialog, |builder, dialog, _, cx| {
        builder
            .title(crate::tr_s!("sidebar.move_thread_title"))
            .footer(render_footer(&dialog, cx))
    });
}

impl MoveThreadDialog {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project_id) = self.selected.clone().filter(|_| !self.busy) else {
            return;
        };
        self.busy = true;
        self.error = None;
        cx.notify();
        window.refresh();
        let task = self.store.update(cx, |store, cx| {
            store.command(
                Command::MoveSession {
                    session_id: self.session_id.clone(),
                    project_id,
                    cwd: None,
                },
                cx,
            )
        });
        cx.spawn_in_then(window, task, move |dialog, result, window, cx| {
            dialog.busy = false;
            match result {
                Ok(_) => window.close_dialog(cx),
                Err(error) => {
                    window.refresh();
                    dialog.error = Some(crate::tr_s!(
                        "sidebar.move_thread_failed",
                        reason = error.message
                    ));
                    cx.notify();
                }
            }
        });
    }
}

impl Render for MoveThreadDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let current = store
            .thread_meta(&self.session_id)
            .and_then(|meta| meta.project_id.clone());
        let projects: Vec<_> = store
            .projects()
            .into_iter()
            .filter(|project| Some(&project.id) != current.as_ref())
            .collect();
        let projects: Vec<_> = if projects.is_empty() {
            vec![(SharedString::from("move-thread-empty"), None)]
        } else {
            projects
                .into_iter()
                .map(|project| (SharedString::from(project.id.clone()), Some(project)))
                .collect()
        };
        let rows = crate::motion::keyed(
            "move-thread-project-rows",
            projects,
            STEP,
            window,
            cx,
            |_, project, window, cx| {
                let Some(project) = project else {
                    return crate::typography::secondary(
                        crate::tr!("sidebar.move_thread_empty"),
                        false,
                        cx,
                    )
                    .into_any_element();
                };
                let selected = self.selected.as_deref() == Some(project.id.as_str());
                let id = project.id.clone();
                let root = project.root.to_string_lossy().into_owned();
                let fill = crate::motion::step(
                    gpui::ElementId::from(crate::ss!("move-thread-project-fill-{}", project.id)),
                    if selected {
                        cx.theme().list_active
                    } else {
                        cx.theme().list_active.opacity(0.)
                    },
                    window,
                    cx,
                );
                div()
                    .w_full()
                    .pt_0p5()
                    .child(
                        crate::material::menu_item_frame(
                            false,
                            crate::material::ItemFill::Hover,
                            cx,
                        )
                        .id(crate::ss!("move-thread-project-{}", project.id))
                        .role(gpui::Role::ListBoxOption)
                        .aria_label(format!("{}: {root}", project.name))
                        .aria_selected(selected)
                        .w_full()
                        .cursor_pointer()
                        .bg(fill)
                        .on_click(cx.listener(move |dialog, _, window, cx| {
                            dialog.selected = Some(id.clone());
                            dialog.error = None;
                            cx.notify();
                            window.refresh();
                        }))
                        .child(
                            v_flex()
                                .grow_min()
                                .child(crate::fade_body(project.name.clone(), false, cx))
                                .child(crate::fade_secondary(root, false, cx)),
                        ),
                    )
                    .into_any_element()
            },
        );
        let list = v_flex()
            .id("move-thread-projects")
            .role(gpui::Role::ListBox)
            .aria_label(crate::tr!("sidebar.move_thread_title"))
            .w_full()
            .max_h(gpui::px(320.))
            .overflow_y_scroll()
            .child(rows.render(v_flex().w_full().mt(gpui::rems(-0.125))))
            .autoscroll_target();
        let provider = self
            .store
            .read(cx)
            .sidebar_sessions()
            .iter()
            .find(|meta| meta.id == self.session_id)
            .map_or_else(
                || crate::tr_s!("providers.harness.unnamed"),
                |meta| crate::settings::provider_label(meta.provider).to_owned(),
            );
        v_flex()
            .gap_3()
            .child(list)
            .child(crate::typography::secondary(
                crate::tr!("sidebar.move_thread_confirm", provider = provider),
                false,
                cx,
            ))
            .children(crate::material::shown_error(
                "move-thread-error",
                self.error.clone(),
                window,
                cx,
            ))
    }
}

fn render_footer(dialog: &Entity<MoveThreadDialog>, cx: &App) -> impl IntoElement {
    let ready = {
        let dialog = dialog.read(cx);
        dialog.selected.is_some() && !dialog.busy
    };
    DialogActions::cancel_primary(
        "move-thread-cancel",
        crate::tr!("sidebar.cancel"),
        Button::new("move-thread-apply")
            .primary()
            .disabled(!ready)
            .label(crate::tr!("sidebar.move_thread_action"))
            .on_click(
                crate::update_win_cb!(dialog => |dialog, window, cx| dialog.submit(window, cx)),
            ),
    )
}
