use crate::ui_prelude::*;
use std::collections::HashMap;
use std::path::PathBuf;

use crate::overlay::DialogActions;
use crate::sizing::fit_viewport;
use crate::widgets::input::{Input, InputEvent, InputState};
use crate::widgets::progress::Progress;
use gpui::{ClickEvent, ScrollHandle};
use gpui_base::StyledExt as _;
use gpui_base::actions::{Confirm, SelectDown, SelectUp};

use crate::store::{TopicKind, WorkspaceStore, observe_store_topics};
use crate::time::humanize_ago;
use tcode_core::settings::ProjectStart;
use tcode_protocol::{
    BuildVersion, CommandResponse, DirectoryListing, ExternalHistory, ExternalImportState,
    ExternalThread, ProjectCloneState, RecentDir, SourceTool,
};

crate::tr_scope!("sidebar.");
gpui::actions!(add_project, [CompleteFolder]);

const CONTEXT: &str = "AddProject";

pub(crate) fn init(cx: &mut App) {
    let field = Some("AddProject > Input");
    cx.bind_keys([
        gpui::KeyBinding::new("up", SelectUp, field),
        gpui::KeyBinding::new("down", SelectDown, field),
        gpui::KeyBinding::new("enter", Confirm { secondary: false }, field),
        crate::shortcut::secondary("secondary-enter", Confirm { secondary: true }, field, cx),
        gpui::KeyBinding::new("tab", CompleteFolder, field),
    ]);
}

const ROW_HEIGHT: f32 = 32.;
const LIST_HEIGHT: f32 = 340.;
const LIST_CHROME: f32 = 300.;

#[derive(Default)]
struct FolderBrowser {
    requested: Option<String>,
    generation: u64,
    answer: Option<(String, Result<DirectoryListing, String>)>,
}

impl FolderBrowser {
    fn answer_for(&self, directory: &str) -> Option<&Result<DirectoryListing, String>> {
        self.answer
            .as_ref()
            .filter(|(answered, _)| answered == directory)
            .map(|(_, answer)| answer)
    }
}

enum RecentState {
    Loading,
    Ready(ExternalHistory),
    Failed(String),
}

#[derive(Clone)]
enum Row {
    Clone {
        parent: String,
        name: String,
        in_new_dir: bool,
    },
    Recent(RecentDir),
    Up(String),
    Folder {
        name: String,
        target: String,
        project: bool,
    },
    Create {
        parent: String,
        name: String,
        in_new_dir: bool,
    },
}

#[derive(Clone, PartialEq, Debug)]
enum RowKey {
    Clone,
    Recent(PathBuf),
    Up,
    Folder(String),
    Create,
}

impl Row {
    fn key(&self) -> RowKey {
        match self {
            Row::Clone { .. } => RowKey::Clone,
            Row::Recent(recent) => RowKey::Recent(recent.path.clone()),
            Row::Up(_) => RowKey::Up,
            Row::Folder { name, .. } => RowKey::Folder(name.clone()),
            Row::Create { .. } => RowKey::Create,
        }
    }
}

struct Rows {
    rows: Vec<Row>,
    directory: String,
    folders_from: usize,
    recents_from: Option<usize>,
    filter: String,
    waiting: bool,
    error: Option<String>,
    new_folder_missing: bool,
}

enum Primary {
    Add {
        root: String,
        project: bool,
    },
    Recent(RecentDir),
    Create {
        parent: Option<String>,
        name: String,
    },
    Clone {
        parent: Option<String>,
        name: String,
    },
    Nothing,
}

pub(super) struct AddProjectDialog {
    store: Entity<WorkspaceStore>,
    path_input: Entity<InputState>,
    recent: RecentState,
    error: Option<String>,
    pending_created_project: Option<String>,
    clone_parent: Option<String>,
    starting_clone: bool,
    folders: FolderBrowser,
    highlight: Option<RowKey>,
    list_scroll: ScrollHandle,
    _subscriptions: Vec<gpui::Subscription>,
}

pub(super) fn open(store: Entity<WorkspaceStore>, window: &mut Window, cx: &mut App) {
    let dialog = cx.new(|cx| AddProjectDialog::new(store, window, cx));
    show(dialog, window, cx);
}

pub(super) fn open_clone(
    store: Entity<WorkspaceStore>,
    project_id: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(clone) = store.read(cx).project_clone(project_id).cloned() else {
        return;
    };
    let dialog = cx.new(|cx| {
        let mut dialog = AddProjectDialog::new(store, window, cx);
        dialog.clone_parent = clone
            .root
            .parent()
            .map(|parent| parent.to_string_lossy().into_owned());
        dialog.pending_created_project = Some(clone.project_id);
        dialog.path_input.update(cx, |input, cx| {
            input.replace_all(clone.url, window, cx);
        });
        dialog.refresh_folders(cx);
        dialog.follow_clone(window, cx);
        dialog
    });
    show(dialog, window, cx);
}

fn show(dialog: Entity<AddProjectDialog>, window: &mut Window, cx: &mut App) {
    dialog.update(cx, |dialog, cx| dialog.scan(cx));
    window.open_entity_dialog(cx, dialog, |builder, dialog, _, cx| {
        let confirm = dialog.clone();
        builder
            .wide()
            .title(ts!("add_project"))
            .footer(render_add_footer(&dialog, cx))
            .on_ok(move |_, window, cx| {
                confirm.update(cx, |dialog, cx| dialog.confirm(false, window, cx));
                false
            })
    });
}

