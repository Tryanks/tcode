use crate::overlay::{ConfirmSpec, DialogActions};
use crate::scroll::AutoscrollTarget as _;
use crate::ui_prelude::*;
use crate::widgets::checkbox::Checkbox;
use crate::widgets::input::{Input, InputState};
use crate::widgets::progress::Progress;
use gpui_base::StyledExt as _;
use tcode_protocol::{
    Command, EndedProjectMove, MoveBlocker, MoveOutcome, MovePause, MovePhase, ProjectMovePreview,
    ProjectMoveStatus, ProtocolError,
};

use crate::store::{TopicKind, WorkspaceStore, observe_store_topics};
use crate::thread_export::format_size;

crate::tr_scope!("machines.move.");
const IGNORED_SHOWN: usize = 6;

pub(crate) fn offers_move(store: &Entity<WorkspaceStore>, cx: &mut App) -> bool {
    store.read(cx).scope().is_full()
        && crate::machines::group_machines(store, cx)
            .iter()
            .any(|machine| !machine.this_machine)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineForm {
    Row,
    Dialog,
}

pub(crate) fn status_line(status: &ProjectMoveStatus, machine: &str, form: LineForm) -> String {
    if form == LineForm::Row && status.phase == MovePhase::Paused {
        return match &status.paused {
            Some(MovePause::Unreachable) => {
                t!("paused_short.unreachable", machine = machine)
            }
            Some(MovePause::Refused) => {
                t!("paused_short.refused", machine = machine)
            }
            Some(MovePause::NoGroup) => t!("paused_short.no_group"),
            Some(MovePause::Version) => t!("paused_short.version"),
            Some(MovePause::NotMember) => t!("paused_short.not_member"),
            Some(MovePause::Failed { .. }) | None => t!("status_paused_bare"),
        }
        .into_owned();
    }
    match status.phase {
        MovePhase::Preparing => t!("status_preparing", machine = machine),
        MovePhase::SendingCode | MovePhase::SendingThreads => t!(
            "status_sending",
            machine = machine,
            percent = percent(status).round() as u32
        ),
        MovePhase::Committing => t!("status_finishing", machine = machine),
        MovePhase::Paused => match &status.paused {
            Some(MovePause::Unreachable) => {
                t!("paused.unreachable", machine = machine)
            }
            Some(MovePause::Refused) => {
                t!("paused.refused", machine = machine)
            }
            Some(MovePause::NoGroup) => t!("paused.no_group"),
            Some(MovePause::Version) => {
                t!("paused.version", machine = machine)
            }
            Some(MovePause::NotMember) => {
                t!("paused.not_member", machine = machine)
            }
            Some(MovePause::Failed { message }) => {
                t!("paused.failed", reason = message.as_str())
            }
            None => t!("status_paused_bare"),
        },
        MovePhase::Cancelling => t!("status_cancelling"),
    }
    .into_owned()
}

fn percent(status: &ProjectMoveStatus) -> f32 {
    if status.total == 0 {
        0.
    } else {
        status.done as f32 * 100. / status.total as f32
    }
}

pub(crate) fn status_bar(
    id: impl Into<gpui::ElementId>,
    status: &ProjectMoveStatus,
    cx: &App,
) -> Progress {
    let counted = matches!(
        status.phase,
        MovePhase::SendingCode | MovePhase::SendingThreads | MovePhase::Paused
    );
    Progress::new(id)
        .loading(!counted)
        .value(percent(status))
        .when(status.phase == MovePhase::Paused, |bar| {
            bar.color(cx.theme().muted_foreground)
        })
}

fn heading(label: impl Into<SharedString>, cx: &App) -> gpui::Div {
    crate::typography::caption(fade_text(label.into()), cx)
}

#[derive(Clone)]
enum Preview {
    Loading,
    Ready(Box<ProjectMovePreview>),
    Failed(String),
}

pub(crate) struct MoveProjectDialog {
    store: Entity<WorkspaceStore>,
    project_id: String,
    selected: Option<String>,
    preview: Option<Preview>,
    root: Entity<InputState>,
    include_ignored: bool,
    busy: bool,
    error: Option<String>,
    _spaces: Option<gpui::Subscription>,
}

pub(crate) fn open(
    store: Entity<WorkspaceStore>,
    project_id: String,
    window: &mut Window,
    cx: &mut App,
) {
    if store.read(cx).project_move(&project_id).is_some() {
        open_progress(store, project_id, window, cx);
        return;
    }
    let Some((project_name, _)) = store.read(cx).project_summary(&project_id) else {
        return;
    };
    let title = ts!("title", project = project_name.clone());
    let spaces = crate::remote::spaces::for_store(&store, cx);
    let dialog = cx.new(|cx| MoveProjectDialog {
        _spaces: spaces.map(|spaces| cx.observe(&spaces, |_, _, cx| cx.notify())),
        store,
        project_id,
        selected: None,
        preview: None,
        root: cx.new(|cx| InputState::new(window, cx)),
        include_ignored: true,
        busy: false,
        error: None,
    });
    window.open_sheet_dialog(cx, dialog, move |builder, dialog, _, cx| {
        let busy = dialog.read(cx).busy;
        builder
            .keyboard(!busy)
            .close_button(!busy)
            .overlay_closable(!busy)
            .title(title.clone())
            .footer(render_footer(&dialog, cx))
    });
}

impl MoveProjectDialog {
    fn choose(&mut self, machine: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.as_deref() == Some(machine.as_str()) {
            return;
        }
        self.selected = Some(machine.clone());
        self.preview = Some(Preview::Loading);
        self.error = None;
        cx.notify();
        window.refresh();
        self.ask_preview(machine, window, cx);
    }

    fn ask_preview(&mut self, machine: String, window: &mut Window, cx: &mut Context<Self>) {
        let task = self.store.update(cx, |store, cx| {
            store.project_move_preview(self.project_id.clone(), machine.clone(), cx)
        });
        cx.spawn_in_then(window, task, move |dialog, answer, window, cx| {
            if dialog.selected.as_deref() != Some(machine.as_str()) {
                return;
            }
            dialog.preview = Some(match answer {
                Ok(preview) => {
                    dialog.root.update(cx, |input, cx| {
                        input.set_value(preview.default_root.clone(), window, cx)
                    });
                    Preview::Ready(Box::new(preview))
                }
                Err(error) => Preview::Failed(error.message),
            });
            cx.notify();
            window.refresh();
        });
    }

    fn ready(&self) -> Option<&ProjectMovePreview> {
        match &self.preview {
            Some(Preview::Ready(preview)) => Some(preview),
            _ => None,
        }
    }

    fn can_move(&self) -> bool {
        !self.busy && self.selected.is_some() && self.ready().is_some()
    }

    fn request_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = self.ready().filter(|_| self.can_move()) else {
            return;
        };
        if !preview.relayed {
            self.submit(window, cx);
            return;
        }
        let size = format_size(preview.bytes);
        let dialog = cx.entity();
        window.confirm_dialog(
            cx,
            ConfirmSpec::new(
                t!("relay_title"),
                t!("relay_description", size = size),
                t!("action"),
                move |window, cx| {
                    let dialog = dialog.clone();
                    window.defer(cx, move |window, cx| {
                        dialog.update(cx, |dialog, cx| dialog.submit(window, cx));
                    });
                    true
                },
            )
            .cancel_text(tr!("sidebar.cancel")),
        );
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(machine) = self.selected.clone().filter(|_| self.can_move()) else {
            return;
        };
        let root = self.root.read(cx).value().trim().to_owned();
        if root.is_empty() {
            self.error = Some(ts!("root_required"));
            cx.notify();
            return;
        }
        let include_ignored =
            self.include_ignored && self.ready().is_some_and(|p| !p.ignored_files.is_empty());
        self.busy = true;
        self.error = None;
        cx.notify();
        window.refresh();
        let task = self.store.update(cx, |store, cx| {
            store.command(
                Command::MoveProject {
                    project_id: self.project_id.clone(),
                    machine: machine.clone(),
                    root,
                    include_ignored,
                },
                cx,
            )
        });
        cx.spawn_in_then(window, task, move |dialog, result, window, cx| {
            dialog.busy = false;
            match result {
                Ok(_) => {
                    window.close_dialog(cx);
                    open_progress(dialog.store.clone(), dialog.project_id.clone(), window, cx);
                }
                Err(error) => {
                    let machine_title = crate::machines::machine_in_groups(
                        std::slice::from_ref(&dialog.store),
                        &machine,
                        cx,
                    )
                    .name;
                    if error.code == "move_blocked" {
                        dialog.preview = Some(Preview::Loading);
                        dialog.ask_preview(machine.clone(), window, cx);
                    }
                    dialog.error = Some(refusal_sentence(&error, &machine_title));
                    cx.notify();
                    window.refresh();
                }
            }
        });
    }

    fn render_machines(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let machines: Vec<_> = crate::machines::group_machines(&self.store, cx)
            .into_iter()
            .filter(|machine| !machine.this_machine)
            .collect();
        let rows = machines.into_iter().map(|machine| {
            let selected = self.selected.as_deref() == Some(machine.id.as_str());
            let title = machine.title().to_owned();
            let line = match machine.accepts_projects {
                Some(true) => t!("machine_accepts"),
                Some(false) => t!("machine_refuses"),
                None => t!("machine_unsaid"),
            };
            let fill = crate::motion::step(
                gpui::ElementId::from(ss!("move-project-machine-fill-{}", machine.id)),
                if selected {
                    cx.theme().list_active
                } else {
                    cx.theme().list_active.opacity(0.)
                },
                window,
                cx,
            );
            let id = machine.id.clone();
            div()
                .w_full()
                .pt_0p5()
                .child(
                    crate::material::menu_item_frame(false, crate::material::ItemFill::Hover, cx)
                        .id(ss!("move-project-machine-{}", machine.id))
                        .debug_selector({
                            let id = machine.id.clone();
                            move || format!("move-project-machine-{id}")
                        })
                        .role(gpui::Role::ListBoxOption)
                        .aria_label(format!("{title}: {line}"))
                        .aria_selected(selected)
                        .w_full()
                        .bg(fill)
                        .cursor_pointer()
                        .on_click(cx.listener(move |dialog, _, window, cx| {
                            dialog.choose(id.clone(), window, cx);
                        }))
                        .child(
                            v_flex()
                                .grow_min()
                                .child(crate::typography::body(fade_text(title.clone()), false, cx))
                                .child(crate::typography::secondary(fade_text(line), false, cx)),
                        ),
                )
                .into_any_element()
        });
        v_flex()
            .id("move-project-machines")
            .role(gpui::Role::ListBox)
            .aria_label(t!("machines"))
            .w_full()
            .max_h(gpui::px(240.))
            .overflow_y_scroll()
            .child(v_flex().w_full().mt(gpui::rems(-0.125)).children(rows))
            .autoscroll_target()
            .into_any_element()
    }

    fn render_preview(
        &self,
        preview: &ProjectMovePreview,
        machine: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = |text: String| crate::typography::secondary(text, false, cx);
        let section = |caption: SharedString, body: AnyElement| {
            v_flex().gap_1().child(heading(caption, cx)).child(body)
        };
        let unreachable = preview
            .blockers
            .iter()
            .any(|blocker| matches!(blocker, MoveBlocker::TargetUnreachable));
        let placeholder = if preview.default_root.is_empty() && unreachable {
            t!("root_needed", machine = machine)
        } else {
            t!("root_placeholder")
        };
        let location = v_flex()
            .gap_1()
            .child(
                div().dbg("move-project-root").child(
                    Input::new(&self.root)
                        .placeholder(placeholder)
                        .aria_label(t!("location"))
                        .disabled(self.busy),
                ),
            )
            .child(muted(ts!("root_hint", machine = machine)));
        let size = format_size(preview.bytes);
        let code = if preview.blockers.contains(&MoveBlocker::InsideRepository) {
            ts!("code_inside_repository")
        } else if preview.git {
            let mut line = if preview.branches == 1 {
                t!("code_git_one", size = size)
            } else {
                t!("code_git", branches = preview.branches, size = size)
            }
            .into_owned();
            match preview.dirty_checkouts {
                0 => {}
                1 => line.push_str(&t!("code_dirty_one")),
                count => line.push_str(&t!("code_dirty", count = count)),
            }
            line
        } else {
            ts!("code_folder", size = size)
        };
        let mut threads = if preview.threads == 1 {
            t!("threads_count_one")
        } else {
            t!("threads_count", count = preview.threads)
        }
        .into_owned();
        if preview.archived_threads > 0 {
            threads.push_str(&t!("threads_archived", count = preview.archived_threads));
        }
        let ignored = (!preview.ignored_files.is_empty()).then(|| {
            let count = preview.ignored_files.len();
            let more = count.saturating_sub(IGNORED_SHOWN);
            v_flex()
                .gap_1()
                .child(
                    div().dbg("move-project-ignored").child(
                        Checkbox::new("move-project-ignored")
                            .checked(self.include_ignored)
                            .disabled(self.busy)
                            .label(
                                if count == 1 {
                                    t!("ignored_include_one")
                                } else {
                                    t!("ignored_include", count = count)
                                }
                                .into_owned(),
                            )
                            .on_click(cx.listener(|dialog, checked: &bool, _, cx| {
                                dialog.include_ignored = *checked;
                                cx.notify();
                            })),
                    ),
                )
                .child(
                    v_flex()
                        .pl_6()
                        .text_code(cx)
                        .muted_fg(cx)
                        .children(
                            preview
                                .ignored_files
                                .iter()
                                .take(IGNORED_SHOWN)
                                .map(|file| div().child(fade_text(file.clone()))),
                        )
                        .when(more > 0, |list| {
                            list.child(crate::typography::secondary(
                                t!("ignored_more", count = more),
                                false,
                                cx,
                            ))
                        }),
                )
                .child(muted(ts!("ignored_note")))
        });
        let blockers = (!preview.blockers.is_empty()).then(|| {
            section(
                t!("blocked").into(),
                v_flex()
                    .gap_0p5()
                    .dbg("move-project-blockers")
                    .children(preview.blockers.iter().map(|blocker| {
                        div()
                            .text_secondary(false, cx)
                            .text_color(cx.theme().danger)
                            .child(blocker_sentence(blocker, machine))
                    }))
                    .into_any_element(),
            )
        });
        v_flex()
            .gap_3()
            .child(section(t!("location").into(), location.into_any_element()))
            .child(section(t!("code").into(), muted(code).into_any_element()))
            .child(section(
                t!("threads").into(),
                muted(threads).into_any_element(),
            ))
            .children(
                ignored.map(|ignored| section(t!("ignored").into(), ignored.into_any_element())),
            )
            .when(preview.relayed, |column| {
                column.child(section(
                    t!("path").into(),
                    muted(ts!("relayed")).into_any_element(),
                ))
            })
            .children(blockers)
            .into_any_element()
    }
}

