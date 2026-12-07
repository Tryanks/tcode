use crate::motion::STEP;
use std::path::PathBuf;

use crate::overlay::{DialogActions, OverlayExt as _};
use crate::widgets::button::{Button, ButtonVariants as _};
use crate::widgets::checkbox::Checkbox;
use crate::widgets::input::{Input, InputState};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
    Styled as _, Window, prelude::FluentBuilder as _,
};
use gpui_base::{h_flex, v_flex};

use crate::store::WorkspaceStore;
use tcode_protocol::CommandResponse;

const NATIVE_DIRECTORY_PICKER: bool = cfg!(feature = "native-dialogs");

pub(super) struct ChangeProjectRootDialog {
    store: Entity<WorkspaceStore>,
    project_id: String,
    current_root: PathBuf,
    path_input: Entity<InputState>,
    move_files: bool,
    busy: bool,
    error: Option<String>,
}

pub(super) fn open(
    store: Entity<WorkspaceStore>,
    project_id: String,
    window: &mut Window,
    cx: &mut App,
) {
    let Some((project_name, _)) = store.read(cx).project_summary(&project_id) else {
        return;
    };
    let Some(current_root) = store.read(cx).project_root(&project_id) else {
        return;
    };
    let dialog =
        cx.new(|cx| ChangeProjectRootDialog::new(store, project_id, current_root, window, cx));
    let content = dialog.clone();
    let footer = dialog.clone();
    window.open_dialog(cx, move |builder, _, _| {
        let dialog_content = content.clone();
        let confirm = content.clone();
        builder
            .wide()
            .title(crate::tr_s!(
                "sidebar.change_project_root_title",
                project = project_name.clone()
            ))
            .content(move |content_el, _, _| content_el.child(dialog_content.clone()))
            .footer(render_footer(&footer))
            .on_ok(move |_, window, cx| {
                confirm.update(cx, |dialog, cx| dialog.submit(window, cx));
                false
            })
    });
}

pub(super) fn open_missing_directory(
    store: Entity<WorkspaceStore>,
    project_id: String,
    cwd: PathBuf,
    window: &mut Window,
    cx: &mut App,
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
            .title(crate::tr_s!("sidebar.missing_directory_title"))
            .content({
                let project_name = project_name.clone();
                let cwd = cwd.clone();
                move |content_el, _, cx| {
                    content_el.child(crate::typography::secondary(
                        crate::tr!(
                            "sidebar.missing_directory_description",
                            project = project_name.clone(),
                            path = cwd.clone()
                        ),
                        false,
                        cx,
                    ))
                }
            })
            .footer(
                DialogActions::cancel_primary(
                    "missing-directory-cancel",
                    crate::tr!("sidebar.cancel"),
                    Button::new("missing-directory-remove")
                        .danger()
                        .label(crate::tr!("sidebar.remove_project"))
                        .on_click(move |_, window, cx| {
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
                        .label(crate::tr!("sidebar.change_project_root"))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            open(change_store.clone(), change_id.clone(), window, cx);
                        }),
                )
                .into_any_element(),
            )
    });
}

impl ChangeProjectRootDialog {
    fn new(
        store: Entity<WorkspaceStore>,
        project_id: String,
        current_root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = match store.read(cx).remote_host_name() {
            Some(host) => crate::tr_s!("sidebar.host_path_placeholder", host = host),
            None => crate::tr_s!("sidebar.path_placeholder"),
        };
        let path_input = cx.new(|cx| {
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

    fn can_browse(&self, cx: &App) -> bool {
        NATIVE_DIRECTORY_PICKER && !self.store.read(cx).is_remote()
    }

    #[cfg(feature = "native-dialogs")]
    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::tr!("sidebar.select_project").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = rx.await
                && let Some(path) = paths.pop()
            {
                let _ = this.update_in(cx, |dialog, window, cx| {
                    dialog.path_input.update(cx, |input, cx| {
                        input.set_value(path.to_string_lossy().into_owned(), window, cx)
                    });
                    cx.notify();
                });
            }
        })
        .detach();
    }