impl AddProjectDialog {
    fn new(store: Entity<WorkspaceStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let placeholder = match store.read(cx).remote_host_name() {
            Some(host) => {
                ts!("add_project_placeholder_host", host = host)
            }
            None => ts!("add_project_placeholder"),
        };
        let path_input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscriptions = vec![
            cx.subscribe(&path_input, |dialog, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    dialog.highlight = None;
                    dialog.error = None;
                    dialog.refresh_folders(cx);
                    cx.notify();
                }
            }),
            cx.subscribe_in(
                &store,
                window,
                |dialog, _, change: &crate::store::StoreChange, window, cx| match change.topic {
                    TopicKind::Index => dialog.open_created_project(window, cx),
                    TopicKind::ProjectClones => dialog.follow_clone(window, cx),
                    _ => {}
                },
            ),
        ];
        let mut dialog = Self {
            pending_created_project: None,
            clone_parent: None,
            starting_clone: false,
            folders: FolderBrowser::default(),
            highlight: None,
            list_scroll: ScrollHandle::new(),
            _subscriptions: subscriptions,
            store,
            path_input,
            recent: RecentState::Loading,
            error: None,
        };
        dialog.refresh_folders(cx);
        dialog
    }

    fn typed(&self, cx: &App) -> String {
        self.path_input.read(cx).value().to_string()
    }

    fn path(&self, cx: &App) -> String {
        let typed = self.typed(cx);
        let trimmed = typed.trim_start();
        if trimmed.is_empty() || is_absolute(trimmed) {
            return typed;
        }
        let new_dir = self.store.read(cx).settings_ref().new_project_dir();
        format!("{}{trimmed}", with_separator(new_dir))
    }

    fn clone_name(&self, cx: &App) -> Option<String> {
        tcode_core::git::clone_folder_name(&self.typed(cx)).map(str::to_owned)
    }

    fn browsed(&self, cx: &App) -> (String, String) {
        if self.clone_name(cx).is_some() {
            let parent = self.clone_parent.clone().unwrap_or_else(|| {
                let settings = self.store.read(cx).settings_ref();
                settings.new_project_dir().to_owned()
            });
            return (parent, String::new());
        }
        browse_target(&self.path(cx), &self.start_directory(cx))
    }

    fn host_clones(&self, cx: &App) -> bool {
        self.store
            .read(cx)
            .host_takes(BuildVersion::clones_projects)
    }

    fn start_directory(&self, cx: &App) -> String {
        self.store
            .read(cx)
            .settings_ref()
            .project_start_dir()
            .to_owned()
    }

    fn folder_path(&self, parent: Option<&str>, name: &str, cx: &App) -> String {
        let new_dir = self.store.read(cx).settings_ref().new_project_dir();
        format!("{}{name}", with_separator(parent.unwrap_or(new_dir)))
    }

    fn is_new_project_dir(&self, directory: &str, cx: &App) -> bool {
        let new_dir = self.store.read(cx).settings_ref().new_project_dir();
        trim_trailing_separators(directory) == trim_trailing_separators(new_dir)
    }

    fn refresh_folders(&mut self, cx: &mut Context<Self>) {
        let typed = self.typed(cx);
        let (directory, _) = self.browsed(cx);
        if self.folders.requested.as_ref() == Some(&directory) {
            return;
        }
        self.folders.requested = Some(directory.clone());
        self.folders.generation += 1;
        let fall_back_home = typed.trim().is_empty()
            && self.store.read(cx).settings_ref().project_start == ProjectStart::NewProjectDir
            && self.is_new_project_dir(&directory, cx);
        self.list_folders(directory.clone(), directory, fall_back_home, cx);
    }

    fn list_folders(
        &mut self,
        directory: String,
        path: String,
        fall_back_home: bool,
        cx: &mut Context<Self>,
    ) {
        let generation = self.folders.generation;
        let listing = self
            .store
            .update(cx, |store, cx| store.browse_directories(path, cx));
        cx.spawn_then(listing, move |dialog, listing, cx| {
            if dialog.folders.generation != generation {
                return;
            }
            if listing.is_err() && fall_back_home {
                dialog.list_folders(directory, "~".to_owned(), false, cx);
                return;
            }
            dialog.folders.answer = Some((directory, listing));
            cx.notify();
        });
    }

    fn enter_folder(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        self.highlight = None;
        let cloning = self.clone_name(cx).is_some();
        if cloning {
            self.clone_parent = Some(path.clone());
        }
        self.path_input.update(cx, |input, cx| {
            if !cloning {
                input.replace_all(path, window, cx);
            }
            input.focus(window, cx);
        });
        self.refresh_folders(cx);
        self.list_scroll.scroll_to_item(0);
        cx.notify();
    }

    fn scan(&mut self, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let recent = store.update(cx, |store, cx| store.scan_external_history(cx));
        cx.spawn_then(recent, move |dialog, recent, cx| {
            dialog.recent = match recent {
                Ok(recent) => RecentState::Ready(recent),
                Err(error) => RecentState::Failed(error),
            };
            cx.notify();
        });
    }

    fn rows(&self, cx: &App) -> Rows {
        let typed = self.typed(cx);
        let (directory, filter) = self.browsed(cx);
        let mut rows = Vec::new();
        if let Some(name) = self.clone_name(cx).filter(|_| self.host_clones(cx)) {
            rows.push(Row::Clone {
                in_new_dir: self.is_new_project_dir(&directory, cx),
                parent: directory.clone(),
                name,
            });
        }
        let mut recents_from = None;
        if typed.trim().is_empty()
            && let RecentState::Ready(recent) = &self.recent
            && !recent.dirs.is_empty()
        {
            recents_from = Some(rows.len());
            rows.extend(recent.dirs.iter().cloned().map(Row::Recent));
        }
        let folders_from = rows.len();
        let answer = self.folders.answer_for(&directory);
        let name = filter.trim();
        let mut shown = None;
        let mut exact = false;
        if let Some(Ok(listing)) = answer {
            let listed = with_separator(&listing.directory.to_string_lossy());
            let separator = separator_of(&listed);
            let projects = self.store.read(cx).projects();
            if let Some(parent) = &listing.parent {
                rows.push(Row::Up(with_separator(&parent.to_string_lossy())));
            }
            for name in matching_folders(&listing.entries, &filter) {
                let target = format!("{listed}{name}{separator}");
                let root = PathBuf::from(trim_trailing_separators(&target));
                rows.push(Row::Folder {
                    name: name.clone(),
                    project: projects.iter().any(|project| project.root == root),
                    target,
                });
            }
            exact = listing
                .entries
                .iter()
                .any(|entry| entry.to_lowercase() == name.to_lowercase());
            shown = Some(listed);
        }
        let error = match answer {
            Some(Err(error)) => Some(error.clone()),
            _ => None,
        };
        let new_folder_missing = error.is_some() && self.is_new_project_dir(&directory, cx);
        let listed = matches!(answer, Some(Ok(_)));
        if is_folder_name(name) && ((listed && !exact) || new_folder_missing) {
            rows.push(Row::Create {
                in_new_dir: self.is_new_project_dir(&directory, cx),
                parent: directory.clone(),
                name: name.to_owned(),
            });
        }
        Rows {
            rows,
            directory: shown.unwrap_or(directory),
            folders_from,
            recents_from,
            filter,
            waiting: answer.is_none(),
            error: error.filter(|_| !new_folder_missing),
            new_folder_missing,
        }
    }

    fn highlighted(&self, rows: &Rows) -> Option<usize> {
        if let Some(index) = self
            .highlight
            .as_ref()
            .and_then(|key| rows.rows.iter().position(|row| row.key() == *key))
        {
            return Some(index);
        }
        if matches!(rows.rows.first(), Some(Row::Clone { .. })) {
            return Some(0);
        }
        if rows.filter.trim().is_empty() {
            return None;
        }
        rows.rows
            .iter()
            .position(|row| matches!(row, Row::Folder { .. }))
            .or_else(|| {
                rows.rows
                    .iter()
                    .position(|row| matches!(row, Row::Create { .. }))
            })
    }

    fn primary(&self, rows: &Rows, highlighted: Option<usize>, cx: &App) -> Primary {
        match highlighted.and_then(|index| rows.rows.get(index)) {
            Some(Row::Recent(recent)) => return Primary::Recent(recent.clone()),
            Some(Row::Create {
                parent,
                name,
                in_new_dir,
            }) => {
                return Primary::Create {
                    parent: (!in_new_dir).then(|| parent.clone()),
                    name: name.clone(),
                };
            }
            Some(Row::Clone {
                parent,
                name,
                in_new_dir,
            }) => {
                return Primary::Clone {
                    parent: (!in_new_dir).then(|| parent.clone()),
                    name: name.clone(),
                };
            }
            Some(Row::Folder { target, .. }) if let Some(name) = self.clone_name(cx) => {
                return if self.host_clones(cx) {
                    Primary::Clone {
                        parent: Some(target.clone()),
                        name,
                    }
                } else {
                    Primary::Nothing
                };
            }
            Some(Row::Folder {
                target, project, ..
            }) => {
                return Primary::Add {
                    root: trim_trailing_separators(target).to_owned(),
                    project: *project,
                };
            }
            Some(Row::Up(_)) | None => {}
        }
        let typed = self.path(cx);
        let typed = typed.trim();
        if typed.is_empty() || self.clone_name(cx).is_some() {
            return Primary::Nothing;
        }
        let project = rows.filter.is_empty()
            && matches!(
                self.folders.answer_for(&browse_target(typed, "").0),
                Some(Ok(listing)) if self
                    .store
                    .read(cx)
                    .projects()
                    .iter()
                    .any(|project| project.root == listing.directory)
            );
        Primary::Add {
            root: trim_trailing_separators(typed).to_owned(),
            project,
        }
    }

    fn confirm(&mut self, secondary: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.cloning(cx).is_some() {
            return;
        }
        let rows = self.rows(cx);
        let highlighted = self.highlighted(&rows);
        if !secondary {
            match highlighted.and_then(|index| rows.rows.get(index)) {
                Some(Row::Up(target)) | Some(Row::Folder { target, .. }) => {
                    let target = target.clone();
                    self.enter_folder(target, window, cx);
                    return;
                }
                _ => {}
            }
        }
        let primary = self.primary(&rows, highlighted, cx);
        self.run(primary, window, cx);
    }

    fn run(&mut self, primary: Primary, window: &mut Window, cx: &mut Context<Self>) {
        match primary {
            Primary::Add { root, .. } => self.create_draft(PathBuf::from(root), window, cx),
            Primary::Recent(recent) => self.choose_recent(recent, window, cx),
            Primary::Create { parent, name } => self.create_new_project(name, parent, window, cx),
            Primary::Clone { parent, name } => self.start_clone(name, parent, window, cx),
            Primary::Nothing => {}
        }
    }

    fn on_confirm(&mut self, action: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm(action.secondary, window, cx);
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let rows = self.rows(cx);
        if let Some(index) = self.highlighted(&rows).filter(|index| *index > 0) {
            self.move_highlight(index - 1, &rows, cx);
        }
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let rows = self.rows(cx);
        let Some(last) = rows.rows.len().checked_sub(1) else {
            return;
        };
        let next = self
            .highlighted(&rows)
            .map_or(0, |index| (index + 1).min(last));
        self.move_highlight(next, &rows, cx);
    }

    fn complete_folder(&mut self, _: &CompleteFolder, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        let chosen = self
            .highlight
            .as_ref()
            .and_then(|key| rows.rows.iter().find(|row| row.key() == *key));
        let first = || {
            rows.rows
                .iter()
                .find(|row| matches!(row, Row::Folder { .. }))
                .filter(|_| !rows.filter.is_empty())
        };
        match chosen.or_else(first) {
            Some(Row::Folder { target, .. }) => {
                let target = target.clone();
                self.enter_folder(target, window, cx);
            }
            _ => cx.propagate(),
        }
    }

    fn move_highlight(&mut self, index: usize, rows: &Rows, cx: &mut Context<Self>) {
        self.highlight = rows.rows.get(index).map(Row::key);
        self.list_scroll.scroll_to_item(child_index(rows, index));
        cx.notify();
    }

    fn click_row(
        &mut self,
        key: &RowKey,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.rows(cx);
        let Some(index) = rows.rows.iter().position(|row| row.key() == *key) else {
            return;
        };
        match rows.rows[index].clone() {
            Row::Up(_) | Row::Folder { .. } | Row::Create { .. } | Row::Clone { .. }
                if event.click_count() >= 2 => {}
            Row::Up(target) | Row::Folder { target, .. } => self.enter_folder(target, window, cx),
            Row::Create { .. } | Row::Clone { .. } => {
                let primary = self.primary(&rows, Some(index), cx);
                self.run(primary, window, cx);
            }
            Row::Recent(_) => {
                self.highlight = Some(key.clone());
                if event.click_count() >= 2 {
                    let primary = self.primary(&rows, Some(index), cx);
                    self.run(primary, window, cx);
                }
                cx.notify();
            }
        }
    }

    fn create_draft(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let create = self
            .store
            .update(cx, |store, cx| store.create_project(root, cx));
        self.open_when_created(create, window, cx);
    }

    fn create_new_project(
        &mut self,
        name: String,
        parent: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let create = self
            .store
            .update(cx, |store, cx| store.create_new_project(name, parent, cx));
        self.open_when_created(create, window, cx);
    }

    fn start_clone(
        &mut self,
        name: String,
        parent: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let url = self.typed(cx).trim().to_owned();
        self.error = None;
        self.starting_clone = true;
        let start = self
            .store
            .update(cx, |store, cx| store.clone_project(url, name, parent, cx));
        cx.spawn_in_then(window, start, move |dialog, response, window, cx| {
            dialog.starting_clone = false;
            match response {
                Ok(CommandResponse::ProjectId(Some(id))) => {
                    let listed = dialog.store.read(cx).project_clone(&id).is_some();
                    dialog.pending_created_project = Some(id);
                    if listed {
                        dialog.follow_clone(window, cx);
                    }
                    dialog.open_created_project(window, cx);
                }
                Ok(_) => dialog.error = Some(ts!("create_project_no_response")),
                Err(error) => dialog.error = Some(error.message),
            }
            cx.notify();
        });
        cx.notify();
    }

    fn cloning(&self, cx: &App) -> Option<(Option<PathBuf>, String)> {
        if self.starting_clone {
            return Some((None, String::new()));
        }
        let id = self.pending_created_project.as_ref()?;
        let clone = self.store.read(cx).project_clone(id)?;
        match &clone.state {
            ProjectCloneState::Running { progress } => {
                Some((Some(clone.root.clone()), progress.clone()))
            }
            ProjectCloneState::Failed { .. } => None,
        }
    }

    fn follow_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let Some(id) = self.pending_created_project.clone() else {
            return;
        };
        let store = self.store.read(cx);
        match store.project_clone(&id).map(|clone| clone.state.clone()) {
            Some(ProjectCloneState::Running { .. }) => return,
            Some(ProjectCloneState::Failed { message }) => {
                self.error = Some(message);
                self.stop_clone(cx);
            }
            None if store.project_root(&id).is_some() => return,
            None => {}
        }
        self.pending_created_project = None;
        self.folders.requested = None;
        self.refresh_folders(cx);
        self.path_input
            .update(cx, |input, cx| input.focus(window, cx));
    }

    fn stop_clone(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.pending_created_project.clone() {
            self.store
                .update(cx, |store, cx| store.cancel_project_clone(id, cx))
                .detach();
        }
    }

    fn render_cloning(&self, progress: String, height: Pixels, cx: &App) -> AnyElement {
        kids!(
            v_flex()
                .id("add-project-cloning")
                .w_full()
                .h(height)
                .justify_center()
                .gap_3(),
            Progress::new("add-project-clone-progress").loading(true),
            div()
                .dbg("add-project-clone-line")
                .min_h(px(ROW_HEIGHT))
                .text_code(cx)
                .child(progress),
            crate::typography::secondary(t!("clone_keeps_running"), false, cx)
        )
        .into_any_element()
    }

    fn open_when_created(
        &mut self,
        create: gpui::Task<Result<CommandResponse, tcode_protocol::ProtocolError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.error = None;
        cx.spawn_in_then(
            window,
            create,
            move |dialog, response, window, cx| match response {
                Ok(CommandResponse::ProjectId(Some(id))) => {
                    dialog.pending_created_project = Some(id);
                    dialog.open_created_project(window, cx);
                }
                Ok(_) => dialog.fail(ts!("create_project_no_response"), cx),
                Err(error) => dialog.fail(error.message, cx),
            },
        );
        cx.notify();
    }

    fn open_created_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.pending_created_project.as_ref() else {
            return;
        };
        let Some(root) = self.store.read(cx).project_root(id) else {
            return;
        };
        let id = self.pending_created_project.take().unwrap();
        self.store
            .update(cx, |store, cx| store.start_draft(id, root, cx));
        window.close_dialog(cx);
    }

    fn fail(&mut self, reason: String, cx: &mut Context<Self>) {
        self.error = Some(ts!("path_rejected", reason = reason));
        cx.notify();
    }

    fn choose_recent(&mut self, recent: RecentDir, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        let path = recent.path.clone();
        let create = self
            .store
            .update(cx, |store, cx| store.create_project(path, cx));
        let threads = recent.threads;
        let store = self.store.clone();
        cx.spawn_in(window, async move |this, cx| {
            let project_id = match create.await {
                Ok(CommandResponse::ProjectId(Some(project_id))) => project_id,
                Ok(other) => {
                    let _ = this.update_in(cx, |dialog, _, cx| {
                        dialog.fail(format!("unexpected create-project response: {other:?}"), cx);
                    });
                    return;
                }
                Err(error) => {
                    let _ = this.update_in(cx, |dialog, _, cx| dialog.fail(error.message, cx));
                    return;
                }
            };
            let import = store.update(cx, |store, cx| {
                store.watch_external_import(&project_id);
                store.start_external_import(&project_id, threads, cx)
            });
            let started = import.await;
            if !matches!(started, Ok(CommandResponse::ExternalImportStarted(true))) {
                store.update(cx, |store, _cx| {
                    store.unwatch_external_import(&project_id);
                });
                let reason = match started {
                    Err(error) => error.message,
                    _ => ts!("import_refused"),
                };
                let _ = this.update_in(cx, |dialog, _, cx| {
                    dialog.error = Some(ts!("import_failed", reason = reason));
                    cx.notify();
                });
                return;
            }
            let _ = this.update_in(cx, |dialog, window, cx| {
                window.close_dialog(cx);
                let store = dialog.store.clone();
                let progress = cx.new(|cx| ImportProgress::new(store, project_id, cx));
                window.open_entity_dialog(cx, progress, |builder, _, _, _| {
                    builder
                        .title(ts!("importing"))
                        .close_button(false)
                        .overlay_closable(false)
                        .keyboard(false)
                });
            });
        })
        .detach();
    }

    fn render_row(
        &self,
        index: usize,
        row: &Row,
        highlighted: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let (icon, label, trailing, accent): (IconName, AnyElement, Option<AnyElement>, bool) =
            match row {
                Row::Recent(recent) => {
                    let name = recent
                        .path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| recent.path.display().to_string());
                    let ago = humanize_ago(
                        self.store
                            .read(cx)
                            .host_now_secs(cx)
                            .saturating_sub(recent.last_active_ms / 1000),
                    );
                    let count = recent.threads.len();
                    let tag = if count == 1 {
                        ts!("recent_import_count_one")
                    } else {
                        ts!("recent_import_count", count = count)
                    };
                    (
                        IconName::History,
                        kids!(
                            h_flex().min_w_0().gap_2(),
                            div().flex_none().font_bold().child(fade_text(name)),
                            div()
                                .min_w_0()
                                .text_secondary(false, cx)
                                .overflow_hidden()
                                .child(fade_text(recent.path.display().to_string()))
                        )
                        .into_any_element(),
                        Some(
                            kids!(
                                h_flex().gap_2(),
                                tag_chip(tag, cx),
                                crate::typography::secondary(fade_text(ago), false, cx)
                            )
                            .into_any_element(),
                        ),
                        false,
                    )
                }
                Row::Clone { parent, name, .. } => (
                    IconName::Plus,
                    fade_box(ts!(
                        "clone_row",
                        path = trim_trailing_separators(parent).to_owned(),
                        name = name.clone()
                    ))
                    .into_any_element(),
                    None,
                    true,
                ),
                Row::Up(_) => (
                    IconName::CornerLeftUp,
                    div().child("..").into_any_element(),
                    None,
                    false,
                ),
                Row::Folder { name, project, .. } => (
                    IconName::Folder,
                    fade_box(name.clone()).into_any_element(),
                    project.then(|| tag_chip(ts!("already_project"), cx).into_any_element()),
                    false,
                ),
                Row::Create {
                    parent,
                    name,
                    in_new_dir,
                } => {
                    let label = if *in_new_dir {
                        t!(
                            "create_in_folder_row",
                            path = trim_trailing_separators(parent).to_owned(),
                            name = name.clone()
                        )
                    } else {
                        t!("create_here_row", name = name.clone())
                    };
                    (
                        IconName::Plus,
                        fade_box(label.into_owned()).into_any_element(),
                        None,
                        true,
                    )
                }
            };
        let fill = if highlighted {
            crate::material::ItemFill::Highlight(cx.theme().list_active)
        } else {
            crate::material::ItemFill::Hover
        };
        let key = row.key();
        let selector = key.clone();
        kids!(
            crate::material::menu_item_frame(false, fill, cx)
                .id(("add-project-row", index))
                .debug_selector(move || match selector {
                    RowKey::Clone => "add-project-clone".to_owned(),
                    RowKey::Recent(path) => format!("add-project-recent-{}", path.display()),
                    RowKey::Up => "add-project-up".to_owned(),
                    RowKey::Folder(name) => format!("add-project-folder-{name}"),
                    RowKey::Create => "add-project-create".to_owned(),
                })
                .role(gpui::Role::ListBoxOption)
                .aria_selected(highlighted)
                .w_full()
                .h(px(ROW_HEIGHT))
                .flex_none()
                .items_center()
                .cursor_pointer()
                .on_click(cx.listener(move |dialog, event, window, cx| {
                    dialog.click_row(&key, event, window, cx);
                })),
            Icon::new(icon).text_color(if accent { cx.theme().primary } else { muted }),
            div()
                .min_w_0()
                .flex_1()
                .text_body(false, cx)
                .overflow_hidden()
                .when(accent, |label| label.text_color(cx.theme().primary))
                .child(label),
            ..trailing.map(|trailing| div().flex_none().child(trailing))
        )
        .into_any_element()
    }
}

