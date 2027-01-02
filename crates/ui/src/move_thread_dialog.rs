use crate::overlay::DialogActions;
use crate::ui_prelude::*;
use tcode_protocol::Command;

use crate::store::WorkspaceStore;

pub(crate) struct MoveThreadDialog {
    store: Model<WorkspaceStore>,
    session_id: String,
    selected: Option<String>,
    busy: bool,
    error: Option<String>,
}

pub(crate) fn open(
    store: Model<WorkspaceStore>,
    session_id: String,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let dialog = cx.model(|_| MoveThreadDialog {
        store,
        session_id,
        selected: None,
        busy: false,
        error: None,
    });
    window.open_sheet_dialog(cx, dialog, |builder, dialog, _, cx| {
        builder
            .title(tr_s!("sidebar.move_thread_title"))
            .footer(render_footer(&dialog, cx))
    });
}

impl MoveThreadDialog {
    fn submit(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(project_id) = self.selected.clone().filter(|_| !self.busy) else {
            return;
        };
        self.busy = true;
        self.error = None;
        cx.changed();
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
                    dialog.error =
                        Some(tr_s!("sidebar.move_thread_failed", reason = error.message));
                    cx.changed();
                }
            }
        });
    }
}

impl Component for MoveThreadDialog {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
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
            vec![(SmolStr::from("move-thread-empty"), None)]
        } else {
            projects
                .into_iter()
                .map(|project| (SmolStr::from(project.id.clone()), Some(project)))
                .collect()
        };
        let rows = crate::motion::keyed(
            "move-thread-project-rows",
            projects,
            window,
            cx,
            |_, project, window, cx| {
                let Some(project) = project else {
                    return crate::typography::secondary(
                        tr!("sidebar.move_thread_empty"),
                        false,
                        cx,
                    )
                    .widget();
                };
                let selected = self.selected.as_deref() == Some(project.id.as_str());
                let id = project.id.clone();
                let root = project.root.to_string_lossy().into_owned();
                block()
                    .fill_width()
                    .pad_top(2.0)
                    .child(
                        crate::material::selectable_dialog_row(
                            ss!("move-thread-project-{}", project.id).into(),
                            ss!("move-thread-project-fill-{}", project.id).into(),
                            format!("{}: {root}", project.name),
                            selected,
                            window,
                            cx,
                        )
                        .on_activate(cx.handler(move |dialog, _, window, cx| {
                            dialog.selected = Some(id.clone());
                            dialog.error = None;
                            cx.changed();
                            window.refresh();
                        }))
                        .child(kids!(
                            vstack().grow_min(),
                            crate::fade_body(project.name.clone(), false, cx),
                            crate::fade_secondary(root, false, cx)
                        )),
                    )
                    .widget()
            },
        );
        let list = vstack()
            .id("move-thread-projects")
            .role(fuju::Role::ListBox)
            .aria_label(tr!("sidebar.move_thread_title"))
            .fill_width()
            .max_height(320.)
            .overflow_y_scroll()
            .child(rows.render(vstack().fill_width().margin_top(crate::scene::em(-0.125))));
        let provider = self
            .store
            .read(cx)
            .sidebar_sessions()
            .iter()
            .find(|meta| meta.id == self.session_id)
            .map_or_else(
                || tr_s!("providers.harness.unnamed"),
                |meta| crate::settings::provider_label(meta.provider).to_owned(),
            );
        kids!(
            vstack().gap(12.0),
            list,
            crate::typography::secondary(
                tr!("sidebar.move_thread_confirm", provider = provider),
                false,
                cx,
            ),
            ..crate::material::shown_error("move-thread-error", self.error.clone(), window, cx,)
        )
    }
}

fn render_footer(dialog: &Model<MoveThreadDialog>, cx: &ClientUi) -> impl IntoWidget {
    let ready = {
        let dialog = dialog.read(cx);
        dialog.selected.is_some() && !dialog.busy
    };
    DialogActions::cancel_primary(
        "move-thread-cancel",
        tr!("sidebar.cancel"),
        Button::new("move-thread-apply")
            .primary()
            .disabled(!ready)
            .label(tr!("sidebar.move_thread_action"))
            .on_activate(
                crate::update_win_cb!(dialog => |dialog, window, cx| dialog.submit(window, cx)),
            ),
    )
}