    #[cfg(not(feature = "native-dialogs"))]
    fn browse(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let typed = self.path_input.read(cx).value().trim().to_owned();
        if typed.is_empty() {
            self.error = Some(crate::tr_s!("sidebar.path_required"));
            cx.notify();
            return;
        }
        self.error = None;
        self.busy = true;
        cx.notify();
        let project_id = self.project_id.clone();
        let move_files = self.move_files;
        let change = self.store.update(cx, |store, cx| {
            store.set_project_root(project_id, PathBuf::from(typed), move_files, cx)
        });
        cx.spawn_in(window, async move |this, cx| {
            let response = change.await;
            let _ = this.update_in(cx, |dialog, window, cx| {
                dialog.busy = false;
                match response {
                    Ok(CommandResponse::Unit) => window.close_dialog(cx),
                    Ok(other) => dialog.fail(format!("unexpected response: {other:?}"), cx),
                    Err(error) => dialog.fail(error.message, cx),
                }
            });
        })
        .detach();
    }

    fn fail(&mut self, reason: String, cx: &mut Context<Self>) {
        self.error = Some(crate::tr_s!("sidebar.path_rejected", reason = reason));
        cx.notify();
    }
}

impl Render for ChangeProjectRootDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let can_browse = self.can_browse(cx);
        let path_hint = self
            .store
            .read(cx)
            .remote_host_name()
            .map(|host| crate::tr_s!("sidebar.host_path_hint", host = host));
        v_flex()
            .gap_4()
            .child(crate::typography::secondary(
                crate::tr!("sidebar.change_project_root_description"),
                false,
                cx,
            ))
            .child(
                v_flex()
                    .gap_1()
                    .child(crate::typography::secondary(
                        crate::tr!(
                            "sidebar.change_project_root_current",
                            path = self.current_root.to_string_lossy().into_owned()
                        ),
                        false,
                        cx,
                    ))
                    .child(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .child(Input::new(&self.path_input).flex_1())
                            .when(can_browse, |row| {
                                row.child(
                                    Button::new("browse-project-root")
                                        .label(crate::tr!("sidebar.browse"))
                                        .on_click(cx.listener(|dialog, _, window, cx| {
                                            dialog.browse(window, cx);
                                        })),
                                )
                            }),
                    )
                    .when_some(path_hint, |column, hint| {
                        column.child(crate::typography::secondary(hint, false, cx))
                    }),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        Checkbox::new("move-project-files")
                            .checked(self.move_files)
                            .disabled(self.busy)
                            .label(crate::tr!("sidebar.change_project_root_move"))
                            .on_click(cx.listener(|dialog, checked: &bool, _window, cx| {
                                dialog.move_files = *checked;
                                cx.notify();
                            })),
                    )
                    .child(crate::typography::secondary(
                        crate::tr!("sidebar.change_project_root_move_help"),
                        false,
                        cx,
                    )),
            )
            .children(
                crate::motion::shown(
                    "change-project-root-working",
                    self.busy.then_some(()),
                    STEP,
                    window,
                    cx,
                )
                .map(|working| {
                    working.fold(crate::typography::secondary(
                        crate::tr!("sidebar.change_project_root_working"),
                        false,
                        cx,
                    ))
                }),
            )
            .children(crate::material::shown_error(
                "change-project-root-error",
                self.error.clone(),
                window,
                cx,
            ))
    }
}

fn render_footer(dialog: &Entity<ChangeProjectRootDialog>) -> AnyElement {
    let submit = dialog.clone();
    DialogActions::cancel_primary(
        "change-project-root-cancel",
        crate::tr!("sidebar.cancel"),
        Button::new("change-project-root-apply")
            .primary()
            .label(crate::tr!("sidebar.change_project_root_action"))
            .on_click(move |_, window, cx| {
                submit.update(cx, |dialog, cx| dialog.submit(window, cx));
            }),
    )
    .into_any_element()
}