impl Render for AddProjectDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let host = self.store.read(cx).remote_host_name().map(str::to_owned);
        let rows = self.rows(cx);
        let highlighted = self.highlighted(&rows);
        let typed = self.typed(cx);
        let mut children: Vec<AnyElement> = Vec::new();
        for (index, row) in rows.rows.iter().enumerate() {
            if rows.recents_from == Some(index) {
                let label = match &host {
                    Some(host) => {
                        ts!("recent_activity_host", host = host)
                    }
                    None => ts!("recent_activity"),
                };
                children.push(caption(label, Some(ts!("recent_section_hint")), cx));
            }
            if index == rows.folders_from {
                children.push(caption(ts!("folders"), Some(rows.directory.clone()), cx));
            }
            children.push(self.render_row(index, row, highlighted == Some(index), cx));
        }
        if rows.folders_from == rows.rows.len() {
            children.push(caption(ts!("folders"), Some(rows.directory.clone()), cx));
        }
        let note = if self.clone_name(cx).is_some() && !self.host_clones(cx) {
            Some((ts!("clone_needs_update"), true))
        } else if rows.new_folder_missing {
            Some((ts!("new_folder_missing"), false))
        } else if let Some(error) = &rows.error {
            Some((ts!("folders_failed", reason = error.clone()), true))
        } else if typed.trim().is_empty() {
            match &self.recent {
                RecentState::Failed(error) => {
                    Some((ts!("recent_failed", reason = error.clone()), true))
                }
                RecentState::Ready(recent) if !recent.unreadable.is_empty() => Some((
                    ts!("recent_unreadable", reason = recent.unreadable.join("; ")),
                    true,
                )),
                _ => None,
            }
        } else {
            None
        };
        if let Some((text, danger)) = note {
            children.push(
                div()
                    .px_2()
                    .py_1()
                    .text_secondary(false, cx)
                    .when(danger, |note| note.text_color(cx.theme().danger_foreground))
                    .child(text)
                    .into_any_element(),
            );
        }
        let loading = rows.waiting
            || (typed.trim().is_empty() && matches!(self.recent, RecentState::Loading));
        let list_height =
            fit_viewport(LIST_HEIGHT, window.viewport_size().height - px(LIST_CHROME));
        if let Some((_, progress)) = self.cloning(cx) {
            return kids!(
                v_flex().id("add-project").gap_2(),
                Input::new(&self.path_input).w_full().disabled(true),
                self.render_cloning(progress, list_height, cx)
            )
            .into_any_element();
        }
        let path_hint = host.as_ref().map(|host| ts!("host_path_hint", host = host));
        let modifier = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl"
        };
        kids!(v_flex()
        .id("add-project")
        .gap_2()
        .key_context(CONTEXT)
        .on_action(cx.listener(Self::on_confirm))
        .on_action(cx.listener(Self::complete_folder))
        .capture_action(cx.listener(Self::select_up))
        .capture_action(cx.listener(Self::select_down))
        .child(Input::new(&self.path_input).w_full())
        .when_some(path_hint, |column, hint| {
            column.child(crate::typography::secondary(hint, false, cx))
        }), ..crate::material::shown_error(
            "add-project-error",
            self.error.clone(),
            window,
            cx,
        ), div()
                .id("add-project-list")
                .role(gpui::Role::ListBox)
                .aria_label(t!("add_project"))
                .w_full()
                .h(list_height)
                .overflow_y_scroll_area()
                .track_scroll(&self.list_scroll)
                .children(children), if loading => Progress::new("add-project-loading").loading(true), crate::typography::secondary(
            t!("add_project_keys", modifier = modifier),
            false,
            cx,
        ))
        .into_any_element()
    }
}

