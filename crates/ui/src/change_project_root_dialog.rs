use crate::ui_prelude::*;
use std::path::PathBuf;

use crate::overlay::DialogActions;
use crate::widgets::checkbox::Checkbox;
use crate::widgets::input::{Input, InputState};

use crate::store::WorkspaceStore;
use tcode_protocol::CommandResponse;

crate::tr_scope!("sidebar.");
const NATIVE_DIRECTORY_PICKER: bool = cfg!(feature = "native-dialogs");

pub(super) struct ChangeProjectRootDialog {
    store: Model<WorkspaceStore>,
    project_id: String,
    current_root: PathBuf,
    path_input: Model<InputState>,
    move_files: bool,
    busy: bool,
    error: Option<String>,
}

pub(super) fn open(
    store: Model<WorkspaceStore>,
    project_id: String,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let Some((project_name, _)) = store.read(cx).project_summary(&project_id) else {
        return;
    };
    let Some(current_root) = store.read(cx).project_root(&project_id) else {
        return;
    };
    let dialog =
        cx.model(|cx| ChangeProjectRootDialog::new(store, project_id, current_root, window, cx));
    window.open_entity_dialog(cx, dialog, move |builder, dialog, _, _| {
        builder
            .wide()
            .title(ts!(
                "change_project_root_title",
                project = project_name.clone()
            ))
            .footer(render_footer(&dialog))
            .on_ok(move |_, window, cx| {
                dialog.update(cx, |dialog, cx| dialog.submit(window, cx));
                false
            })
    });
}

pub(super) fn open_missing_directory(
    store: Model<WorkspaceStore>,
    project_id: String,
    cwd: PathBuf,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let Some((project_name, _)) = store.read(cx).project_summary(&project_id) else {
        return;
    };
    let cwd = cwd.to_string_lossy().into_owned();
    window.open_dialog(cx, move |builder, _window, _cx| {
        let change_store = store.clone();
        let change_id = project_id.clone();
        let remove_store = store.clone();
        let remove_id = project_id.clone();
        builder
            .title(ts!("missing_directory_title"))
            .content(clone_move!(project_name, cwd => move |content_el, _, cx| {
                content_el.child(crate::typography::secondary(
                    t!("missing_directory_description",
                        project = project_name.clone(),
                        path = cwd.clone()
                    ),
                    false,
                    cx,
                ))
            }))
            .footer(
                DialogActions::cancel_primary(
                    "missing-directory-cancel",
                    t!("cancel"),
                    Button::new("missing-directory-remove")
                        .danger()
                        .label(t!("remove_project"))
                        .on_activate(move |_, window, cx| {
                            window.close_dialog(cx);
                            crate::sidebar::confirm_remove_project(
                                remove_store.clone(),
                                remove_id.clone(),
                                window,
                                cx,
                            );
                        }),
                )
                .child(
                    Button::new("missing-directory-change")
                        .primary()
                        .label(t!("change_project_root"))
                        .on_activate(move |_, window, cx| {
                            window.close_dialog(cx);
                            open(change_store.clone(), change_id.clone(), window, cx);
                        }),
                )
                .widget(),
            )
    });
}

impl ChangeProjectRootDialog {
    fn new(
        store: Model<WorkspaceStore>,
        project_id: String,
        current_root: PathBuf,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let placeholder = match store.read(cx).remote_host_name() {
            Some(host) => ts!("host_path_placeholder", host = host),
            None => ts!("path_placeholder"),
        };
        let path_input = cx.model(|cx| {
            let mut input = InputState::new(window, cx).placeholder(placeholder);
            input.set_value(current_root.to_string_lossy().into_owned(), window, cx);
            input
        });
        Self {
            store,
            project_id,
            current_root,
            path_input,
            move_files: false,
            busy: false,
            error: None,
        }
    }

    fn can_browse(&self, cx: &ClientUi) -> bool {
        NATIVE_DIRECTORY_PICKER && !self.store.read(cx).is_remote()
    }

