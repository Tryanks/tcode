use crate::ui_prelude::*;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use crate::device::DevicePreferences;
use crate::material::{Bar, COMPACT_PAGE_INSET, bar, bar_height, empty_row, selectable_row};
use crate::motion::drag_ghost;
use crate::motion::list_rows::Glide;
use crate::overlay::ConfirmSpec;
use crate::overlay::Notification;
use crate::remote::spaces::{self, ShareTarget, SpacesObserver};
use crate::widgets::input::{Input, InputEvent, InputState};
use crate::widgets::menu::{ContextMenuExt as _, DropdownMenu as _};
use crate::widgets::scrollbar::Scrollbar;
use crate::widgets::spinner::Spinner;
use gpui::Action;
use gpui::ListAlignment;
use gpui::ListState;
use gpui::Role;
use gpui::Subscription;
use gpui::list;
use gpui_base::StyledExt as _;
use serde::Deserialize;
use tcode_core::thread_sort::{
    Standing, ThreadSection, ThreadSections, merge_hosts, partition_threads, shown_timestamp,
    thread_rank,
};
use tcode_protocol::{Command, SettledScope, ThreadExportFormat};

use tcode_core::{
    project::{ProjectGroup, SessionMeta},
    settings::SidebarLayout,
};

use crate::store::{HostKey, SettledHeld, StoreChange, ThreadKey, TopicKind, WorkspaceStore};
use crate::time::{humanize_ago, now_secs};
use crate::window_drag_area;
use crate::window_state::{Destination, Route, WindowState};

mod actions;
mod arrange;
mod compact;
mod headers;
mod layout;
mod lists;
mod presence;
mod row;
mod scope_rows;
mod settled;
mod swipe;
mod thread_row;
pub(crate) use arrange::thread_carried;
use arrange::{DropZone, Landing, ThreadDrag};
use gpui_base::dock::AnyDrag;

const USAGE_BUTTON: &str = "sidebar-usage";
const HOSTS_BUTTON: &str = "sidebar-hosts";
const SETTINGS_BUTTON: &str = "sidebar-settings";

const THREAD_INDENT: f32 = 30.;
const THREADS_COLLAPSED_LIMIT: usize = 6;

fn thread_list_toggle_label(total: usize, expanded: bool) -> Option<Cow<'static, str>> {
    (total > THREADS_COLLAPSED_LIMIT).then(|| {
        if expanded {
            tr!("sidebar.show_less")
        } else {
            tr!("sidebar.show_more")
        }
    })
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct ShownThreads {
    pub(crate) current: Option<ThreadKey>,
    pub(crate) shown: Vec<ThreadKey>,
    pub(crate) map: PaneMap,
}

pub(crate) type PaneMap = Rc<[MapCell]>;

#[derive(Clone, PartialEq)]
pub(crate) struct MapCell {
    pub(crate) pane: gpui::EntityId,
    pub(crate) row: Option<ThreadKey>,
    pub(crate) rect: gpui::Bounds<f32>,
}

impl MapCell {
    fn place(&self) -> Cow<'static, str> {
        use std::cmp::Ordering;
        fn side(start: f32, length: f32) -> Option<Ordering> {
            let centre = start + length / 2.;
            (length < 0.8).then_some(match centre {
                centre if centre < 0.4 => Ordering::Less,
                centre if centre > 0.6 => Ordering::Greater,
                _ => Ordering::Equal,
            })
        }
        let across = side(self.rect.origin.x, self.rect.size.width);
        let down = side(self.rect.origin.y, self.rect.size.height);
        match (across, down) {
            (Some(Ordering::Less), Some(Ordering::Less)) => tr!("panes.place_top_left"),
            (Some(Ordering::Greater), Some(Ordering::Less)) => tr!("panes.place_top_right"),
            (Some(Ordering::Less), Some(Ordering::Greater)) => {
                tr!("panes.place_bottom_left")
            }
            (Some(Ordering::Greater), Some(Ordering::Greater)) => {
                tr!("panes.place_bottom_right")
            }
            (Some(Ordering::Less), _) => tr!("panes.place_left"),
            (Some(Ordering::Greater), _) => tr!("panes.place_right"),
            (_, Some(Ordering::Less)) => tr!("panes.place_top"),
            (_, Some(Ordering::Greater)) => tr!("panes.place_bottom"),
            _ => tr!("panes.place_middle"),
        }
    }
}

impl ShownThreads {
    fn cells(&self, row: &ThreadKey) -> impl Iterator<Item = &MapCell> {
        self.map
            .iter()
            .filter(move |cell| cell.row.as_ref() == Some(row))
    }

    fn light(&self, row: &ThreadKey) -> RowLight {
        if self.current.as_ref() == Some(row) {
            RowLight::Current
        } else if self.shown.iter().any(|shown| shown == row) {
            RowLight::Shown
        } else {
            RowLight::None
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowLight {
    None,
    Shown,
    Current,
}

const ROW_GAP: gpui::Pixels = px(6.);
const SHOWN_FILL: f32 = 0.5;
const GLYPH_WIDTH: f32 = 14.;
const GLYPH_HEIGHT: f32 = 12.;
const FLAT_ROW_HEIGHT: f32 = row::DESKTOP_ROW_HEIGHT + row::DESKTOP_ROW_GAP;

fn status_swap<T: Clone + PartialEq + 'static, E: IntoElement>(
    id: impl Into<SharedString>,
    value: Option<T>,
    window: &mut Window,
    cx: &mut App,
    build: impl Fn(&T, &mut Window, &mut App) -> E,
) -> Option<(crate::motion::Shown<T>, gpui::AnyElement)> {
    let id: SharedString = id.into();
    let shown = crate::motion::shown(id.clone(), value, window, cx)?;
    let content = crate::motion::cross_fade(
        (gpui::ElementId::from(id), "swap"),
        shown.value.clone(),
        window,
        cx,
        build,
    );
    Some((shown, content))
}

fn faded_status<T: Clone + PartialEq + 'static, E: IntoElement>(
    id: impl Into<SharedString>,
    value: Option<T>,
    window: &mut Window,
    cx: &mut App,
    build: impl Fn(&T, &mut Window, &mut App) -> E,
) -> Option<gpui::AnyElement> {
    status_swap(id, value, window, cx, build).map(|(shown, content)| shown.fade(content))
}

fn folded_status<T: Clone + PartialEq + 'static, E: IntoElement>(
    id: impl Into<SharedString>,
    value: Option<T>,
    item: gpui::Div,
    window: &mut Window,
    cx: &mut App,
    build: impl Fn(&T, &mut Window, &mut App) -> E,
) -> Option<gpui::AnyElement> {
    status_swap(id, value, window, cx, build)
        .map(|(shown, content)| item.child(shown.fold_across(content)).into_any_element())
}