impl Render for MoveProjectDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let machines = self.render_machines(window, cx);
        let machine = self.selected.clone().map(|id| {
            crate::machines::machine_in_groups(std::slice::from_ref(&self.store), &id, cx).name
        });
        let lower = match (&self.preview, &machine) {
            (Some(Preview::Ready(preview)), Some(machine)) => {
                let preview = preview.clone();
                Some(self.render_preview(&preview, machine, cx))
            }
            (Some(Preview::Loading), _) => {
                Some(crate::typography::secondary(t!("asking"), false, cx).into_any_element())
            }
            (Some(Preview::Failed(reason)), _) => Some(
                div()
                    .text_secondary(false, cx)
                    .text_color(cx.theme().danger)
                    .child(t!("preview_failed", reason = reason.clone()))
                    .into_any_element(),
            ),
            _ => None,
        };
        v_flex()
            .gap_3()
            .child(heading(t!("machines"), cx))
            .child(machines)
            .children(lower)
            .children(machine.map(|machine| {
                let folder = self.ready().is_some_and(|preview| !preview.git);
                crate::typography::secondary(
                    if folder {
                        t!("note_folder", machine = machine)
                    } else {
                        t!("note", machine = machine)
                    },
                    false,
                    cx,
                )
            }))
            .children(
                crate::motion::shown_if("move-project-working", self.busy, window, cx).map(
                    |working| working.fold(crate::typography::secondary(t!("working"), false, cx)),
                ),
            )
            .children(crate::material::shown_error(
                "move-project-error",
                self.error.clone(),
                window,
                cx,
            ))
    }
}