fn child_index(rows: &Rows, index: usize) -> usize {
    let mut child = index;
    if rows.recents_from.is_some_and(|from| index >= from) {
        child += 1;
    }
    if index >= rows.folders_from {
        child += 1;
    }
    child
}

fn caption(label: String, detail: Option<String>, cx: &App) -> AnyElement {
    h_flex()
        .w_full()
        .flex_none()
        .gap_2()
        .px_2()
        .pt_2()
        .pb_1()
        .child(div().flex_none().text_caption(cx).child(fade_text(label)))
        .when_some(detail, |row, detail| {
            row.child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_secondary(false, cx)
                    .overflow_hidden()
                    .child(fade_text(detail)),
            )
        })
        .into_any_element()
}

fn tag_chip(text: String, cx: &App) -> gpui::Div {
    div()
        .px_2()
        .rounded(crate::material::radius_chip(cx))
        .bg(cx.theme().primary.opacity(0.1))
        .text_color(cx.theme().primary)
        .text_secondary(false, cx)
        .child(fade_text(text))
}

struct ImportProgress {
    store: Entity<WorkspaceStore>,
    project_id: String,
    _subscription: gpui::Subscription,
}

impl ImportProgress {
    fn new(store: Entity<WorkspaceStore>, project_id: String, cx: &mut Context<Self>) -> Self {
        Self {
            _subscription: observe_store_topics(&store, &[TopicKind::ExternalImport], cx),
            store,
            project_id,
        }
    }
}