#[derive(Clone, Copy)]
enum Fold {
    Host,
    Project,
    More,
    Shelf,
}

fn fold_key(fold: Fold, id: &str) -> String {
    match fold {
        Fold::Host => format!("host:{id}"),
        Fold::Project => format!("project:{id}"),
        Fold::More => format!("more:{id}"),
        Fold::Shelf => format!("shelf:{id}"),
    }
}

pub(crate) fn host_down(store: &WorkspaceStore) -> bool {
    crate::remote::connection_failure(store.connection_state()).is_some()
}

fn host_section(
    menu: crate::widgets::menu::PopupMenu,
    sectioned: bool,
    title: &SharedString,
) -> crate::widgets::menu::PopupMenu {
    if sectioned {
        menu.separator().label(title.clone())
    } else {
        menu
    }
}

pub(crate) fn named<'a>(hosts: usize, host: &HostKey, id: &'a str) -> Cow<'a, str> {
    if hosts <= 1 {
        return Cow::Borrowed(id);
    }
    match host {
        HostKey::Local => Cow::Owned(format!("local/{id}")),
        HostKey::Remote(host_id) => Cow::Owned(format!("{host_id}/{id}")),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
pub(crate) struct ProjectKey {
    pub(crate) host: HostKey,
    pub(crate) project_id: String,
}

fn host_scope<'a>(scope: Option<&'a ProjectKey>, host: &HostKey) -> Option<Option<&'a str>> {
    match scope {
        None => Some(None),
        Some(project) if project.host == *host => Some(Some(project.project_id.as_str())),
        Some(_) => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Shelf {
    Recent,
    Project(ProjectKey),
}

#[derive(Clone)]
struct ListedThread {
    host: HostKey,
    meta: SessionMeta,
    name: String,
}

impl ListedThread {
    fn key(&self) -> ThreadKey {
        ThreadKey {
            host: self.host.clone(),
            session_id: self.meta.id.clone(),
        }
    }
}

type Listed<'a> = (&'a HostKey, &'a SessionMeta);

fn tagged<'a>(
    host: &'a HostKey,
    rows: Vec<&'a SessionMeta>,
) -> impl Iterator<Item = Listed<'a>> + use<'a> {
    rows.into_iter().map(move |meta| (host, meta))
}

fn tagged_sections<'a>(
    host: &'a HostKey,
    sections: ThreadSections<&'a SessionMeta>,
) -> ThreadSections<Listed<'a>> {
    ThreadSections {
        pinned: tagged(host, sections.pinned).collect(),
        active: tagged(host, sections.active).collect(),
        settled: tagged(host, sections.settled).collect(),
    }
}

fn drawn_key<'a>((kind, id): &'a (&'static str, String)) -> (&'static str, Cow<'a, str>) {
    (kind, Cow::Borrowed(id.as_str()))
}

fn no_sections<T>() -> ThreadSections<T> {
    ThreadSections {
        pinned: vec![],
        active: vec![],
        settled: vec![],
    }
}

fn listed_standing(lists: &[HostLists], (host, meta): &Listed) -> Standing {
    lists
        .iter()
        .find(|lists| lists.host == **host)
        .and_then(|lists| lists.flags.get(&meta.id))
        .map(|flags| flags.standing)
        .unwrap_or_default()
}

fn merged<'a>(
    hosts: Vec<ThreadSections<Listed<'a>>>,
    lists: &[HostLists],
) -> ThreadSections<Listed<'a>> {
    let mut sections = no_sections::<Vec<Listed>>();
    for host in hosts {
        sections.pinned.push(host.pinned);
        sections.active.push(host.active);
        sections.settled.push(host.settled);
    }
    let shown =
        |row: &Listed| std::cmp::Reverse(shown_timestamp(row.1, listed_standing(lists, row)));
    ThreadSections {
        pinned: merge_hosts(sections.pinned, shown),
        active: merge_hosts(sections.active, |row| {
            thread_rank(row.1, listed_standing(lists, row))
        }),
        settled: merge_hosts(sections.settled, shown),
    }
}

const FOLD_ROWS: usize = 12;

fn fold_factor(progress: f32, index: usize, count: usize) -> f32 {
    let count = count.min(FOLD_ROWS);
    if index >= count {
        return if progress >= 1. { 1. } else { -1. };
    }
    (progress * count as f32 - index as f32).clamp(0., 1.)
}

fn nested_fold(outer: f32, inner: f32) -> f32 {
    if outer < 0. || inner < 0. {
        -1.
    } else {
        outer * inner
    }
}

fn apply_fold_range<T>(items: &mut [T], mut weight: impl FnMut(&mut T) -> &mut f32, progress: f32) {
    let count = items.len();
    for (index, item) in items.iter_mut().enumerate() {
        let factor = weight(item);
        *factor = nested_fold(fold_factor(progress, index, count), *factor);
    }
}

fn sidebar_label(text: impl Into<SharedString>) -> gpui::Div {
    fade_flex(text)
}

