use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tcode_services::store::{Migration, MigrationPhase, MigrationProgress, SessionStore};
use tcode_ui::overlay::{DialogActions, OverlayExt as _};
use tcode_ui::theme::{self, ActiveTheme as _, ThemeMode};
use tcode_ui::widgets::{Button, Progress};
use tcode_ui::{
    ClientWindow,
    scene::{Build as _, Component, Container as _, Decorate as _, IntoWidget, block},
    session::{ClientUi, Model, ModelCx, Surface},
};

enum Status {
    Running(Option<MigrationProgress>),
    Quitting,
    Failed(String),
}

struct MigrationView {
    status: Status,
    cancel: Arc<AtomicBool>,
    data_dir: String,
}

struct Running {
    view: Model<MigrationView>,
    cancel: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Backdrop;

impl Component for Backdrop {
    fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
        block().fill()
    }
}

enum Update {
    Progress(MigrationProgress),
    Done(std::io::Result<Migration>),
}

pub(crate) fn run(
    window: &mut Surface,
    cx: &mut ClientUi,
    store: SessionStore,
    content: ClientWindow,
    appearance: Option<tcode_ui::settings::ThemeMode>,
    start: impl FnOnce(&mut Surface, &mut ClientUi) -> std::io::Result<()> + 'static,
) {
    let cancel = Arc::new(AtomicBool::new(false));
    let view = cx.model(|_| MigrationView {
        status: Status::Running(None),
        cancel: cancel.clone(),
        data_dir: store.root().display().to_string(),
    });

    let (updates, received) = async_channel::unbounded();
    let spawned = std::thread::Builder::new()
        .name("tcode-migration".into())
        .spawn({
            let cancel = cancel.clone();
            move || {
                let progress = updates.clone();
                let result = store.migrate(
                    |value| {
                        let _ = progress.try_send(Update::Progress(value));
                    },
                    &cancel,
                );
                let _ = updates.try_send(Update::Done(result));
            }
        });
    let (worker, error) = match spawned {
        Ok(worker) => (Some(worker), None),
        Err(error) => (None, Some(error)),
    };
    cx.set_global(Running {
        view: view.clone(),
        cancel,
        worker,
    });
    content.open(window, cx, &tcode_ui::tr!("app.name"), |_, cx| {
        cx.model(|_| Backdrop)
    });
    match appearance {
        Some(tcode_ui::settings::ThemeMode::Light) => {
            theme::change_mode(ThemeMode::Light, Some(window), cx)
        }
        Some(tcode_ui::settings::ThemeMode::Dark) => {
            theme::change_mode(ThemeMode::Dark, Some(window), cx)
        }
        Some(tcode_ui::settings::ThemeMode::System) | None => {}
    }
    let content = view.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let content = content.clone();
        dialog
            .title(tcode_ui::tr!("migration.title").into_owned())
            .close_button(false)
            .overlay_closable(false)
            .keyboard(false)
            .content(move |body, _, _| body.child(content.clone()))
            .footer(
                DialogActions::new().child(
                    Button::new("migration-quit")
                        .label(tcode_ui::tr!("quit.confirm"))
                        .on_activate(|_, _, cx| {
                            quit(cx);
                        }),
                ),
            )
    });
    crate::MainWindow::show(cx);

    if let Some(error) = error {
        fail(&view, error.to_string(), cx);
        return;
    }
    cx.spawn(async move |cx| {
        while let Ok(mut update) = received.recv().await {
            while let Ok(next) = received.try_recv() {
                update = next;
            }
            match update {
                Update::Progress(progress) => view.update(cx, |view, cx| {
                    if let Status::Running(shown) = &mut view.status {
                        *shown = Some(progress);
                        cx.changed();
                    }
                }),
                Update::Done(result) => {
                    let _ = cx.with_surface(|window, cx| finish(result, &view, window, start, cx));
                    return;
                }
            }
        }
        cx.update(|cx| fail(&view, "Migration worker disconnected".into(), cx));
    })
    .detach();
}

fn finish(
    result: std::io::Result<Migration>,
    view: &Model<MigrationView>,
    window: &mut Surface,
    start: impl FnOnce(&mut Surface, &mut ClientUi) -> std::io::Result<()>,
    cx: &mut ClientUi,
) {
    let quitting = matches!(view.read(cx).status, Status::Quitting);
    match result {
        Err(error) => {
            log::error!("migration failed: {error}");
            fail(view, error.to_string(), cx);
            if quitting {
                crate::exit(cx);
            }
        }
        Ok(Migration::Cancelled) => crate::exit(cx),
        Ok(Migration::Completed) if quitting => crate::exit(cx),
        Ok(Migration::Completed) => match start(window, cx) {
            Ok(()) => {
                cx.remove_global::<Running>();
            }
            Err(error) => {
                log::error!("the local host did not start after the migration: {error}");
                fail(view, error.to_string(), cx);
            }
        },
    }
}