fn render_footer(dialog: &Entity<MoveProjectDialog>, cx: &App) -> impl IntoElement {
    let ready = dialog.read(cx).can_move();
    DialogActions::new()
        .child(
            Button::new("move-project-cancel")
                .disabled(dialog.read(cx).busy)
                .label(tr!("sidebar.cancel"))
                .on_click(|_, window, cx| window.close_dialog(cx)),
        )
        .child(
            Button::new_dbg("move-project-apply")
                .primary()
                .disabled(!ready)
                .label(t!("action"))
                .on_click(
                    update_win_cb!(dialog => |dialog, window, cx| dialog.request_move(window, cx)),
                ),
        )
}

fn blocker_sentence(blocker: &MoveBlocker, machine: &str) -> String {
    match blocker {
        MoveBlocker::QuickChat => t!("blocker.quick_chat"),
        MoveBlocker::InsideRepository => t!("blocker.inside_repository"),
        MoveBlocker::ThreadsRunning(count) => counted("machines.move.blocker.running", *count),
        MoveBlocker::PendingApprovals(count) => counted("machines.move.blocker.approvals", *count),
        MoveBlocker::QueuedMessages(count) => counted("machines.move.blocker.queued", *count),
        MoveBlocker::TerminalsOpen(count) => counted("machines.move.blocker.terminals", *count),
        MoveBlocker::MergeInProgress { path } => {
            t!("blocker.merge", path = path)
        }
        MoveBlocker::MissingCheckout { thread, path } => {
            t!("blocker.checkout_missing", thread = thread, path = path)
        }
        MoveBlocker::TargetRefuses => {
            t!("blocker.refuses", machine = machine)
        }
        MoveBlocker::TargetUnreachable => {
            t!("blocker.unreachable", machine = machine)
        }
        MoveBlocker::TargetVersion => {
            t!("blocker.version", machine = machine)
        }
    }
    .into_owned()
}