impl Render for ImportProgress {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self
            .store
            .read(cx)
            .external_import_status(&self.project_id)
            .map(|status| status.state.clone());
        let running = match &state {
            Some(ExternalImportState::Progress { done, total, tool }) => {
                Some((*done, *total, tool.clone()))
            }
            _ => None,
        };
        let summary = match state {
            Some(ExternalImportState::Finished {
                imported,
                skipped,
                failed,
            }) => Some((imported, skipped, failed)),
            _ => None,
        };
        let percent = match running {
            Some((_, 0, _)) | None if summary.is_none() => 0.0,
            Some((done, total, _)) if total > 0 => done as f32 * 100.0 / total as f32,
            _ => 100.0,
        };
        let project_id = self.project_id.clone();
        let store = self.store.clone();
        let outcome = crate::motion::CrossFade::binary(
            "external-import-outcome",
            summary.is_some(),
            window,
            cx,
        );
        let running = crate::motion::shown("external-import-running", running, window, cx)
            .map(|running| running.value)
            .filter(|_| outcome.shows(0));
        let mut layers = Vec::new();
        if let Some((done, total, tool)) = running {
            layers.push((
                0,
                crate::typography::secondary(
                    t!("import_progress", done = done, total = total, tool = tool),
                    false,
                    cx,
                )
                .into_any_element(),
            ));
        }
        if let Some((imported, skipped, failed)) = summary {
            let failures = (!failed.is_empty()).then(|| {
                kids!(
                    v_flex().gap_1(),
                    crate::typography::secondary(
                        t!("import_failures", count = failed.len()),
                        false,
                        cx,
                    ),
                    div()
                        .id("external-import-failures")
                        .max_h(px(160.))
                        .overflow_y_scroll_area()
                        .text_code(cx)
                        .children(failed.into_iter().map(|failure| {
                            div().child(format!("{}: {}", failure.file.display(), failure.error))
                        }))
                )
            });
            layers.push((
                1,
                kids!(
                    v_flex().gap_3(),
                    crate::typography::title(
                        t!("import_summary", imported = imported, skipped = skipped),
                        cx,
                    ),
                    ..failures,
                    h_flex().w_full().justify_end().child(
                        Button::new("external-import-ok")
                            .primary()
                            .label(t!("import_ok"))
                            .on_click(move |_, window, cx| {
                                store.update(cx, |store, _cx| {
                                    store.unwatch_external_import(&project_id);
                                });
                                window.close_dialog(cx);
                            }),
                    )
                )
                .into_any_element(),
            ));
        }
        kids!(v_flex()
            .gap_3()
            .py_2(), Progress::new("external-import-progress").value(percent), if !layers.is_empty() => outcome.render(layers).w_full())
    }
}

