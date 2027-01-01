use crate::overlay::{ConfirmSpec, DialogActions};
use crate::scene::Decorate as _;
use crate::ui_prelude::*;
use crate::widgets::checkbox::Checkbox;
use crate::widgets::input::{Input, InputState};
use crate::widgets::progress::Progress;
use tcode_protocol::{
    Command, EndedProjectMove, GroupMachineInfo, Hidden, MoveBlocker, MoveOutcome, MovePause,
    MovePhase, ProjectMovePreview, ProjectMoveStatus, ProtocolError,
};

use crate::store::{TopicKind, WorkspaceStore, observe_store_topics};
use crate::thread_export::format_size;

crate::tr_scope!("machines.move.");
const IGNORED_SHOWN: usize = 6;

fn destinations(store: &Model<WorkspaceStore>, cx: &mut ClientUi) -> Vec<GroupMachineInfo> {
    crate::machines::group_machines(store, cx)
        .into_iter()
        .filter(|machine| !machine.this_machine && machine.accepts_projects.is_some())
        .collect()
}

fn refusal(machine: &GroupMachineInfo) -> Option<String> {
    if machine.hidden == Some(Hidden::FromGroup) {
        Some(ts!("machine_invisible"))
    } else if machine.accepts_projects != Some(true) {
        Some(ts!("machine_takes_no_projects"))
    } else {
        None
    }
}

pub(crate) fn offers_move(store: &Model<WorkspaceStore>, cx: &mut ClientUi) -> bool {
    store.read(cx).scope().is_full() && !destinations(store, cx).is_empty()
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
    id: impl Into<crate::scene::ViewKey>,
    status: &ProjectMoveStatus,
    cx: &ClientUi,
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

fn heading(label: impl Into<SmolStr>, cx: &ClientUi) -> crate::scene::Block {
    crate::typography::caption(fade_text(label.into()), cx)
}

#[derive(Clone)]
enum Preview {
    Loading,
    Ready(Box<ProjectMovePreview>),
    Failed(String),
}

pub(crate) struct MoveProjectDialog {
    store: Model<WorkspaceStore>,
    project_id: String,
    selected: Option<String>,
    preview: Option<Preview>,
    root: Model<InputState>,
    include_ignored: bool,
    busy: bool,
    error: Option<String>,
    _spaces: Option<crate::session::Subscription>,
}

pub(crate) fn open(
    store: Model<WorkspaceStore>,
    project_id: String,
    window: &mut Surface,
    cx: &mut ClientUi,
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
    let dialog = cx.model(|cx| MoveProjectDialog {
        _spaces: spaces.map(|spaces| cx.observe(&spaces, |_, _, cx| cx.changed())),
        store,
        project_id,
        selected: None,
        preview: None,
        root: cx.model(|cx| InputState::new(window, cx)),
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
    fn choose(&mut self, machine: String, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if self.selected.as_deref() == Some(machine.as_str()) {
            return;
        }
        self.selected = Some(machine.clone());
        self.preview = Some(Preview::Loading);
        self.error = None;
        cx.changed();
        window.refresh();
        self.ask_preview(machine, window, cx);
    }

    fn ask_preview(&mut self, machine: String, window: &mut Surface, cx: &mut ModelCx<Self>) {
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
            cx.changed();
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

    fn request_move(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(preview) = self.ready().filter(|_| self.can_move()) else {
            return;
        };
        if !preview.relayed {
            self.submit(window, cx);
            return;
        }
        let size = format_size(preview.bytes);
        let dialog = cx.owner();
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

    fn submit(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(machine) = self.selected.clone().filter(|_| self.can_move()) else {
            return;
        };
        let root = self.root.read(cx).value().trim().to_owned();
        if root.is_empty() {
            self.error = Some(ts!("root_required"));
            cx.changed();
            return;
        }
        let include_ignored =
            self.include_ignored && self.ready().is_some_and(|p| !p.ignored_files.is_empty());
        self.busy = true;
        self.error = None;
        cx.changed();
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
                    cx.changed();
                    window.refresh();
                }
            }
        });
    }

    fn render_machines(&self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let machines = destinations(&self.store, cx);
        let rows = machines.into_iter().map(|machine| {
            let title = machine.title().to_owned();
            if let Some(reason) = refusal(&machine) {
                return kids!(
                    vstack()
                        .fill_width()
                        .pad_top(2.0)
                        .pad_x(8.0)
                        .pad_y(4.0)
                        .gap(2.0)
                        .dbg(format!("move-project-machine-refused-{}", machine.id)),
                    crate::typography::body(fade_text(title), false, cx)
                        .ink(cx.theme().muted_foreground),
                    crate::typography::secondary(reason, false, cx)
                )
                .widget();
            }
            let selected = self.selected.as_deref() == Some(machine.id.as_str());
            let id = machine.id.clone();
            block()
                .fill_width()
                .pad_top(2.0)
                .child(
                    crate::material::selectable_dialog_row(
                        ss!("move-project-machine-{}", machine.id).into(),
                        ss!("move-project-machine-fill-{}", machine.id).into(),
                        title.clone(),
                        selected,
                        window,
                        cx,
                    )
                    .dbg(format!("move-project-machine-{}", machine.id))
                    .on_activate(cx.handler(move |dialog, _, window, cx| {
                        dialog.choose(id.clone(), window, cx);
                    }))
                    .child(crate::typography::body(
                        fade_text(title),
                        false,
                        cx,
                    )),
                )
                .widget()
        });
        vstack()
            .id("move-project-machines")
            .role(fuju::Role::ListBox)
            .aria_label(t!("machines"))
            .fill_width()
            .max_height(240.)
            .overflow_y_scroll()
            .child(
                vstack()
                    .fill_width()
                    .margin_top(crate::scene::em(-0.125))
                    .children(rows),
            )
            .widget()
    }

    fn render_preview(
        &self,
        preview: &ProjectMovePreview,
        machine: &str,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let muted = |text: String| crate::typography::secondary(text, false, cx);
        let section =
            |caption: SmolStr, body: Widget| kids!(vstack().gap(4.0), heading(caption, cx), body);
        let unreachable = preview
            .blockers
            .iter()
            .any(|blocker| matches!(blocker, MoveBlocker::TargetUnreachable));
        let placeholder = if preview.default_root.is_empty() && unreachable {
            t!("root_needed", machine = machine)
        } else {
            t!("root_placeholder")
        };
        let location = kids!(
            vstack().gap(4.0),
            block().dbg("move-project-root").child(
                Input::new(&self.root)
                    .placeholder(placeholder)
                    .aria_label(t!("location"))
                    .disabled(self.busy),
            ),
            muted(ts!("root_hint", machine = machine))
        );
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
            kids!(vstack()
                .gap(4.0), block().dbg("move-project-ignored").child(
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
                            .on_activate(cx.handler(|dialog, checked: &bool, _, cx| {
                                dialog.include_ignored = *checked;
                                cx.changed();
                            })),
                    ), kids!(vstack()
                        .pad_left(24.0)
                        .text_code(cx)
                        .muted_fg(cx), ..preview
                                .ignored_files
                                .iter()
                                .take(IGNORED_SHOWN)
                                .map(|file| block().child(fade_text(file.clone()))), if more > 0 => crate::typography::secondary(
                                t!("ignored_more", count = more),
                                false,
                                cx,
                            )), muted(ts!("ignored_note")))
        });
        let blockers = (!preview.blockers.is_empty()).then(|| {
            section(
                t!("blocked").into(),
                vstack()
                    .gap(2.0)
                    .dbg("move-project-blockers")
                    .children(preview.blockers.iter().map(|blocker| {
                        block()
                            .text_secondary(false, cx)
                            .ink(cx.theme().danger_foreground)
                            .child(blocker_sentence(blocker, machine))
                    }))
                    .widget(),
            )
        });
        kids!(vstack()
            .gap(12.0), section(t!("location").into(), location.widget()), section(t!("code").into(), muted(code).widget()), section(
                t!("threads").into(),
                muted(threads).widget(),
            ), ..ignored.map(|ignored| section(t!("ignored").into(), ignored.widget())), if preview.relayed => section(
                    t!("path").into(),
                    muted(ts!("relayed")).widget(),
                ), ..blockers)
            .widget()
    }
}