fn counted(key: &str, count: u32) -> std::borrow::Cow<'static, str> {
    if count == 1 {
        tr!(&format!("{key}_one"))
    } else {
        tr!(key, count = count)
    }
}

fn refusal_sentence(error: &ProtocolError, machine: &str) -> String {
    let key = match error.code.as_str() {
        "invalid_move_root" => {
            return ts!("refused.invalid_root", reason = error.message);
        }
        "thread_exists" => "machines.move.refused.thread_exists",
        "move_blocked" => "machines.move.refused.blocked",
        "move_in_progress" => "machines.move.refused.in_progress",
        tcode_client::machines::MACHINE_REFUSES => "machines.move.refused.refuses",
        tcode_client::machines::MACHINE_UNREACHABLE => "machines.move.refused.unreachable",
        tcode_client::machines::PROTOCOL_MISMATCH => "machines.move.refused.version",
        tcode_client::machines::NOT_MEMBER => "machines.move.refused.not_member",
        tcode_client::machines::NO_GROUP => "machines.move.refused.no_group",
        _ => {
            return ts!("refused.other", reason = error.message);
        }
    };
    tr_s!(key, machine = machine)
}

struct MoveProgress {
    store: Entity<WorkspaceStore>,
    project_id: String,
    project_name: String,
    last: Option<ProjectMoveStatus>,
    ended: bool,
    asking: Option<bool>,
    error: Option<String>,
    _subscription: gpui::Subscription,
}