fn render_add_footer(dialog: &Entity<AddProjectDialog>, cx: &App) -> gpui::Div {
    let footer = |summary: String, actions: DialogActions| {
        kids!(
            h_flex().w_full().gap_3().items_center(),
            div()
                .min_w_0()
                .flex_1()
                .text_secondary(false, cx)
                .overflow_hidden()
                .child(fade_text(summary)),
            actions
        )
    };
    let this = dialog.read(cx);
    if let Some((root, _)) = this.cloning(cx) {
        let stop = dialog.clone();
        let summary = root.as_ref().map_or_else(
            || ts!("cloning"),
            |root| ts!("summary_cloning", path = root.display()),
        );
        return footer(
            summary,
            DialogActions::cancel_primary(
                "add-project-close",
                t!("clone_close"),
                Button::new_dbg("add-project-stop-clone")
                    .label(t!("clone_stop"))
                    .disabled(root.is_none())
                    .on_click(update_win_cb!(stop => |dialog, _, cx| dialog.stop_clone(cx))),
            ),
        );
    }
    let rows = this.rows(cx);
    let highlighted = this.highlighted(&rows);
    let primary = this.primary(&rows, highlighted, cx);
    let (summary, label, enabled): (String, SharedString, bool) = match &primary {
        Primary::Add {
            root,
            project: true,
        } => (
            ts!("summary_open", path = root.clone()),
            t!("open").into(),
            true,
        ),
        Primary::Add {
            root,
            project: false,
        } => (
            ts!("summary_add", path = root.clone()),
            t!("action_add").into(),
            true,
        ),
        Primary::Recent(recent) => (
            crate::tr_s!(
                if recent.threads.len() == 1 {
                    "sidebar.summary_recent_one"
                } else {
                    "sidebar.summary_recent"
                },
                path = recent.path.display(),
                count = recent.threads.len(),
                tools = tool_counts(&recent.threads)
            ),
            t!("action_recent").into(),
            true,
        ),
        Primary::Create { parent, name } => (
            ts!(
                "summary_create",
                path = this.folder_path(parent.as_deref(), name, cx)
            ),
            t!("action_create").into(),
            true,
        ),
        Primary::Clone { parent, name } => (
            ts!(
                "summary_clone",
                path = this.folder_path(parent.as_deref(), name, cx)
            ),
            t!("action_clone").into(),
            true,
        ),
        Primary::Nothing => (ts!("summary_empty"), t!("action_add").into(), false),
    };
    let go = dialog.clone();
    footer(
        summary,
        DialogActions::cancel_primary(
            "add-project-cancel",
            t!("cancel"),
            Button::new("add-project-go")
                .primary()
                .label(label)
                .disabled(!enabled)
                .on_click(update_win_cb!(go => |dialog, window, cx| {
                    let rows = dialog.rows(cx);
                    let highlighted = dialog.highlighted(&rows);
                    let primary = dialog.primary(&rows, highlighted, cx);
                    dialog.run(primary, window, cx);
                })),
        ),
    )
}

fn browse_target(typed: &str, start: &str) -> (String, String) {
    let typed = typed.trim_start();
    if typed.is_empty() {
        return (start.to_owned(), String::new());
    }
    if typed == "~" {
        return ("~".to_owned(), String::new());
    }
    match typed.rfind(['/', '\\']) {
        Some(at) => (typed[..=at].to_owned(), typed[at + 1..].to_owned()),
        None => (start.to_owned(), typed.to_owned()),
    }
}

fn matching_folders<'a>(entries: &'a [String], filter: &str) -> impl Iterator<Item = &'a String> {
    let lower = filter.to_lowercase();
    let hidden = filter.starts_with('.');
    entries.iter().filter(move |name| {
        (hidden || !name.starts_with('.')) && name.to_lowercase().starts_with(&lower)
    })
}

fn separator_of(path: &str) -> char {
    if path.contains('\\') && !path.contains('/') {
        '\\'
    } else {
        '/'
    }
}

pub(crate) fn under_host_home(path: &str, home: Option<&str>) -> String {
    let Some((home, rest)) = home.zip(path.strip_prefix('~')) else {
        return path.to_owned();
    };
    if !(rest.is_empty() || rest.starts_with(['/', '\\'])) {
        return path.to_owned();
    }
    let separator = separator_of(home);
    let rest = rest.replace(['/', '\\'], &separator.to_string());
    format!("{}{rest}", home.trim_end_matches(separator))
}

fn with_separator(path: &str) -> String {
    let separator = separator_of(path);
    let mut path = path.to_owned();
    if !path.ends_with(separator) {
        path.push(separator);
    }
    path
}

fn trim_trailing_separators(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() || trimmed.ends_with(':') {
        path
    } else {
        trimmed
    }
}

fn is_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.starts_with(['/', '\\', '~'])
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\'))
}

fn is_folder_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\']) && name != "." && name != ".."
}