impl Component for MoveProjectDialog {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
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
                Some(crate::typography::secondary(t!("asking"), false, cx).widget())
            }
            (Some(Preview::Failed(reason)), _) => Some(
                block()
                    .text_secondary(false, cx)
                    .ink(cx.theme().danger_foreground)
                    .child(t!("preview_failed", reason = reason.clone()))
                    .widget(),
            ),
            _ => None,
        };
        kids!(
            vstack().gap(12.0),
            heading(t!("machines"), cx),
            machines,
            ..lower,
            ..machine.map(|machine| {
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
            }),
            ..crate::motion::shown_if("move-project-working", self.busy, window, cx).map(
                |working| working.fold(crate::typography::secondary(t!("working"), false, cx)),
            ),
            ..crate::material::shown_error("move-project-error", self.error.clone(), window, cx,)
        )
    }
}

fn render_footer(dialog: &Model<MoveProjectDialog>, cx: &ClientUi) -> impl IntoWidget {
    let ready = dialog.read(cx).can_move();
    kids!(
        DialogActions::new(),
        Button::new("move-project-cancel")
            .disabled(dialog.read(cx).busy)
            .label(tr!("sidebar.cancel"))
            .on_activate(|_, window, cx| window.close_dialog(cx)),
        Button::new_dbg("move-project-apply")
            .primary()
            .disabled(!ready)
            .label(t!("action"))
            .on_activate(
                update_win_cb!(dialog => |dialog, window, cx| dialog.request_move(window, cx)),
            )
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
    crate::i18n::counted(&format!("{key}_one"), key, count as usize).into()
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
    store: Model<WorkspaceStore>,
    project_id: String,
    project_name: String,
    last: Option<ProjectMoveStatus>,
    ended: bool,
    asking: Option<bool>,
    error: Option<String>,
    _subscription: crate::session::Subscription,
}

pub(crate) fn open_progress(
    store: Model<WorkspaceStore>,
    project_id: String,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let Some((project_name, _)) = store.read(cx).project_summary(&project_id) else {
        return;
    };
    let title = ts!("progress_title", project = project_name.clone());
    let progress = cx.model(|cx| {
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
    fn status(&self, cx: &ClientUi) -> Option<ProjectMoveStatus> {
        self.store.read(cx).project_move(&self.project_id).cloned()
    }

    fn outcome(&self, cx: &ClientUi) -> Option<EndedProjectMove> {
        let move_id = self
            .status(cx)
            .or_else(|| self.last.clone())
            .map(|status| status.move_id)?;
        self.store.read(cx).ended_project_move(&move_id).cloned()
    }

    fn report(
        &mut self,
        task: crate::session::Task<Result<tcode_protocol::CommandResponse, ProtocolError>>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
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
                    cx.changed();
                    window.refresh();
                });
            }
        })
        .detach();
    }

    fn ask(&mut self, force: bool, window: &mut Surface, cx: &mut ModelCx<Self>) {
        self.asking = Some(force);
        cx.changed();
        window.refresh();
    }

    fn answer(&mut self, cancel: bool, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let Some(force) = self.asking.take() else {
            return;
        };
        cx.changed();
        window.refresh();
        if cancel {
            let task = self.store.update(cx, |store, cx| {
                store.cancel_project_move(self.project_id.clone(), force, cx)
            });
            self.report(task, window, cx);
        }
    }

    fn try_again(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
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

impl Component for MoveProgress {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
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
            return kids!(
                vstack().gap(12.0).pad_y(8.0),
                block()
                    .text_body(false, cx)
                    .dbg("move-project-status")
                    .child(line),
                ..self.error.clone().map(|error| {
                    block()
                        .text_secondary(false, cx)
                        .ink(cx.theme().danger_foreground)
                        .child(error)
                })
            )
            .widget();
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
            return kids!(
                vstack().gap(12.0).pad_y(8.0),
                block()
                    .text_body(false, cx)
                    .font_semibold()
                    .child(title.into_owned()),
                crate::typography::secondary(description.into_owned(), false, cx,)
            )
            .widget();
        }
        let bytes = (status.total > 0).then(|| {
            ts!(
                "bytes",
                done = format_size(status.done),
                total = format_size(status.total)
            )
        });
        kids!(vstack()
            .gap(12.0)
            .pad_y(8.0), block()
                    .text_body(false, cx)
                    .dbg("move-project-status")
                    .child(status_line(&status, &machine, LineForm::Dialog)), status_bar("move-project-progress", &status, cx), ..bytes.map(|bytes| crate::typography::secondary(bytes, false, cx)), if status.commit_unknown => crate::typography::secondary(
                    t!("commit_unknown", machine = machine),
                    false,
                    cx,
                ), ..crate::material::shown_error(
                "move-progress-error",
                self.error.clone(),
                window,
                cx,
            ))
            .widget()
    }
}