pub(crate) fn open_progress(
    store: Entity<WorkspaceStore>,
    project_id: String,
    window: &mut Window,
    cx: &mut App,
) {
    let Some((project_name, _)) = store.read(cx).project_summary(&project_id) else {
        return;
    };
    let title = ts!("progress_title", project = project_name.clone());
    let progress = cx.new(|cx| {
        store.update(cx, |store, _| store.watch_project_move(&project_id));
        cx.on_release(|progress: &mut MoveProgress, cx| {
            progress.store.update(cx, |store, _| {
                store.unwatch_project_move(&progress.project_id)
            });
        })
        .detach();
        MoveProgress {
            _subscription: observe_store_topics(&store, &[TopicKind::ProjectMoves], cx),
            last: store.read(cx).project_move(&project_id).cloned(),
            ended: false,
            asking: None,
            store,
            project_id,
            project_name,
            error: None,
        }
    });
    window.open_entity_dialog(cx, progress, move |builder, progress, _, cx| {
        builder
            .title(title.clone())
            .footer(render_progress_footer(&progress, cx))
    });
}

impl MoveProgress {
    fn status(&self, cx: &App) -> Option<ProjectMoveStatus> {
        self.store.read(cx).project_move(&self.project_id).cloned()
    }

    fn outcome(&self, cx: &App) -> Option<EndedProjectMove> {
        let move_id = self
            .status(cx)
            .or_else(|| self.last.clone())
            .map(|status| status.move_id)?;
        self.store.read(cx).ended_project_move(&move_id).cloned()
    }