fn fail(view: &Model<MigrationView>, reason: String, cx: &mut ClientUi) {
    cx.global::<std::rc::Rc<crate::Desktop>>().failed.set(true);
    view.update(cx, |view, cx| {
        view.status = Status::Failed(reason);
        cx.changed();
    });
}

pub(crate) fn quit(cx: &mut ClientUi) -> bool {
    let Some(running) = cx.try_global::<Running>() else {
        return false;
    };
    let view = running.view.clone();
    view.update(cx, |view, cx| match view.status {
        Status::Running(_) => {
            view.cancel.store(true, Ordering::Relaxed);
            view.status = Status::Quitting;
            cx.changed();
        }
        Status::Quitting => {}
        Status::Failed(_) => crate::exit(cx),
    });
    true
}

impl Component for MigrationView {
    fn view(&mut self, _: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let theme = cx.theme();
        let (percent, line, failed) = match &self.status {
            Status::Running(progress) => (
                progress.as_ref().map_or(0., overall_percent),
                progress.as_ref().map_or_else(
                    || phase_line(MigrationPhase::Scanning, None, &self.data_dir),
                    |progress| phase_line(progress.phase, Some(progress), &self.data_dir),
                ),
                false,
            ),
            Status::Quitting => (0., tcode_ui::tr!("migration.quitting").into_owned(), false),
            Status::Failed(reason) => (
                0.,
                tcode_ui::tr!("migration.failed", reason = reason.clone()).into_owned(),
                true,
            ),
        };
        let quitting = matches!(self.status, Status::Quitting);
        block()
            .vertical()
            .gap(12.)
            .text_size(13.)
            .child(block().ink(theme.muted_foreground).child(tcode_ui::tr!(
                "migration.description",
                path = self.data_dir.clone()
            )))
            .when(!failed, |column| {
                column.child(
                    Progress::new("migration-progress")
                        .value(percent)
                        .loading(quitting),
                )
            })
            .child(
                block()
                    .ink(if failed {
                        theme.danger_foreground
                    } else {
                        theme.muted_foreground
                    })
                    .child(line),
            )
    }
}

fn overall_percent(progress: &MigrationProgress) -> f32 {
    let fraction = |done: u64, total: u64| {
        if total == 0 {
            1.
        } else {
            (done as f32 / total as f32).min(1.)
        }
    };
    let phase = fraction(progress.bytes_done, progress.bytes_total);
    match progress.phase {
        MigrationPhase::Relocating if progress.bytes_total == 0 => {
            fraction(progress.threads_done as u64, progress.threads_total as u64) * 100.
        }
        MigrationPhase::Relocating => phase * 100.,
        MigrationPhase::Scanning => 0.,
        MigrationPhase::Importing => phase * 100.,
        MigrationPhase::Publishing | MigrationPhase::Archiving => 100.,
    }
}

fn phase_line(
    phase: MigrationPhase,
    progress: Option<&MigrationProgress>,
    data_dir: &str,
) -> String {
    let counts = |key: &str| {
        let progress = progress.copied().unwrap_or(MigrationProgress {
            phase,
            threads_done: 0,
            threads_total: 0,
            bytes_done: 0,
            bytes_total: 0,
        });
        tcode_ui::tr!(
            key,
            done = progress.threads_done,
            total = progress.threads_total,
            bytes = tcode_ui::format_size(progress.bytes_done),
            total_bytes = tcode_ui::format_size(progress.bytes_total),
            path = data_dir
        )
        .into_owned()
    };
    match phase {
        MigrationPhase::Relocating if progress.is_some_and(|progress| progress.bytes_total > 0) => {
            counts("migration.relocating_copy")
        }
        MigrationPhase::Relocating => {
            tcode_ui::tr!("migration.relocating", path = data_dir).into_owned()
        }
        MigrationPhase::Scanning => tcode_ui::tr!("migration.scanning").into_owned(),
        MigrationPhase::Importing => counts("migration.importing"),
        MigrationPhase::Publishing => tcode_ui::tr!("migration.publishing").into_owned(),
        MigrationPhase::Archiving => tcode_ui::tr!("migration.archiving").into_owned(),
    }
}