fn render_progress_footer(progress: &Model<MoveProgress>, cx: &ClientUi) -> Widget {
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
        return kids!(DialogActions::new(), Button::new_dbg("move-progress-keep")
                    .label(t!("keep_moving"))
                    .on_activate(crate::update_win_cb!(progress => |progress, window, cx| progress.answer(false, window, cx))), Button::new_dbg("move-progress-confirm")
                    .danger()
                    .label(t_if!(force, "force", "cancel"))
                    .on_activate(crate::update_win_cb!(progress => |progress, window, cx| progress.answer(true, window, cx))))
            .widget();
    }
    let actions = DialogActions::new().child(
        Button::new("move-progress-close")
            .label(t!("close"))
            .on_activate(|_, window, cx| window.close_dialog(cx)),
    );
    if ended {
        return actions.widget();
    }
    use crate::dsl::ParentUiExt as _;
    actions
        .child_if(paused && !commit_unknown, || {
            Button::new("move-progress-retry")
                .label(t!("try_again"))
                .on_activate(crate::update_win_cb!(progress => |progress, window, cx| progress.try_again(window, cx)))
        })
        .child(if commit_unknown {
            Button::new("move-progress-force")
                .danger()
                .disabled(cancelling)
                .label(t!("force"))
                .on_activate(crate::update_win_cb!(progress => |progress, window, cx| progress.ask(true, window, cx)))
        } else {
            Button::new_dbg("move-progress-cancel")
                .disabled(cancelling)
                .label(t!("cancel"))
                .on_activate(crate::update_win_cb!(progress => |progress, window, cx| progress.ask(false, window, cx)))
        })
        .widget()
}

#[cfg(test)]
mod tests;