    fn report(
        &mut self,
        task: gpui::Task<Result<tcode_protocol::CommandResponse, ProtocolError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = task.await {
                let _ = this.update_in(cx, |progress, window, cx| {
                    progress.error = Some(
                        match error.code.as_str() {
                            "move_committed" | "no_project_move" => {
                                t!("already_ended")
                            }
                            _ => t!("refused.other", reason = error.message),
                        }
                        .into_owned(),
                    );
                    cx.notify();
                    window.refresh();
                });
            }
        })
        .detach();
    }

    fn ask(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = Some(force);
        cx.notify();
        window.refresh();
    }

    fn answer(&mut self, cancel: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(force) = self.asking.take() else {
            return;
        };
        cx.notify();
        window.refresh();
        if cancel {
            let task = self.store.update(cx, |store, cx| {
                store.cancel_project_move(self.project_id.clone(), force, cx)
            });
            self.report(task, window, cx);
        }
    }

    fn try_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        let task = self.store.update(cx, |store, cx| {
            store.command(
                Command::ResumeProjectMove {
                    project_id: self.project_id.clone(),
                },
                cx,
            )
        });
        self.report(task, window, cx);
    }
}

impl Render for MoveProgress {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status(cx);
        let outcome = self.outcome(cx);
        let ended = outcome.is_some();
        if (status.is_some() && status != self.last) || ended != self.ended {
            window.refresh();
        }
        self.ended = ended;
        if ended {
            self.asking = None;
        }
        if let Some(outcome) = outcome {
            let machine = crate::machines::machine_in_groups(
                std::slice::from_ref(&self.store),
                &outcome.machine,
                cx,
            )
            .name;
            let line = match outcome.outcome {
                MoveOutcome::Moved => {
                    t!("ended_moved", machine = machine)
                }
                MoveOutcome::Cancelled { forced: true } => {
                    t!("ended_forced", machine = machine)
                }
                MoveOutcome::Cancelled { forced: false } => {
                    t!("ended_cancelled")
                }
            };
            return v_flex()
                .gap_3()
                .py_2()
                .child(
                    div()
                        .text_body(false, cx)
                        .dbg("move-project-status")
                        .child(line),
                )
                .children(self.error.clone().map(|error| {
                    div()
                        .text_secondary(false, cx)
                        .text_color(cx.theme().danger)
                        .child(error)
                }))
                .into_any_element();
        }
        if status.is_some() {
            self.last.clone_from(&status);
        }
        let Some(status) = status.or_else(|| self.last.clone()) else {
            return crate::empty();
        };
        let machine = crate::machines::machine_in_groups(
            std::slice::from_ref(&self.store),
            &status.machine,
            cx,
        )
        .name;
        if let Some(force) = self.asking {
            let (title, description) = if force {
                (
                    t!("force_title", project = self.project_name.clone()),
                    t!("force_description", machine = machine),
                )
            } else {
                (
                    t!("cancel_title", project = self.project_name.clone()),
                    t!("cancel_description", machine = machine),
                )
            };
            return v_flex()
                .gap_3()
                .py_2()
                .child(
                    div()
                        .text_body(false, cx)
                        .font_semibold()
                        .child(title.into_owned()),
                )
                .child(crate::typography::secondary(
                    description.into_owned(),
                    false,
                    cx,
                ))
                .into_any_element();
        }
        let bytes = (status.total > 0).then(|| {
            ts!(
                "bytes",
                done = format_size(status.done),
                total = format_size(status.total)
            )
        });
        v_flex()
            .gap_3()
            .py_2()
            .child(
                div()
                    .text_body(false, cx)
                    .dbg("move-project-status")
                    .child(status_line(&status, &machine, LineForm::Dialog)),
            )
            .child(status_bar("move-project-progress", &status, cx))
            .children(bytes.map(|bytes| crate::typography::secondary(bytes, false, cx)))
            .when(status.commit_unknown, |column| {
                column.child(crate::typography::secondary(
                    t!("commit_unknown", machine = machine),
                    false,
                    cx,
                ))
            })
            .children(crate::material::shown_error(
                "move-progress-error",
                self.error.clone(),
                window,
                cx,
            ))
            .into_any_element()
    }
}