    #[cfg(feature = "native-dialogs")]
    fn browse(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("select_project").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = rx.await
                && let Some(path) = paths.pop()
            {
                let _ = this.update_in(cx, |dialog, window, cx| {
                    dialog.path_input.update(cx, |input, cx| {
                        input.set_value(path.to_string_lossy().into_owned(), window, cx)
                    });
                    cx.changed();
                });
            }
        })
        .detach();
    }

    #[cfg(not(feature = "native-dialogs"))]
    fn browse(&mut self, _window: &mut Surface, _cx: &mut ModelCx<Self>) {}

    fn submit(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if self.busy {
            return;
        }
        let typed = self.path_input.read(cx).value().trim().to_owned();
        if typed.is_empty() {
            self.error = Some(ts!("path_required"));
            cx.changed();
            return;
        }
        self.error = None;
        self.busy = true;
        cx.changed();
        let project_id = self.project_id.clone();
        let move_files = self.move_files;
        let change = self.store.update(cx, |store, cx| {
            store.set_project_root(project_id, PathBuf::from(typed), move_files, cx)
        });
        cx.spawn_in_then(window, change, move |dialog, response, window, cx| {
            dialog.busy = false;
            match response {
                Ok(CommandResponse::Unit) => window.close_dialog(cx),
                Ok(other) => dialog.fail(format!("unexpected response: {other:?}"), cx),
                Err(error) => dialog.fail(error.message, cx),
            }
        });
    }

    fn fail(&mut self, reason: String, cx: &mut ModelCx<Self>) {
        self.error = Some(ts!("path_rejected", reason = reason));
        cx.changed();
    }
}

impl Component for ChangeProjectRootDialog {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let can_browse = self.can_browse(cx);
        let path_hint = self
            .store
            .read(cx)
            .remote_host_name()
            .map(|host| ts!("host_path_hint", host = host));
        kids!(vstack()
            .gap(16.0), crate::typography::secondary(
                t!("change_project_root_description"),
                false,
                cx,
            ), kids!(vstack()
                    .gap(4.0), crate::typography::secondary(
                        t!("change_project_root_current",
                            path = self.current_root.to_string_lossy().into_owned()
                        ),
                        false,
                        cx,
                    ), kids!(hstack()
                            .fill_width()
                            .gap(8.0), Input::new(&self.path_input).grow(), if can_browse => Button::new("browse-project-root")
                                        .label(t!("browse"))
                                        .on_activate(cx.handler(|dialog, _, window, cx| {
                                            dialog.browse(window, cx);
                                        }))))
                    .when_some(path_hint, |column, hint| {
                        column.child(crate::typography::secondary(hint, false, cx))
                    }), kids!(vstack()
                    .gap(4.0), Checkbox::new("move-project-files")
                            .checked(self.move_files)
                            .disabled(self.busy)
                            .label(t!("change_project_root_move"))
                            .on_activate(cx.handler(|dialog, checked: &bool, _window, cx| {
                                dialog.move_files = *checked;
                                cx.changed();
                            })), crate::typography::secondary(
                        t!("change_project_root_move_help"),
                        false,
                        cx,
                    )), ..crate::motion::shown_if("change-project-root-working", self.busy, window, cx).map(
                    |working| {
                        working.fold(crate::typography::secondary(
                            t_if!(
                                self.move_files,
                                "change_project_root_working_move",
                                "change_project_root_working"
                            ),
                            false,
                            cx,
                        ))
                    },
                ), ..crate::material::shown_error(
                "change-project-root-error",
                self.error.clone(),
                window,
                cx,
            ))
    }
}

fn render_footer(dialog: &Model<ChangeProjectRootDialog>) -> impl IntoWidget {
    DialogActions::cancel_primary(
        "change-project-root-cancel",
        t!("cancel"),
        Button::new("change-project-root-apply")
            .primary()
            .label(t!("change_project_root_action"))
            .on_activate(update_win_cb!(dialog => |dialog, window, cx| dialog.submit(window, cx))),
    )
}