fn tool_counts(threads: &[ExternalThread]) -> String {
    let mut counts = HashMap::new();
    for thread in threads {
        *counts.entry(thread.source).or_insert(0_usize) += 1;
    }
    [
        SourceTool::ClaudeCode,
        SourceTool::ClaudeDesktop,
        SourceTool::ClaudeAgentSdk,
        SourceTool::T3Code,
        SourceTool::CodexCli,
        SourceTool::CodexDesktop,
    ]
    .into_iter()
    .filter_map(|source| {
        counts.get(&source).map(|&count| {
            let tool = source.display_name();
            if count == 1 {
                ts!("recent_tool_threads_one", tool = tool)
            } else {
                ts!("recent_tool_threads", tool = tool, count = count)
            }
        })
    })
    .collect::<Vec<_>>()
    .join(" · ")
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::{TestAppContext, VisualTestContext};
    use tcode_protocol::{ClientPayload, Command, Query, QueryResponse, ServerEvent, Topic};
    use tcode_runtime::pipe::HostServices;
    use tcode_services::user_files::UserDirectories;

    use super::*;
    use crate::store::WorkspaceAttachment;
    use crate::test_client::{ScratchDir, ScriptedHost};
    use crate::test_frames::draw_settled;

    struct Host {
        scripted: ScriptedHost,
        unanswered: RefCell<Vec<tcode_protocol::ClientMessage>>,
    }

    const HOME: &str = "/host/home";

    impl Host {
        fn open(cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
            let scripted = ScriptedHost::manual(WorkspaceAttachment::Local, cx);
            cx.update(|cx| {
                crate::shortcut::init(cx);
                init(cx);
                cx.set_reduce_motion(true);
            });
            let store = scripted.store.clone();
            let (_, cx) = crate::test_client::open_empty_root(cx);
            cx.update(|window, cx| open(store, window, cx));
            draw_settled(cx);
            cx.simulate_keystrokes("tab");
            (
                Self {
                    scripted,
                    unanswered: RefCell::default(),
                },
                cx,
            )
        }

        fn sync(&self, cx: &mut VisualTestContext) {
            self.scripted.poll();
            cx.run_until_parked();
            draw_settled(cx);
        }

        fn take(
            &self,
            mut wanted: impl FnMut(&ClientPayload) -> bool,
        ) -> Vec<(u64, ClientPayload)> {
            let mut unanswered = self.unanswered.borrow_mut();
            unanswered.extend(self.scripted.drain_outgoing());
            let (taken, kept) = unanswered
                .drain(..)
                .partition::<Vec<_>, _>(|message| wanted(&message.payload));
            *unanswered = kept;
            taken.into_iter().map(|m| (m.id, m.payload)).collect()
        }

        fn listings(&self) -> Vec<(u64, String)> {
            self.take(|p| matches!(p, ClientPayload::Query(Query::BrowseDirectories { .. })))
                .into_iter()
                .map(|(id, p)| match p {
                    ClientPayload::Query(Query::BrowseDirectories { path }) => (id, path),
                    _ => unreachable!(),
                })
                .collect()
        }

        fn listing_of(&self, path: &str) -> u64 {
            let asked = self.listings();
            match asked.last() {
                Some((id, asked)) if asked == path => *id,
                _ => panic!("expected a listing of {path} last, asked: {asked:?}"),
            }
        }

        fn list(&self, id: u64, directory: &str, entries: &[&str], cx: &mut VisualTestContext) {
            let directory = PathBuf::from(directory);
            self.scripted.reply_query(
                id,
                Ok(QueryResponse::Directories(DirectoryListing {
                    parent: directory.parent().map(std::path::Path::to_path_buf),
                    directory,
                    entries: entries.iter().map(|e| e.to_string()).collect(),
                })),
            );
            self.sync(cx);
        }

        fn refuse(&self, id: u64, cx: &mut VisualTestContext) {
            self.scripted.reply_query(
                id,
                Err(tcode_protocol::ProtocolError::new(
                    "io",
                    "No such file or directory",
                )),
            );
            self.sync(cx);
        }

        fn recents(&self, paths: &[&str], cx: &mut VisualTestContext) {
            let asked =
                self.take(|p| matches!(p, ClientPayload::Query(Query::ScanExternalHistory)));
            let [(id, _)] = asked.as_slice() else {
                panic!("expected one recents scan, asked: {asked:?}");
            };
            let dirs = paths
                .iter()
                .map(|path| RecentDir {
                    path: path.into(),
                    last_active_ms: 0,
                    threads: vec![],
                })
                .collect();
            self.scripted.reply_query(
                *id,
                Ok(QueryResponse::ExternalHistory(ExternalHistory {
                    dirs,
                    unreadable: Vec::new(),
                })),
            );
            self.sync(cx);
        }

        fn commands(&self) -> Vec<(u64, Command)> {
            self.take(|p| matches!(p, ClientPayload::Command(_)))
                .into_iter()
                .map(|(id, p)| match p {
                    ClientPayload::Command(command) => (id, command),
                    _ => unreachable!(),
                })
                .collect()
        }

        fn just_commands(&self) -> Vec<Command> {
            self.commands().into_iter().map(|(_, c)| c).collect()
        }

        fn list_home(&self, entries: &[&str], cx: &mut VisualTestContext) {
            let id = self.listing_of("~");
            self.list(id, HOME, entries, cx);
        }
    }

    fn shown(cx: &mut VisualTestContext, row: &str) -> bool {
        cx.debug_bounds(row.to_owned().leak()).is_some()
    }

    fn type_text(cx: &mut VisualTestContext, text: &str) {
        cx.simulate_input(text);
        draw_settled(cx);
    }

    fn press(cx: &mut VisualTestContext, keys: &str) {
        cx.simulate_keystrokes(keys);
        draw_settled(cx);
    }

    use crate::test_frames::SELECT_ALL;
    const SECONDARY_ENTER: &str = if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    };

    #[gpui::test]
    fn a_listing_on_its_way_offers_no_folder_of_the_last_one(cx: &mut TestAppContext) {
        let (host, cx) = Host::open(cx);
        host.list_home(&["Applications", "src"], cx);
        assert!(shown(cx, "add-project-folder-Applications"));

        type_text(cx, "/Users/me/src/app");
        assert!(!shown(cx, "add-project-folder-Applications"));
        press(cx, "enter");
        assert_eq!(
            host.just_commands(),
            [Command::CreateProject {
                root: "/Users/me/src/app".into()
            }]
        );
    }

    #[gpui::test]
    fn a_typed_path_opens_where_the_host_put_the_project(cx: &mut TestAppContext) {
        let (host, cx) = Host::open(cx);
        host.list_home(&["src"], cx);
        type_text(cx, "~/src/app");
        press(cx, "enter");
        let commands = host.commands();
        let [(id, command)] = commands.as_slice() else {
            panic!("expected one command: {commands:?}");
        };
        assert_eq!(
            *command,
            Command::CreateProject {
                root: "~/src/app".into()
            }
        );
        host.scripted
            .ack(*id, Ok(CommandResponse::ProjectId(Some("app".into()))));
        host.sync(cx);
        assert!(host.commands().is_empty(), "the root is the host's to name");
        host.scripted.push(
            Topic::Index,
            ServerEvent::IndexUpsertProject(tcode_core::project::Project {
                id: "app".into(),
                ..tcode_core::project::Project::from_root(PathBuf::from("/host/home/src/app"))
            }),
        );
        host.sync(cx);
        let started: Vec<_> = host
            .just_commands()
            .into_iter()
            .filter(|c| matches!(c, Command::StartDraft { .. }))
            .collect();
        assert_eq!(
            started,
            [Command::StartDraft {
                project_id: "app".into(),
                cwd: "/host/home/src/app".into()
            }]
        );
    }

    fn push_clones(
        host: &Host,
        clones: Vec<tcode_protocol::ProjectClone>,
        cx: &mut VisualTestContext,
    ) {
        host.scripted.push(
            Topic::ProjectClones,
            ServerEvent::ProjectClonesReplaced(clones),
        );
        host.sync(cx);
    }

    fn app_clone(state: ProjectCloneState) -> tcode_protocol::ProjectClone {
        tcode_protocol::ProjectClone {
            project_id: "app".into(),
            url: "git@github.com:team/app.git".into(),
            root: "/host/home/work/app".into(),
            state,
        }
    }

    #[gpui::test]
    fn a_git_address_is_cloned_into_the_folder_chosen_below_it(cx: &mut TestAppContext) {
        let (host, cx) = Host::open(cx);
        host.list_home(&["work"], cx);
        type_text(cx, "git@github.com:team/app.git");
        let id = host.listing_of("~/TcodeProjects");
        host.list(id, "/host/home/TcodeProjects", &["work"], cx);
        assert!(shown(cx, "add-project-clone"));
        press(cx, "down enter");
        let id = host.listing_of("/host/home/");
        host.list(id, HOME, &["work"], cx);
        press(cx, "down down enter");
        let id = host.listing_of("/host/home/work/");
        host.list(id, "/host/home/work", &[], cx);
        press(cx, "enter");
        let commands = host.commands();
        let [(id, command)] = commands.as_slice() else {
            panic!("expected one command: {commands:?}");
        };
        assert_eq!(
            *command,
            Command::CloneProject {
                url: "git@github.com:team/app.git".into(),
                name: "app".into(),
                parent: Some("/host/home/work/".into()),
            }
        );

        let running = app_clone(ProjectCloneState::Running {
            progress: "Receiving objects:  45% (9/20)".into(),
        });
        push_clones(&host, vec![running], cx);
        host.scripted
            .ack(*id, Ok(CommandResponse::ProjectId(Some("app".into()))));
        host.sync(cx);
        assert!(shown(cx, "add-project-clone-line"));
        host.scripted.push(
            Topic::Index,
            ServerEvent::IndexUpsertProject(tcode_core::project::Project {
                id: "app".into(),
                ..tcode_core::project::Project::from_root(PathBuf::from("/host/home/work/app"))
            }),
        );
        push_clones(&host, Vec::new(), cx);
        assert!(host.just_commands().contains(&Command::StartDraft {
            project_id: "app".into(),
            cwd: "/host/home/work/app".into(),
        }));
    }

    #[gpui::test]
    fn a_failed_clone_opens_with_its_address_ready_to_try_again(cx: &mut TestAppContext) {
        let (host, cx) = Host::open(cx);
        press(cx, "escape");
        let failed = app_clone(ProjectCloneState::Failed {
            message: "fatal: repository not found".into(),
        });
        push_clones(&host, vec![failed], cx);
        host.commands();
        let store = host.scripted.store.clone();
        cx.update(|window, cx| open_clone(store, "app", window, cx));
        host.sync(cx);
        assert_eq!(
            host.just_commands(),
            [Command::CancelProjectClone {
                project_id: "app".into()
            }]
        );
        push_clones(&host, Vec::new(), cx);
        cx.simulate_keystrokes("tab");
        press(cx, "enter");
        assert_eq!(
            host.just_commands(),
            [Command::CloneProject {
                url: "git@github.com:team/app.git".into(),
                name: "app".into(),
                parent: Some("/host/home/work".into()),
            }]
        );
    }

    #[gpui::test]
    fn the_secondary_enter_adds_the_folder_a_name_finds(cx: &mut TestAppContext) {
        let (host, cx) = Host::open(cx);
        host.list_home(&[], cx);
        type_text(cx, "~/SRC");
        let id = host.listing_of("~/");
        host.list(id, HOME, &["src"], cx);
        assert!(shown(cx, "add-project-folder-src"));
        assert!(!shown(cx, "add-project-create"));
        press(cx, SECONDARY_ENTER);
        assert_eq!(
            host.just_commands(),
            [Command::CreateProject {
                root: "/host/home/src".into()
            }]
        );
        assert!(host.listings().is_empty(), "it does not go into the folder");
    }

    #[gpui::test]
    fn the_chosen_row_stays_chosen_when_rows_arrive_above_it(cx: &mut TestAppContext) {
        let (host, cx) = Host::open(cx);
        host.list_home(&["alpha", "beta"], cx);
        press(cx, "down down");
        host.recents(&["/elsewhere/one", "/elsewhere/two"], cx);
        assert!(shown(cx, "add-project-recent-/elsewhere/two"));
        press(cx, "enter");
        assert_eq!(host.commands(), [], "Enter goes into the chosen folder");
        host.listing_of("/host/home/alpha/");
    }

    #[gpui::test]
    fn a_double_click_goes_into_one_folder(cx: &mut TestAppContext) {
        let (host, cx) = Host::open(cx);
        host.list_home(&["alpha"], cx);
        let position = cx
            .debug_bounds("add-project-folder-alpha")
            .expect("the folder row")
            .center();
        let click = |cx: &mut VisualTestContext, click_count| {
            cx.simulate_event(gpui::MouseDownEvent {
                button: gpui::MouseButton::Left,
                position,
                modifiers: Default::default(),
                click_count,
                first_mouse: false,
            });
            cx.simulate_event(gpui::MouseUpEvent {
                button: gpui::MouseButton::Left,
                position,
                modifiers: Default::default(),
                click_count,
            });
            draw_settled(cx);
        };
        click(cx, 1);
        let id = host.listing_of("/host/home/alpha/");
        host.list(id, "/host/home/alpha", &["beta"], cx);
        assert!(shown(cx, "add-project-folder-beta"));
        click(cx, 2);
        assert!(
            host.listings().is_empty(),
            "the second click must not go on into a folder"
        );
    }

    #[gpui::test]
    fn tab_completes_a_typed_name_and_otherwise_moves_on(cx: &mut TestAppContext) {
        let (host, cx) = Host::open(cx);
        host.list_home(&["alpha"], cx);
        type_text(cx, "~/al");
        let id = host.listing_of("~/");
        host.list(id, HOME, &["alpha"], cx);
        press(cx, "tab");
        let id = host.listing_of("/host/home/alpha/");
        host.list(id, "/host/home/alpha", &["beta"], cx);
        press(cx, "tab");
        assert!(
            host.listings().is_empty(),
            "Tab must not go on into a folder nobody typed"
        );
        type_text(cx, "x");
        assert!(
            host.listings().is_empty() && host.commands().is_empty(),
            "the field no longer has the keyboard"
        );
    }

    #[gpui::test]
    fn a_failed_listing_does_not_outlive_its_directory(cx: &mut TestAppContext) {
        let (host, cx) = Host::open(cx);
        host.list_home(&[], cx);
        type_text(cx, "/nowhere/x");
        let id = host.listing_of("/nowhere/");
        host.refuse(id, cx);
        press(cx, SELECT_ALL);
        type_text(cx, "app");
        assert!(!shown(cx, "add-project-create"));
        press(cx, "enter");
        assert_eq!(
            host.just_commands(),
            [Command::CreateProject {
                root: "~/TcodeProjects/app".into()
            }]
        );
    }

    #[gpui::test]
    fn a_remote_project_root_is_judged_by_the_host(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::test_client::init(cx);
            crate::shortcut::init(cx);
            init(cx);
            cx.set_reduce_motion(true);
        });
        let scratch = ScratchDir::new("add-project-remote");
        let root = scratch.as_path().to_path_buf();
        let workspace = root.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let mut live = crate::test_client::LiveHost::attach(
            cx,
            "add-project-remote",
            HostServices {
                user_directories: UserDirectories {
                    home: Some(root),
                    documents: None,
                },
                ..HostServices::default()
            },
            WorkspaceAttachment::Remote {
                host_id: "build-box".into(),
                host_name: "build-box".into(),
            },
            false,
            true,
            |_, _| {},
        );
        let store = live.store.clone();
        let store_for_view = store.clone();
        let (dialog, cx) = crate::test_client::add_root_view(cx, move |window, cx| {
            cx.new(|cx| AddProjectDialog::new(store_for_view.clone(), window, cx))
        });
        cx.update(|window, cx| {
            let field = dialog.read(cx).path_input.clone();
            field.update(cx, |field, cx| field.focus(window, cx));
        });
        let retype = |cx: &mut VisualTestContext, text: &str| {
            cx.simulate_keystrokes(SELECT_ALL);
            cx.simulate_input(text);
        };

        retype(cx, r"C:\Users\dev\src");
        cx.simulate_keystrokes("enter");
        live.wait_until(cx, "host path refusal", |cx| {
            dialog.read_with(cx, |dialog, _| dialog.error.is_some())
        });
        assert!(
            dialog
                .read_with(cx, |dialog, _| dialog.error.clone())
                .is_some_and(|e| e.contains(r"C:\Users\dev\src")),
            "the dialog must show the host's reason for refusing the path"
        );
        live.round_trip(cx);
        assert_eq!(
            store.read_with(cx, |store, _| store.projects()),
            Vec::new(),
            "a refused root must not create a project"
        );

        retype(cx, "~/work");
        live.driver
            .settle_until(cx, "the host's folder listing", |cx| {
                cx.debug_bounds("add-project-folder-workspace").is_some()
            });
        assert!(cx.debug_bounds("add-project-folder-data").is_none());

        retype(cx, "~/workspace/");
        cx.simulate_keystrokes(SECONDARY_ENTER);
        live.wait_until(cx, "host project draft", |cx| {
            store.read_with(cx, |store, _| store.sole_thread().is_some())
        });
        assert_eq!(dialog.read_with(cx, |dialog, _| dialog.error.clone()), None);
        assert_eq!(
            store.read_with(cx, |store, _| store
                .projects()
                .into_iter()
                .map(|p| p.root)
                .collect::<Vec<_>>()),
            vec![workspace],
            "the project is the host's directory, as the host wrote it down"
        );

        live.shutdown(cx);
    }
}