fn render_progress_footer(progress: &Entity<MoveProgress>, cx: &App) -> AnyElement {
    let status = progress.read(cx).status(cx);
    let (paused, commit_unknown, cancelling) = status.as_ref().map_or((false, false, true), |s| {
        (
            s.phase == MovePhase::Paused,
            s.commit_unknown,
            s.phase == MovePhase::Cancelling,
        )
    });
    let ended = progress.read(cx).outcome(cx).is_some();
    if let Some(force) = progress.read(cx).asking.filter(|_| !ended) {
        return DialogActions::new()
            .child(
                Button::new_dbg("move-progress-keep")
                    .label(t!("keep_moving"))
                    .on_click(crate::update_win_cb!(progress => |progress, window, cx| progress.answer(false, window, cx))),
            )
            .child(
                Button::new_dbg("move-progress-confirm")
                    .danger()
                    .label(t_if!(force, "force", "cancel"))
                    .on_click(crate::update_win_cb!(progress => |progress, window, cx| progress.answer(true, window, cx))),
            )
            .into_any_element();
    }
    let actions = DialogActions::new().child(
        Button::new("move-progress-close")
            .label(t!("close"))
            .on_click(|_, window, cx| window.close_dialog(cx)),
    );
    if ended {
        return actions.into_any_element();
    }
    use crate::dsl::ParentUiExt as _;
    actions
        .child_if(paused && !commit_unknown, || {
            Button::new("move-progress-retry")
                .label(t!("try_again"))
                .on_click(crate::update_win_cb!(progress => |progress, window, cx| progress.try_again(window, cx)))
        })
        .child(if commit_unknown {
            Button::new("move-progress-force")
                .danger()
                .disabled(cancelling)
                .label(t!("force"))
                .on_click(crate::update_win_cb!(progress => |progress, window, cx| progress.ask(true, window, cx)))
        } else {
            Button::new_dbg("move-progress-cancel")
                .disabled(cancelling)
                .label(t!("cancel"))
                .on_click(crate::update_win_cb!(progress => |progress, window, cx| progress.ask(false, window, cx)))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests;