fn collapse_chevron(progress: f32, cx: &App) -> Icon {
    Icon::new(IconName::ChevronRight)
        .rotate(gpui::radians(std::f32::consts::FRAC_PI_2 * progress))
        .flex_none()
        .muted_fg(cx)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ThreadFlags {
    unread: bool,
    waiting_for_approval: bool,
    waiting_for_input: bool,
    working: bool,
    settle_blocked: bool,
    failed: bool,
    cut_off: bool,
    background: (u32, u32),
    wakes: tcode_protocol::ThreadWakes,
    forks: bool,
    standing: Standing,
    waiting_agent: Option<WaitingAgent>,
    native_asking: Option<(row::StatusKind, SharedString)>,
}

impl ThreadFlags {
    fn asks_user(&self) -> bool {
        self.waiting_for_approval
            || self.waiting_for_input
            || self.waiting_agent.is_some()
            || self.native_asking.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WaitingAgent {
    state: crate::store::SubThreadState,
    title: SharedString,
}

#[derive(Clone)]
struct ThreadRowState {
    thread: ThreadKey,
    name: String,
    row_key: String,
    waiting_for_approval: bool,
    waiting_for_input: bool,
    settle_blocked: bool,
    background: (u32, u32),
    wakes: tcode_protocol::ThreadWakes,
    waiting_agent: Option<WaitingAgent>,
    native_asking: Option<(row::StatusKind, SharedString)>,
    failed: bool,
    cut_off: bool,
    auto_settle_enabled: bool,
    is_worktree: bool,
    show_unread: bool,
    renaming: Option<Entity<InputState>>,
    menu_can_fork: bool,
    title_generating: bool,
    draft: bool,
    draft_kept: bool,
}

impl ThreadRowState {
    fn waiting(&self) -> bool {
        self.waiting_for_approval || self.waiting_for_input
    }
}

fn keeps_going(state: &ThreadRowState) -> Option<String> {
    let (tasks, agents) = state.background;
    let mut parts = Vec::new();
    if tasks > 0 {
        parts.push(tr_s!("sidebar.keeps_background", count = tasks));
    }
    if agents > 0 {
        parts.push(tr_s!("sidebar.keeps_agents", count = agents));
    }
    let wakes = &state.wakes;
    parts.extend(
        wakes
            .pull_requests
            .iter()
            .map(|key| tr_s!("background.keeps_watch", number = key.number)),
    );
    if let Some(at) = wakes.scheduled_at {
        parts.push(tr_s!(
            "sidebar.keeps_scheduled",
            time = crate::chat::model::format_local_time(at.saturating_mul(1000))
        ));
    }
    if wakes.notify > 0 {
        parts.push(crate::i18n::counted(
            "sidebar.keeps_notify_one",
            "sidebar.keeps_notify",
            wakes.notify as usize,
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn settled_scope(project: Option<&str>, hidden: &HashSet<String>) -> SettledScope {
    let mut except_projects: Vec<String> = match project {
        Some(_) => Vec::new(),
        None => hidden.iter().cloned().collect(),
    };
    except_projects.sort_unstable();
    SettledScope {
        project_id: project.map(str::to_owned),
        except_projects,
    }
}

fn project_threads<'a>(
    sessions: &'a [SessionMeta],
    project: Option<&str>,
    hidden: &HashSet<String>,
    held: &SettledHeld,
    selected: Option<&str>,
) -> ThreadSections<&'a SessionMeta> {
    let mut sections = partition_threads(sessions.iter().filter(|meta| {
        let of = meta.project_id.as_deref();
        match project {
            Some(id) => of == Some(id),
            None => of.is_none_or(|id| !hidden.contains(id)),
        }
    }));
    let scope = settled_scope(project, hidden);
    sections
        .settled
        .retain(|meta| held.reached(&scope, meta) || selected == Some(meta.id.as_str()));
    sections
}

fn project_group_threads<'a>(
    group: &'a ProjectGroup,
    held: &SettledHeld,
    selected: Option<&str>,
) -> (Vec<&'a SessionMeta>, Vec<&'a SessionMeta>, usize) {
    let scope = settled_scope(Some(&group.project.id), &HashSet::new());
    let (mut settled, active): (Vec<_>, Vec<_>) =
        group.sessions.iter().partition(|meta| meta.is_settled());
    settled.retain(|meta| held.reached(&scope, meta) || selected == Some(meta.id.as_str()));
    settled.sort_by_key(|meta| (thread_rank(meta, Standing::default()), &meta.id));
    (active, settled, held.count(&scope))
}

fn project_view_timestamp(meta: &SessionMeta) -> u64 {
    if meta.is_settled() {
        shown_timestamp(meta, Standing::default())
    } else {
        meta.updated_at
    }
}

crate::actions!(tcode_thread =>
    struct ThreadRename(ThreadKey);
    struct ThreadRegenerateTitle(ThreadKey);
    struct ThreadStopTitle(ThreadKey);
    struct ThreadFork(ThreadKey);
    struct ThreadMergeWorktree(ThreadKey);
    struct ThreadMarkUnread(ThreadKey);
    struct ThreadMoveToProject(ThreadKey);
    struct ThreadLinkPullRequest(ThreadKey);
);

crate::actions!(tcode => pub(crate) struct ThreadUndo;);

crate::actions!(tcode_thread =>
    struct ThreadCopyPath(ThreadKey);
    struct ThreadCopyId(ThreadKey);
    struct ThreadExportJsonl(ThreadKey);
    struct ThreadExportMarkdown(ThreadKey);
    struct ThreadArchive(ThreadKey);
    struct ThreadSettle(ThreadKey);
    struct ThreadAutoSettle(ThreadKey, bool);
    struct ThreadFollowUp(ThreadKey, bool);
    struct ThreadPark(ThreadKey, bool);
    struct ThreadStopWatches(ThreadKey);
);

crate::actions!(tcode_thread =>
    struct ThreadPin(ThreadKey);
    struct ThreadUnpin(ThreadKey);
    struct ThreadMove(ThreadKey, bool);
    struct ThreadArrange(ThreadKey);
);

#[derive(Clone, Copy, PartialEq, Eq)]
enum UndoKind {
    DiscardDraft,
    Settle,
    Unpin,
    Archive,
}
struct LifecycleUndo {
    kind: UndoKind,
    entries: Vec<UndoEntry>,
    harnesses: Vec<String>,
}
struct UndoEntry {
    host: HostKey,
    commands: Vec<Command>,
    reopen: Option<String>,
}
crate::actions!(tcode_thread =>
    struct ThreadMakeActive(ThreadKey);
    struct ThreadDelete(ThreadKey);
);

crate::actions!(tcode_project =>
    struct ProjectArchiveAll(ProjectKey);
    struct ProjectThreadRules(ProjectKey);
    struct ProjectDelete(ProjectKey);
    struct ChangeProjectIcon(ProjectKey);
    struct ChangeProjectRoot(ProjectKey);
    struct ProjectReveal(ProjectKey);
    struct MoveProjectToMachine(ProjectKey);
);

pub(super) fn confirm_remove_project(
    store: Entity<WorkspaceStore>,
    project_id: String,
    window: &mut Window,
    cx: &mut App,
) {
    let Some((project_name, count)) = store.read(cx).project_summary(&project_id) else {
        return;
    };
    window.confirm_dialog(
        cx,
        ConfirmSpec::new(
            tr!(
                "sidebar.remove_project_title",
                project = project_name.clone()
            ),
            crate::i18n::counted(
                "sidebar.remove_project_description_one",
                "sidebar.remove_project_description",
                count,
            ),
            tr!("sidebar.remove_project_action"),
            move |_, cx| {
                store.update(cx, |store, _cx| {
                    store.delete_project(project_id.clone());
                });
                true
            },
        )
        .danger(),
    );
}

crate::actions!(tcode_sidebar =>
    struct FilterProject(Option<ProjectKey>);
    pub(crate) struct StartDraftForProject(pub(crate) ProjectKey);
    pub(crate) struct QuickChat(pub(crate) HostKey);
    struct AddProject(HostKey);
    struct SortProjects(HostKey);
    struct ManageHosts;
    struct HostSettings(HostKey);
    struct SelectScope(tcode_client::host::WorkspaceScope);
    struct SelectMachine(HostKey);
);

struct ProjectMenu {
    key: ProjectKey,
    project: tcode_core::project::Project,
    image_host: crate::store::ImageHost,
    full: bool,
    view_only: bool,
    local: bool,
    can_archive: bool,
    move_label: Option<Cow<'static, str>>,
    share: Option<spaces::ShareTarget>,
}

impl ProjectMenu {
    fn of(
        store: &Entity<WorkspaceStore>,
        key: ProjectKey,
        share: Option<spaces::ShareTarget>,
        cx: &mut App,
    ) -> Option<Self> {
        let move_label = if store.read(cx).project_move(&key.project_id).is_some() {
            Some(tr!("machines.move.show_move"))
        } else if crate::move_project_dialog::offers_move(store, cx) {
            Some(tr!("machines.move.menu_item"))
        } else {
            None
        };
        let store = store.read(cx);
        let project = store
            .project(&key.project_id)
            .filter(|project| !project.quick_chat)?
            .clone();
        let can_archive = store.sidebar_sessions().iter().any(|meta| {
            meta.project_id.as_deref() == Some(key.project_id.as_str())
                && meta.archived_at.is_none()
                && !store.turn_running_for(&meta.id)
        });
        Some(Self {
            key,
            project,
            image_host: store.image_host(),
            full: store.may_operate(),
            view_only: store.view_only(),
            local: !store.is_remote(),
            can_archive,
            move_label,
            share,
        })
    }

    fn build(
        self,
        menu: crate::widgets::menu::PopupMenu,
        cx: &App,
    ) -> crate::widgets::menu::PopupMenu {
        let id = self.key;
        menu.when(self.full, |menu| {
            menu.menu(tr!("project_icon.title"), ChangeProjectIcon(id.clone()))
                .menu(
                    tr!("sidebar.change_project_root"),
                    ChangeProjectRoot(id.clone()),
                )
                .when_some(self.move_label, |menu, label| {
                    menu.menu(label, MoveProjectToMachine(id.clone()))
                })
                .menu(
                    tr!("sidebar.project_thread_rules"),
                    ProjectThreadRules(id.clone()),
                )
        })
        .when(!self.view_only, |menu| {
            menu.menu_with_enable(
                tr_s!("sidebar.archive_all"),
                ProjectArchiveAll(id.clone()),
                self.can_archive,
            )
        })
        .when(self.full, |menu| {
            menu.menu_element(ProjectDelete(id.clone()), |_, cx| {
                div()
                    .flex_1()
                    .text_color(cx.theme().danger_foreground)
                    .child(fade_text(tr!("sidebar.remove_project")))
            })
        })
        .when(self.local, |menu| {
            menu.menu(tr_s!("chat.reveal_in_file_manager"), ProjectReveal(id))
        })
        .when_some(self.share, |menu, share| {
            spaces::share_items(menu, &share, cx)
        })
    }

    fn fold_into(
        self,
        menu: crate::widgets::menu::PopupMenu,
        cx: &App,
    ) -> crate::widgets::menu::PopupMenu {
        let (host, project) = (self.image_host, self.project.clone());
        menu.separator().submenu_about(
            project.name.clone(),
            move |_, _| crate::project_icon::artwork(host, &project, 16.),
            |menu| self.build(menu, cx),
        )
    }
}

#[derive(Clone)]
struct HostMenu {
    host: HostKey,
    projects: Option<Vec<(ProjectKey, String)>>,
    sort: Option<String>,
}

impl HostMenu {
    fn build(&self, menu: crate::widgets::menu::PopupMenu) -> crate::widgets::menu::PopupMenu {
        let host = &self.host;
        let mut menu = menu;
        if let Some(projects) = &self.projects {
            menu = menu
                .label(tr!("sidebar.create_thread"))
                .menu(tr!("sidebar.quick_chat"), QuickChat(host.clone()));
            for (project, name) in projects {
                menu = menu.menu(name.clone(), StartDraftForProject(project.clone()));
            }
            menu = menu
                .separator()
                .menu(tr!("sidebar.add_project"), AddProject(host.clone()))
                .menu(tr!("settings.title"), HostSettings(host.clone()));
        }
        if let Some(sort) = &self.sort {
            menu = menu.menu(
                tr!("sidebar.sort", mode = sort.clone()),
                SortProjects(host.clone()),
            );
        }
        menu.separator()
            .menu(tr!("sidebar.manage_hosts"), ManageHosts)
    }
}

struct HostHeadingParts {
    title: SharedString,
    dot: gpui::Hsla,
    status: Option<gpui::AnyElement>,
    pair: Option<gpui::AnyElement>,
    mark: Option<gpui::AnyElement>,
    menu: gpui::AnyElement,
}

struct RenameState {
    thread: ThreadKey,
    input: Entity<InputState>,
    _sub: Subscription,
}

#[derive(Clone)]
struct CompactThreadRow {
    meta: SessionMeta,
    state: ThreadRowState,
    working: bool,
    row_id: SharedString,
    project_name: Option<SharedString>,
    host_name: Option<SharedString>,
    timestamp: u64,
    relative_time: SharedString,
    separator: bool,
}

#[derive(Clone)]
struct CompactProjectRow {
    project: ProjectKey,
    id: String,
    row_id: SharedString,
    name: SharedString,
    label: SharedString,
    count: SharedString,
    collapsed: bool,
}

#[derive(Clone)]
struct CompactHostRow {
    host: HostKey,
    row_id: SharedString,
    collapsed: Option<bool>,
}

#[derive(Clone)]
enum CompactListRow {
    Host(CompactHostRow),
    Project(CompactProjectRow),
    Caption {
        key: String,
        label: SharedString,
    },
    Settled {
        key: String,
        shelf: Shelf,
        count: usize,
    },
    More {
        key: String,
        shelf: Shelf,
        count: usize,
    },
    Empty {
        key: String,
    },
    Thread(Rc<CompactThreadRow>),
    BottomInset,
}

impl CompactListRow {
    fn key(&self) -> &str {
        match self {
            Self::Host(row) => &row.row_id,
            Self::Project(row) => &row.row_id,
            Self::Caption { key, .. } => key,
            Self::Settled { key, .. } => key,
            Self::More { key, .. } => key,
            Self::Empty { key } => key,
            Self::Thread(row) => &row.row_id,
            Self::BottomInset => "compact-bottom-inset",
        }
    }
}

enum FlatListRow {
    Host(HostKey),
    Thread(Box<ListedThread>),
    Boundary(ThreadSection, bool),
    Settled,
    More(usize),
    Empty,
    Hint(Cow<'static, str>),
}

impl FlatListRow {
    fn key(&self) -> (&'static str, &str) {
        match self {
            Self::Host(host) => ("host", host.name()),
            Self::Thread(row) => ("thread", &row.name),
            Self::Boundary(ThreadSection::Pinned, _) => ("pinned", ""),
            Self::Boundary(_, _) => ("active", ""),
            Self::Settled => ("settled", ""),
            Self::More(_) => ("more", ""),
            Self::Empty => ("empty", ""),
            Self::Hint(_) => ("hint", ""),
        }
    }
}

#[derive(Default)]
struct FlatFrame {
    rows: Vec<FlatListRow>,
    folds: Vec<f32>,
    scope: Option<ProjectKey>,
    settled_count: usize,
    project_names: HashMap<ProjectKey, String>,
    lists: ThreadLists,
}

enum GroupedListRow {
    Host {
        host: usize,
        collapsed: bool,
    },
    Project {
        host: usize,
        group: usize,
        collapsed: bool,
    },
    Thread(Box<ListedThread>),
    ToggleThreads {
        host: usize,
        group: usize,
        expanded: bool,
        label: SharedString,
    },
    Settled {
        host: usize,
        group: usize,
        count: usize,
    },
    SettledMore {
        host: usize,
        group: usize,
        count: usize,
    },
    Hint(Cow<'static, str>),
}

#[derive(Default)]
struct GroupedFrame {
    rows: Vec<GroupedListRow>,
    folds: Vec<f32>,
    lists: ThreadLists,
    hosts: usize,
}

impl GroupedListRow {
    fn key<'a>(&'a self, lists: &'a [HostLists], hosts: usize) -> (&'static str, Cow<'a, str>) {
        let project = |host: &usize, group: &usize| {
            let of = &lists[*host];
            named(hosts, &of.host, &of.groups[*group].project.id)
        };
        match self {
            Self::Host { host, .. } => ("host", Cow::Borrowed(lists[*host].host.name())),
            Self::Project { host, group, .. } => ("project", project(host, group)),
            Self::Thread(row) => ("thread", Cow::Borrowed(row.name.as_str())),
            Self::ToggleThreads { host, group, .. } => ("toggle", project(host, group)),
            Self::Settled { host, group, .. } => ("settled", project(host, group)),
            Self::SettledMore { host, group, .. } => ("settled-more", project(host, group)),
            Self::Hint(_) => ("hint", Cow::Borrowed("")),
        }
    }
}

#[derive(Clone)]
struct HostLists {
    host: HostKey,
    revision: u64,
    down: bool,
    groups: Rc<Vec<ProjectGroup>>,
    flat: Rc<Vec<SessionMeta>>,
    settled: Rc<SettledHeld>,
    flags: Rc<HashMap<String, ThreadFlags>>,
    hidden: Rc<HashSet<String>>,
}

impl HostLists {
    fn asks_user(&self) -> bool {
        self.flat
            .iter()
            .filter(|meta| {
                meta.project_id
                    .as_ref()
                    .is_none_or(|project| !self.hidden.contains(project))
            })
            .filter_map(|meta| self.flags.get(&meta.id))
            .any(ThreadFlags::asks_user)
    }
}

type ThreadLists = Rc<[HostLists]>;

#[derive(Clone, Default)]
struct CompactListModel {
    rows: Vec<CompactListRow>,
    folds: Vec<f32>,
    has_rows: bool,
    locale: String,
    minute: u64,
}

struct SidebarHost {
    key: HostKey,
    store: Entity<WorkspaceStore>,
    spaces_observer: SpacesObserver,
    _subscription: Subscription,
}

pub struct SessionsSidebar {
    page_origins: crate::motion::expand::Origins,
    hosts: Vec<SidebarHost>,
    scope_view: Option<crate::scope::ScopeView>,
    strip_scroll: gpui::ScrollHandle,
    strip_reveal: Option<scope_rows::StripReveal>,
    window_state: Entity<WindowState>,
    expanded_groups: HashSet<ProjectKey>,
    expanded_settled: HashSet<Shelf>,
    settled_limits: HashMap<Shelf, usize>,
    lifecycle_undo: Option<LifecycleUndo>,
    reveal_pinned: Option<ThreadKey>,
    row_swipes: swipe::RowSwipes,
    drag: Option<ThreadDrag>,
    landing: Option<Landing>,
    arrange_scope: Option<ProjectKey>,
    arrange_settled_expanded: bool,
    arrange_settled_fold: f32,
    arrange_list_state: ListState,
    arrange_row_keys: Vec<String>,
    arrange_flip: crate::motion::ListFlip,
    last_selected: Option<ThreadKey>,
    shown: ShownThreads,
    project_filter: Option<ProjectKey>,
    settled_scope: Option<(SidebarLayout, Option<ProjectKey>)>,
    renaming: Option<RenameState>,
    hover: crate::motion::ListHover,
    folds: HashMap<String, f32>,
    folding: bool,
    fold_scope: Option<String>,
    flat_list_state: ListState,
    flat_row_keys: Vec<(&'static str, String)>,
    flat_flip: crate::motion::ListFlip,
    flat_presence: presence::RowPresence<(Rc<FlatFrame>, usize)>,
    flat_drawn: Rc<FlatFrame>,
    flat_scroll: crate::motion::ListScroll,
    grouped_list_state: ListState,
    grouped_row_keys: Vec<(&'static str, String)>,
    grouped_flip: crate::motion::ListFlip,
    grouped_presence: presence::RowPresence<(Rc<GroupedFrame>, usize)>,
    grouped_drawn: Rc<GroupedFrame>,
    host_lists: Option<ThreadLists>,
    compact_list_state: ListState,
    compact_scroll: crate::motion::ListScroll,
    compact_model: Option<Rc<CompactListModel>>,
    compact_presence: presence::RowPresence<(Rc<CompactListModel>, usize, Option<swipe::Flight>)>,
    compact_flip: crate::motion::ListFlip,
    compact_model_dirty: bool,
    compact_reveal_active: bool,
    _subscriptions: Vec<Subscription>,
}

struct ThreadRows<'a> {
    pinned: Vec<Listed<'a>>,
    active: Vec<Listed<'a>>,
    settled: Vec<Listed<'a>>,
    settled_count: usize,
    settled_hidden_count: usize,
}

fn session_flags(sessions: &[SessionMeta], store: &WorkspaceStore) -> HashMap<String, ThreadFlags> {
    let mut waiting_agents: HashMap<String, WaitingAgent> = HashMap::new();
    for meta in sessions.iter().filter(|meta| meta.is_dispatched()) {
        use crate::store::{Attention, SubThreadState};
        let attention = if store.pending_approval_for(&meta.id) {
            Attention::Approval
        } else if store.pending_user_input_for(&meta.id) {
            Attention::Answer
        } else {
            continue;
        };
        let state = SubThreadState::of(
            store.agent_status(&meta.id).as_ref(),
            Some(meta),
            Some(attention),
            false,
            true,
        );
        if !matches!(
            state,
            SubThreadState::NeedsApproval | SubThreadState::Asking
        ) {
            continue;
        }
        let row = store.roster_row(&meta.id);
        if waiting_agents
            .get(&row)
            .is_none_or(|waiting| state == SubThreadState::NeedsApproval && waiting.state != state)
        {
            waiting_agents.insert(
                row,
                WaitingAgent {
                    state,
                    title: meta.title.clone().into(),
                },
            );
        }
    }
    sessions
        .iter()
        .map(|meta| {
            (
                meta.id.clone(),
                ThreadFlags {
                    unread: store.session_unread(&meta.id),
                    waiting_for_approval: store.pending_approval_for(&meta.id),
                    waiting_for_input: store.pending_user_input_for(&meta.id),
                    working: store.turn_running_for(&meta.id),
                    settle_blocked: store.settle_blocked_for(&meta.id),
                    failed: store.failed_for(&meta.id),
                    cut_off: meta.cut_off.is_some(),
                    background: {
                        let (tasks, agents) = store.activity(&meta.id).map_or((0, 0), |activity| {
                            (activity.background.tasks, activity.background.agents)
                        });
                        (tasks, agents + meta.agents_elsewhere())
                    },
                    wakes: store
                        .activity(&meta.id)
                        .map(|activity| activity.wakes.clone())
                        .unwrap_or_default(),
                    forks: store.activity(&meta.id).is_some_and(|activity| {
                        activity.fork != tcode_protocol::ForkAvailability::Unsupported
                    }),
                    standing: store.standing(meta),
                    waiting_agent: waiting_agents.remove(&meta.id),
                    native_asking: row::native_subagent_asking(store, &meta.id),
                },
            )
        })
        .collect()
}

impl SessionsSidebar {
    pub fn new(
        stores: Vec<Entity<WorkspaceStore>>,
        window_state: Entity<WindowState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut last_destination = window_state.read(cx).destination();
        let subscriptions = vec![cx.observe(&window_state, move |this, state, cx| {
            let state = state.read(cx);
            let destination = state.destination();
            if state.compact
                && last_destination == Destination::Thread
                && destination == Destination::Threads
            {
                this.compact_reveal_active = true;
                cx.notify();
            }
            last_destination = destination;
        })];
        let mut sidebar = Self {
            page_origins: Default::default(),
            hosts: Vec::new(),
            scope_view: None,
            strip_scroll: Default::default(),
            strip_reveal: None,
            window_state,
            expanded_groups: HashSet::new(),
            expanded_settled: HashSet::new(),
            settled_limits: HashMap::new(),
            lifecycle_undo: None,
            reveal_pinned: None,
            row_swipes: Default::default(),
            drag: None,
            landing: None,
            arrange_scope: None,
            arrange_settled_expanded: false,
            arrange_settled_fold: 0.,
            arrange_list_state: ListState::new(0, ListAlignment::Top, px(120.)),
            arrange_row_keys: Vec::new(),
            arrange_flip: Default::default(),
            last_selected: None,
            shown: ShownThreads::default(),
            project_filter: None,
            settled_scope: None,
            renaming: None,
            hover: crate::motion::ListHover::new(crate::material::HOVER),
            folds: HashMap::new(),
            folding: false,
            fold_scope: None,
            flat_list_state: ListState::new(0, ListAlignment::Top, px(120.)),
            flat_row_keys: Vec::new(),
            flat_flip: Default::default(),
            flat_presence: Default::default(),
            flat_drawn: Rc::default(),
            flat_scroll: Default::default(),
            grouped_list_state: ListState::new(0, ListAlignment::Top, px(120.)),
            grouped_row_keys: Vec::new(),
            grouped_flip: Default::default(),
            grouped_presence: Default::default(),
            grouped_drawn: Rc::default(),
            host_lists: None,
            compact_list_state: ListState::new(0, ListAlignment::Top, px(120.)),
            compact_presence: Default::default(),
            compact_flip: Default::default(),
            compact_scroll: Default::default(),
            compact_model: None,
            compact_model_dirty: true,
            compact_reveal_active: false,
            _subscriptions: subscriptions,
        };
        sidebar.set_hosts(stores, cx);
        sidebar
    }

    pub(crate) fn set_hosts(
        &mut self,
        stores: Vec<Entity<WorkspaceStore>>,
        cx: &mut Context<Self>,
    ) {
        let mut kept = std::mem::take(&mut self.hosts);
        self.hosts = stores
            .into_iter()
            .map(
                |store| match kept.iter().position(|host| host.store == store) {
                    Some(index) => kept.remove(index),
                    None => SidebarHost {
                        key: store.read(cx).host_key(),
                        spaces_observer: SpacesObserver::default(),
                        _subscription: cx.subscribe(&store, |this, _, change: &StoreChange, cx| {
                            if matches!(
                                change.topic,
                                TopicKind::Index
                                    | TopicKind::Settings
                                    | TopicKind::SessionStatus
                                    | TopicKind::ProjectMoves
                            ) {
                                this.compact_model_dirty = true;
                                cx.notify();
                            }
                        }),
                        store,
                    },
                },
            )
            .collect();
        if kept.is_empty() {
            return;
        }
        let listed = |host: &HostKey| self.hosts.iter().any(|listed| listed.key == *host);
        self.expanded_groups.retain(|project| listed(&project.host));
        let shelf_listed = |shelf: &Shelf| match shelf {
            Shelf::Recent => true,
            Shelf::Project(project) => listed(&project.host),
        };
        self.expanded_settled.retain(shelf_listed);
        self.settled_limits.retain(|shelf, _| shelf_listed(shelf));
        let gone = |thread: &Option<ThreadKey>| thread.as_ref().is_some_and(|t| !listed(&t.host));
        if gone(&self.reveal_pinned) {
            self.reveal_pinned = None;
        }
        if gone(&self.last_selected) {
            self.last_selected = None;
        }
        let gone =
            |project: &Option<ProjectKey>| project.as_ref().is_some_and(|p| !listed(&p.host));
        if gone(&self.project_filter) {
            self.project_filter = None;
        }
        if gone(&self.arrange_scope) {
            self.arrange_scope = None;
        }
        if self
            .renaming
            .as_ref()
            .is_some_and(|rename| !listed(&rename.thread.host))
        {
            self.renaming = None;
        }
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| !listed(&drag.thread.host))
        {
            self.drag = None;
        }
        if self
            .landing
            .as_ref()
            .is_some_and(|landing| !listed(&landing.thread.host))
        {
            self.landing = None;
        }
        self.compact_model_dirty = true;
        cx.notify();
    }

    pub(crate) fn page_origin(&self, route: Route) -> Option<(gpui::Bounds<Pixels>, Pixels)> {
        self.page_origins.begin_frame();
        self.page_origins.resolve(match route {
            Route::Hosts => HOSTS_BUTTON,
            Route::Usage => USAGE_BUTTON,
            Route::Settings => SETTINGS_BUTTON,
            Route::Chat => return None,
        })
    }

    fn render_machine_control(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let button = crate::material::toolbar_icon_button(
            HOSTS_BUTTON,
            IconName::Monitor,
            tr!("hosts.title"),
            false,
        )
        .dbg("sidebar-feature-hosts")
        .square()
        .click(cx, |this, _, window, cx| {
            this.on_manage_hosts(&ManageHosts, window, cx);
        });
        let radius = crate::material::radius_button(cx);
        let mark = |button| self.page_origins.mark(HOSTS_BUTTON, radius, button);
        let Some(lead) = self.sole_host().map(|host| host.store.clone()) else {
            return mark(button);
        };
        let name = crate::machines::host_title(&lead, cx);
        let detail = if lead.read(cx).is_remote() {
            Some(crate::remote::connection_label(lead.read(cx), cx))
        } else {
            crate::machines::own_name(&lead, cx)
        };
        let tooltip = match detail {
            Some(detail) => ss!("{name}\n{detail}"),
            None => name,
        };
        let dot = crate::motion::step(
            ("sidebar-hosts", "connection"),
            cx.theme()
                .connection_color(&lead.read(cx).connection_state()),
            window,
            cx,
        );
        h_flex()
            .gap_xs(cx)
            .child(mark(
                button.tooltip(tooltip).child(
                    crate::material::status_chip_dot(dot)
                        .absolute()
                        .top_0()
                        .right_0(),
                ),
            ))
            .child_if(lead.read(cx).view_only(), || {
                headers::view_only_mark("sidebar-hosts-view-only".into(), false, cx)
            })
            .into_any_element()
    }

    fn render_footer(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let usage = crate::material::toolbar_icon_button(
            USAGE_BUTTON,
            IconName::ChartPie,
            tr!("usage.title"),
            false,
        )
        .square()
        .click(cx, |this, _, _, cx| {
            this.window_state
                .update(cx, |state, cx| state.open_usage(cx));
        });
        let settings = crate::material::toolbar_icon_button(
            SETTINGS_BUTTON,
            IconName::Settings,
            tr!("settings.title"),
            false,
        )
        .dbg("sidebar-settings")
        .square()
        .child_if(crate::shell::settings_offer_update(cx), || {
            crate::settings_page::about::update_dot(cx)
                .dbg("sidebar-settings-update")
                .absolute()
                .top_0()
                .right_0()
        })
        .click(cx, |this, _, _, cx| {
            this.window_state
                .update(cx, |state, cx| state.open_settings(cx));
        });
        bar("sidebar-footer", Bar::Toolbar, false, cx)
            .child(self.render_machine_control(window, cx))
            .child(
                self.page_origins
                    .mark(USAGE_BUTTON, crate::material::radius_button(cx), usage),
            )
            .spacer()
            .child(self.page_origins.mark(
                SETTINGS_BUTTON,
                crate::material::radius_button(cx),
                settings,
            ))
    }
}

pub(crate) fn confirm_delete(
    store: Entity<WorkspaceStore>,
    session_id: String,
    title: String,
    ok_text: SharedString,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    if let Some(count) = store.read(cx).held_deletion_count(&session_id) {
        open_delete_confirmation(store, session_id, title, ok_text, count, window, cx);
        return;
    }
    use crate::WindowSpawnExt as _;
    let count = store.update(cx, |store, cx| store.fetch_deletion_count(&session_id, cx));
    window.spawn_then(cx, count, |count, window, cx| match count {
        Ok(count) => open_delete_confirmation(store, session_id, title, ok_text, count, window, cx),
        Err(error) => window.notify_error(tr!("settings.archived_failed", error = error), cx),
    });
}

fn open_delete_confirmation(
    store: Entity<WorkspaceStore>,
    session_id: String,
    title: String,
    ok_text: SharedString,
    count: usize,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let description = if count > 1 {
        tr!("sidebar.delete_tree_description", count = count)
    } else {
        tr!("sidebar.delete_description")
    };
    window.confirm_dialog(
        cx,
        ConfirmSpec::new(
            tr!("sidebar.delete_title", title = title),
            description,
            ok_text,
            move |window, cx| {
                let store = store.clone();
                let session_id = session_id.clone();
                window.defer(cx, move |window, cx| {
                    proceed_delete(store, session_id, window, cx);
                });
                true
            },
        )
        .danger(),
    );
}

pub(crate) fn proceed_delete(
    store: Entity<WorkspaceStore>,
    session_id: String,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let orphan = store.read(cx).worktree_orphaned_by_delete(&session_id);
    let Some(worktree) = orphan else {
        store.update(cx, |store, _cx| {
            store.delete_session(session_id, false);
        });
        return;
    };
    let path = worktree.display().to_string();
    let keep = session_id.clone();
    let store_keep = store.clone();
    window.confirm_dialog(
        cx,
        ConfirmSpec::new(
            tr!("sidebar.worktree_cleanup_title"),
            tr!("sidebar.worktree_cleanup_description", path = path),
            tr!("sidebar.worktree_cleanup_remove"),
            move |_, cx| {
                store.update(cx, |store, _| {
                    store.delete_session(session_id.clone(), true)
                });
                true
            },
        )
        .danger()
        .cancel_text(tr!("sidebar.worktree_cleanup_keep"))
        .on_cancel(move |_, cx| {
            store_keep.update(cx, |store, _| store.delete_session(keep.clone(), false));
            true
        }),
    );
}

const COMPACT_THREAD_ROW_HEIGHT: f32 = row::PHONE_ROW_HEIGHT + 1.;

fn thread_list_scrollbar(
    id: &'static str,
    state: &ListState,
    estimated_row_height: f32,
) -> impl IntoElement {
    kids!(
        div().fill_abs(),
        crate::scroll::list_height_hint(state, px(estimated_row_height),),
        Scrollbar::vertical(state).id(id)
    )
}

fn replace_list_rows<K: PartialEq>(
    state: &ListState,
    previous_key: impl Fn(usize) -> Option<K>,
    keys: impl ExactSizeIterator<Item = K>,
) {
    replace_rows(state, previous_key, keys.collect());
}

fn replace_gliding_rows<K: PartialEq>(
    state: &ListState,
    flip: &crate::motion::ListFlip,
    previous_key: impl Fn(usize) -> Option<K>,
    keys: impl ExactSizeIterator<Item = K>,
    window: &mut Window,
) {
    let keys: Vec<K> = keys.collect();
    flip.replace(state, &previous_key, &keys, window);
    replace_rows(state, previous_key, keys);
}

fn replace_rows<K: PartialEq>(
    state: &ListState,
    previous_key: impl Fn(usize) -> Option<K>,
    keys: Vec<K>,
) {
    let mut anchor = state.logical_scroll_top();
    let count = keys.len();
    let at_top = anchor.item_ix == 0 && anchor.offset_in_item <= px(0.);
    let position = |key: &K| keys.iter().position(|other| other == key);
    let index = previous_key(anchor.item_ix).and_then(|top| {
        let index = position(&top)?;
        let neighbour_kept =
            |old: Option<K>, new: Option<&K>| old.is_some_and(|old| new == Some(&old));
        let before = anchor.item_ix.checked_sub(1).and_then(&previous_key);
        let after = previous_key(anchor.item_ix + 1);
        (neighbour_kept(
            before,
            index.checked_sub(1).and_then(|index| keys.get(index)),
        ) || neighbour_kept(after, keys.get(index + 1)))
        .then_some(index)
    });
    state.splice(0..state.item_count(), count);
    if at_top || count == 0 {
        return;
    }
    anchor.item_ix = index.unwrap_or(anchor.item_ix).min(count - 1);
    state.scroll_to(anchor);
}

impl Render for SessionsSidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scope = (
            DevicePreferences::sidebar_layout(cx),
            self.project_filter.clone(),
        );
        if self.settled_scope.as_ref() != Some(&scope) {
            self.settled_scope = Some(scope);
            self.expanded_settled.clear();
            self.settled_limits.clear();
            self.compact_model_dirty = true;
        }
        if self.hosts.is_empty() {
            return crate::empty();
        }
        self.reveal_selected_settled(cx);
        self.want_settled(cx);
        self.sample_folds(window, cx);
        self.clear_finished_drag(cx);
        for host in &mut self.hosts {
            let spaces = spaces::for_store(&host.store, cx);
            host.spaces_observer.watch(spaces.as_ref(), cx);
        }
        let thread_lists = self.thread_lists(cx);
        if self.compact(cx) {
            return self.render_compact(window, cx);
        }

        let layout = DevicePreferences::sidebar_layout(cx);
        let current = usize::from(layout == SidebarLayout::Flat);
        let loading = self.threads_loading(cx);
        let layout_fade = |id: &'static str, window: &mut Window, cx: &mut App| {
            if loading {
                let rest = (0..2).map(|layer| f32::from(u8::from(layer == current)));
                crate::motion::CrossFade::sampled(id, current, rest.collect())
            } else {
                crate::motion::CrossFade::new(id, current, 2, window, cx)
            }
        };
        let fade = layout_fade("sidebar-layout", window, cx);
        let (mut headers, mut lists) = (Vec::new(), Vec::new());
        if fade.shows(0) {
            let (header, list) = self.render_grouped_layout(thread_lists.clone(), window, cx);
            headers.push((0, header));
            lists.push((0, v_flex().size_full().child(list).into_any_element()));
        }
        if fade.shows(1) {
            let (header, list) = self.render_flat_layout(thread_lists, window, cx);
            headers.push((1, header));
            lists.push((1, v_flex().size_full().child(list).into_any_element()));
        }
        let header = layout_fade("sidebar-layout-header", window, cx)
            .span()
            .render(headers)
            .into_any_element();
        let thread_list = fade.fill().render(lists).grow_min_h().into_any_element();

        let root = crate::window_seam::inset_from_seam(
            v_flex().size_full().bg(cx.theme().sidebar),
            "sidebar-seam",
            gpui::Edges {
                right: false,
                ..gpui::Edges::all(true)
            },
            window,
            cx,
        )
        .text_color(cx.theme().sidebar_foreground);
        let root = crate::on_actions!(
            Self::attach_row_actions(root, cx),
            cx => Self::on_filter_project,
        );
        crate::kids!(
            root,
            self.render_app_row(window, cx),
            self.render_search_row(cx),
            ..self.render_scope_row(cx),
            ..self.render_machine_strip(window, cx),
            header,
            self.loading_body(
                |this, window, cx| {
                    kids!(
                        v_flex().grow_min_h(),
                        this.pending_thread_rows(window, cx),
                        thread_list
                    )
                    .into_any_element()
                },
                window,
                cx,
            ),
            self.render_footer(window, cx),
        )
        .into_any_element()
    }
}

impl SessionsSidebar {
    pub fn set_scope_view(&mut self, view: crate::scope::ScopeView, cx: &mut Context<Self>) {
        if self.scope_view.as_ref() == Some(&view) {
            return;
        }
        let previous = self.scope_view.replace(view);
        let shown =
            |view: &Option<crate::scope::ScopeView>| view.as_ref().map(|view| view.visible.clone());
        if shown(&previous) != shown(&self.scope_view) {
            self.expanded_settled.remove(&Shelf::Recent);
            self.settled_limits.remove(&Shelf::Recent);
            self.compact_model_dirty = true;
        }
        let picked = |view: &Option<crate::scope::ScopeView>| {
            view.as_ref()
                .map(|view| (view.selected.clone(), view.machine.clone()))
        };
        if picked(&previous) != picked(&self.scope_view) {
            self.strip_reveal = Some(scope_rows::StripReveal::Pending);
        }
        cx.notify();
    }

    pub fn scope_view(&self) -> Option<&crate::scope::ScopeView> {
        self.scope_view.as_ref()
    }

    pub(super) fn attach_row_actions(el: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        crate::on_actions!(
            el,
            cx =>
            Self::on_link_pull_request,
            Self::on_rename,
            Self::on_regenerate_title,
            Self::on_stop_title,
            Self::on_fork,
            Self::on_merge_worktree,
            Self::on_move_to_project,
            Self::on_mark_unread,
            Self::on_copy_path,
            Self::on_copy_id,
            Self::on_export_jsonl,
            Self::on_export_markdown,
            Self::on_settle,
            Self::on_auto_settle,
            Self::on_follow_up,
            Self::on_park,
            Self::on_stop_watches,
            Self::on_make_active,
            Self::on_pin,
            Self::on_unpin,
            Self::on_move,
            Self::on_arrange,
            Self::on_archive,
            Self::on_delete,
            Self::on_project_archive_all,
            Self::on_project_thread_rules,
            Self::on_project_delete,
            Self::on_change_project_icon,
            Self::on_change_project_root,
            Self::on_project_reveal,
            Self::on_move_project_to_machine,
            Self::on_toggle_share,
            Self::on_new_space_and_share,
            Self::on_add_project,
            Self::on_sort_projects,
            Self::on_manage_hosts,
            Self::on_host_settings,
            Self::on_select_scope,
            Self::on_select_machine,
        )
    }
}

#[cfg(test)]
mod tests;
