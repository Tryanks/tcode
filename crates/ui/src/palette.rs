use crate::motion::STEP;
use crate::ui_prelude::*;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use crate::scene::list;
use crate::scene::{Focusable, RowList};
use crate::session::{Focus, Subscription, Task};
use crate::widgets::input::{Input, InputEvent, InputState};
use agent::ProviderKind;
use fuju::Role;
use tcode_core::fuzzy::fuzzy_score;
use tcode_protocol::{SessionContentHits, ThreadExportFormat};

use crate::provider_card::profile_glyph;
use crate::settings::ThemeMode;
use crate::store::{
    DraftTarget, HostKey, StoreChange, ThreadKey, TopicKind, WorkspaceStore, draft_choices,
};
use crate::time::humanize_ago;
use crate::window_state::{PaletteMode, WindowState};

crate::tr_scope!("palette.");
const MESSAGE_HITS: u32 = 50;
const DESKTOP_TOP_OFFSET: f32 = 96.;

#[derive(Clone)]
enum Action {
    NewThread(DraftTarget),
    OpenSettings,
    OpenUsage,
    ToggleTheme,
    ToggleDiff,
    ToggleTerminal,
    OpenPreview,
    CheckUpdates(HostKey),
    MergeWorktree(ThreadKey),
    ExportThread {
        thread: ThreadKey,
        cwd: std::path::PathBuf,
        format: ThreadExportFormat,
    },
    OpenThread {
        thread: ThreadKey,
        turn: Option<usize>,
    },
    Pane(Rc<dyn crate::scene::Action>),
    MoreHits(HostKey),
}

impl Action {
    fn host(&self) -> Option<&HostKey> {
        match self {
            Self::NewThread(target) => Some(&target.host),
            Self::CheckUpdates(host) | Self::MoreHits(host) => Some(host),
            Self::MergeWorktree(thread)
            | Self::ExportThread { thread, .. }
            | Self::OpenThread { thread, .. } => Some(&thread.host),
            Self::OpenSettings
            | Self::OpenUsage
            | Self::ToggleTheme
            | Self::ToggleDiff
            | Self::ToggleTerminal
            | Self::OpenPreview
            | Self::Pane(_) => None,
        }
    }
}

#[derive(Clone)]
struct Item {
    icon: IconName,
    label: String,
    subtitle: Option<String>,
    provider: Option<(ProviderKind, Option<String>)>,
    updated_at: Option<u64>,
    host_name: Option<SmolStr>,
    current: bool,
    action: Action,
}

impl Item {
    fn new(icon: IconName, label: String, action: Action) -> Self {
        Self {
            icon,
            label,
            subtitle: None,
            provider: None,
            updated_at: None,
            host_name: None,
            current: false,
            action,
        }
    }
}

struct Group {
    label: String,
    items: Vec<Item>,
    hits_of: Option<HostKey>,
}

struct PaletteHost {
    store: Model<WorkspaceStore>,
    _subscription: Subscription,
}

enum Row {
    Caption(String),
    Item(usize),
}

struct Results {
    rows: Vec<Row>,
    items: Vec<Item>,
}

pub struct CommandPalette {
    hosts: Vec<PaletteHost>,
    window_state: Model<WindowState>,
    query: Model<InputState>,
    focus_handle: Focus,
    selected: usize,
    content_hits: HashMap<HostKey, SessionContentHits>,
    results: Option<Rc<Results>>,
    list_state: RowList,
    arrived: crate::motion::list_rows::ListRows<(), ()>,
    hits_arrived: Vec<HostKey>,
    list_scroll: crate::motion::ListScroll,
    opened: bool,
    select_current: bool,
    _search_tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
    motion: crate::motion::owned::Owned,
}

impl CommandPalette {
    pub fn new(
        window_state: Model<WindowState>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let query = cx.model(|cx| InputState::new(window, cx));

        let subscriptions = vec![cx.subscribe_in(
            &query,
            window,
            |this, _query, event, window, cx| match event {
                InputEvent::Change => {
                    this.selected = 0;
                    this.schedule_content_search(cx);
                    this.invalidate_results(true, cx);
                }
                InputEvent::PressEnter { .. } => {
                    this.activate_selected(window, cx);
                }
                _ => {}
            },
        )];

        Self {
            hosts: Vec::new(),
            window_state,
            query,
            focus_handle: cx.focus_handle(),
            selected: 0,
            motion: Default::default(),
            content_hits: HashMap::new(),
            results: None,
            list_state: RowList::new(0, 120.),
            arrived: crate::motion::list_rows::ListRows::over(STEP),
            hits_arrived: Vec::new(),
            list_scroll: Default::default(),
            opened: false,
            select_current: false,
            _search_tasks: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    pub(crate) fn set_stores(
        &mut self,
        stores: Vec<Model<WorkspaceStore>>,
        cx: &mut ModelCx<Self>,
    ) {
        let mut kept = std::mem::take(&mut self.hosts);
        self.hosts = stores
            .into_iter()
            .map(
                |store| match kept.iter().position(|host| host.store == store) {
                    Some(index) => kept.swap_remove(index),
                    None => PaletteHost {
                        _subscription: cx.subscribe(&store, |this, _, change: &StoreChange, cx| {
                            if matches!(change.topic, TopicKind::Index | TopicKind::Settings) {
                                this.invalidate_results(false, cx);
                            }
                        }),
                        store,
                    },
                },
            )
            .collect();
        let listed: Vec<HostKey> = self
            .hosts
            .iter()
            .map(|host| host.store.read(cx).host_key())
            .collect();
        self.content_hits.retain(|host, _| listed.contains(host));
        self.invalidate_results(false, cx);
    }

    fn store_of(
        &self,
        host: &HostKey,
        cx: &crate::session::ClientUi,
    ) -> Option<Model<WorkspaceStore>> {
        self.hosts
            .iter()
            .find(|listed| listed.store.read(cx).host_key() == *host)
            .map(|listed| listed.store.clone())
    }

    fn current(
        &self,
        cx: &crate::session::ClientUi,
    ) -> Option<(Model<WorkspaceStore>, Option<String>)> {
        match crate::shell::current_thread(cx) {
            Some(thread) => Some((self.store_of(&thread.host, cx)?, Some(thread.session_id))),
            None => Some((crate::shell::current_store(cx)?, None)),
        }
    }

    pub fn open(&mut self, focus_query: bool, window: &mut Surface, cx: &mut ModelCx<Self>) {
        self.query.update(cx, |state, cx| {
            state.set_value(String::new(), window, cx);
            if focus_query {
                state.focus(window, cx);
            }
        });
        if !focus_query {
            self.focus_handle.focus(window, cx);
        }
        self.selected = 0;
        self.content_hits.clear();
        self._search_tasks.clear();
        self.invalidate_results(true, cx);
        self.opened = true;
        self.select_current = matches!(
            self.window_state.read(cx).palette_mode,
            PaletteMode::Projects(Some(_))
        );
    }

    fn schedule_content_search(&mut self, cx: &mut ModelCx<Self>) {
        self.content_hits.clear();
        self._search_tasks.clear();

        let raw = self.query.read(cx).value().to_string();
        let query = raw.trim();
        if self.window_state.read(cx).picking_project()
            || query.is_empty()
            || query.starts_with('>')
        {
            return;
        }
        for host in &self.hosts {
            let task = Self::search_host(
                host.store.clone(),
                query.to_string(),
                MESSAGE_HITS,
                Some(Duration::from_millis(150)),
                cx,
            );
            self._search_tasks.push(task);
        }
    }

    fn search_host(
        store: Model<WorkspaceStore>,
        query: String,
        limit: u32,
        debounce: Option<Duration>,
        cx: &mut ModelCx<Self>,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            if let Some(debounce) = debounce {
                cx.clock().sleep(debounce).await;
            }
            let (host, titles, hits) = store.update(cx, |store, cx| {
                (
                    store.host_key(),
                    store.find_settled(query.clone(), cx),
                    store.search_session_content(query, limit, cx),
                )
            });
            let listed = this.clone();
            cx.spawn(async move |cx| {
                titles.await;
                let _ = listed.update(cx, |palette, cx| palette.invalidate_results(false, cx));
            })
            .detach();
            let hits = hits.await;
            let _ = this.update(cx, |palette, cx| {
                palette.apply_content_hits(host, hits, cx);
            });
        })
    }

    fn more_hits(&mut self, host: &HostKey, cx: &mut ModelCx<Self>) {
        let Some(store) = self.store_of(host, cx) else {
            return;
        };
        let shown = self
            .content_hits
            .get(host)
            .map_or(0, |found| found.hits.len());
        let query = self.query.read(cx).value().trim().to_string();
        let limit = u32::try_from(shown)
            .unwrap_or(u32::MAX)
            .saturating_add(MESSAGE_HITS);
        let task = Self::search_host(store, query, limit, None, cx);
        self._search_tasks.push(task);
    }

    fn apply_content_hits(
        &mut self,
        host: HostKey,
        hits: SessionContentHits,
        cx: &mut ModelCx<Self>,
    ) {
        self.content_hits.insert(host.clone(), hits);
        self.hits_arrived.push(host);
        self.invalidate_results(false, cx);
    }

    fn invalidate_results(&mut self, scroll_to_top: bool, cx: &mut ModelCx<Self>) {
        self.results = None;
        if scroll_to_top {
            self.list_scroll.cancel();
            self.list_state
                .restore(crate::scene::ListPosition::default());
        }
        cx.changed();
    }

    fn results(&mut self, window: &Surface, cx: &ModelCx<Self>) -> Rc<Results> {
        if let Some(results) = &self.results {
            return results.clone();
        }
        self.arrived.clear();
        let arrived = std::mem::take(&mut self.hits_arrived);
        let at = cx.clock().now();
        let mut rows = Vec::new();
        let mut items = Vec::new();
        for group in self.groups(window, cx) {
            let start = rows.len();
            if !group.label.is_empty() {
                rows.push(Row::Caption(group.label));
            }
            for item in group.items {
                rows.push(Row::Item(items.len()));
                items.push(item);
            }
            if !cx.reduce_motion() && group.hits_of.is_some_and(|host| arrived.contains(&host)) {
                for index in start..rows.len() {
                    self.arrived.arrive(
                        index as u64,
                        crate::motion::list_rows::Arrival::Appended,
                        (),
                        at,
                    );
                }
            }
        }
        let top = self.list_state.top();
        self.list_state.splice(0..self.list_state.len(), rows.len());
        if top.index < rows.len() {
            self.list_state.restore(top);
        }
        let results = Rc::new(Results { rows, items });
        self.results = Some(results.clone());
        results
    }

    fn close(&self, cx: &mut ModelCx<Self>) {
        self.window_state
            .update(cx, |state, cx| state.close_palette(cx));
    }

    fn groups(&self, window: &Surface, cx: &ModelCx<Self>) -> Vec<Group> {
        let raw = self.query.read(cx).value().to_string();
        if let PaletteMode::Projects(current) = &self.window_state.read(cx).palette_mode {
            return vec![self.picker_group(raw.trim(), current.as_ref(), cx)];
        }
        let actions_only = raw.trim_start().starts_with('>');
        let query = if actions_only {
            raw.trim_start()
                .trim_start_matches('>')
                .trim_start()
                .to_string()
        } else {
            raw
        };
        let several = crate::shell::several_hosts(cx);
        let on_host = |store: &WorkspaceStore| several.then(|| store.host_title());
        let hosts: Vec<&PaletteHost> = self
            .hosts
            .iter()
            .filter(|host| !(several && crate::sidebar::host_down(host.store.read(cx))))
            .collect();

        let mut actions: Vec<(i32, Item)> = Vec::new();
        let mut push_action = |label: String, icon: IconName, action: Action| {
            if let Some(score) = fuzzy_score(&query, &label) {
                actions.push((score, Item::new(icon, label, action)));
            }
        };
        for choice in draft_choices(self.hosts.iter().map(|host| host.store.read(cx))) {
            let label = match (choice.target.project_id.is_some(), choice.host_name) {
                (true, Some(host)) => t!("new_thread_on", project = choice.label, host = host),
                (true, None) => t!("new_thread", project = choice.label),
                (false, Some(host)) => t!("quick_chat_on", host = host),
                (false, None) => tr!("sidebar.quick_chat"),
            };
            push_action(
                label.into_owned(),
                IconName::Plus,
                Action::NewThread(choice.target),
            );
        }
        push_action(
            ts!("open_settings"),
            IconName::Settings,
            Action::OpenSettings,
        );
        push_action(tr_s!("usage.open"), IconName::ChartPie, Action::OpenUsage);
        push_action(ts!("toggle_theme"), IconName::Moon, Action::ToggleTheme);
        push_action(ts!("toggle_diff"), IconName::PanelRight, Action::ToggleDiff);
        push_action(
            ts!("toggle_terminal"),
            IconName::SquareTerminal,
            Action::ToggleTerminal,
        );
        let current = self.current(cx);
        if current
            .as_ref()
            .is_some_and(|(store, _)| store.read(cx).offers_preview())
        {
            push_action(ts!("open_preview"), IconName::Globe, Action::OpenPreview);
        }
        let pane = |action: Box<dyn crate::scene::Action>| Action::Pane(action.into());
        if let Some(panes) = crate::shell::pane_controls(window, cx) {
            use crate::panes::{
                CloseOtherPanes, ClosePane, FocusPane, MoveThreadToPane, SplitDown, SplitRight,
                SwapPane, ZoomPane,
            };
            if panes.split_right {
                push_action(
                    tr_s!("panes.split_right"),
                    IconName::Columns2,
                    pane(Box::new(SplitRight)),
                );
            }
            if panes.split_down {
                push_action(
                    tr_s!("panes.split_down"),
                    IconName::Rows2,
                    pane(Box::new(SplitDown)),
                );
            }
            if panes.close {
                push_action(
                    tr_s!("panes.close"),
                    IconName::Close,
                    pane(Box::new(ClosePane)),
                );
            }
            if panes.close_others {
                push_action(
                    tr_s!("panes.close_others"),
                    IconName::Close,
                    pane(Box::new(CloseOtherPanes)),
                );
            }
            if panes.zoom {
                let (label, icon) = if panes.zoomed {
                    (tr!("panes.unzoom"), IconName::Minimize2)
                } else {
                    (tr!("panes.zoom"), IconName::Maximize2)
                };
                push_action(label.into_owned(), icon, pane(Box::new(ZoomPane)));
            }
            if panes.zoom && !panes.zoomed {
                let moves = [
                    (
                        tr!("panes.focus_left"),
                        IconName::ArrowLeft,
                        FocusPane::Left,
                    ),
                    (
                        tr!("panes.focus_right"),
                        IconName::ArrowRight,
                        FocusPane::Right,
                    ),
                    (tr!("panes.focus_up"), IconName::ArrowUp, FocusPane::Up),
                    (
                        tr!("panes.focus_down"),
                        IconName::ArrowDown,
                        FocusPane::Down,
                    ),
                    (
                        tr!("panes.focus_next"),
                        IconName::ChevronRight,
                        FocusPane::Next,
                    ),
                    (
                        tr!("panes.focus_previous"),
                        IconName::ChevronLeft,
                        FocusPane::Previous,
                    ),
                ];
                for (label, icon, action) in moves {
                    push_action(label.into_owned(), icon, pane(Box::new(action)));
                }
            }
            for side in panes.sides() {
                let swap = SwapPane(side);
                push_action(swap.label().into_owned(), side.icon(), pane(Box::new(swap)));
            }
            if panes.moves {
                for side in panes.sides() {
                    let to = MoveThreadToPane(side);
                    push_action(to.label().into_owned(), side.icon(), pane(Box::new(to)));
                }
            }
        }
        for layout in crate::shell::pane_layouts(window, cx) {
            push_action(
                layout.label().into_owned(),
                layout.icon(),
                pane(Box::new(layout)),
            );
        }
        for host in &hosts {
            let store = host.store.read(cx);
            if store.may_operate() {
                push_action(
                    match on_host(store) {
                        Some(host) => t!("check_updates_on", host = host),
                        None => t!("check_updates"),
                    }
                    .into_owned(),
                    IconName::Inbox,
                    Action::CheckUpdates(store.host_key()),
                );
            }
        }
        if let Some((store, Some(session_id))) = &current
            && let store = store.read(cx)
            && let Some(meta) = store.thread_meta(session_id)
        {
            let thread = store.thread_key(&meta.id);
            if meta.worktree.is_some() {
                push_action(
                    ts!("merge_worktree"),
                    IconName::Inbox,
                    Action::MergeWorktree(thread.clone()),
                );
            }
            for (label, format) in [
                (ts!("export_jsonl"), ThreadExportFormat::Jsonl),
                (ts!("export_markdown"), ThreadExportFormat::Markdown),
            ] {
                push_action(
                    label,
                    IconName::Inbox,
                    Action::ExportThread {
                        thread: thread.clone(),
                        cwd: meta.cwd.clone(),
                        format,
                    },
                );
            }
        }
        actions.sort_by_key(|b| std::cmp::Reverse(b.0));

        let mut groups = Vec::new();
        if !actions.is_empty() {
            groups.push(Group {
                label: ts!("actions"),
                items: actions.into_iter().map(|(_, i)| i).collect(),
                hits_of: None,
            });
        }
        if actions_only {
            return groups;
        }

        for host in &hosts {
            let store = host.store.read(cx);
            let mut threads: Vec<(i32, Item)> = Vec::new();
            for group in store.grouped_sessions() {
                for meta in &group.sessions {
                    if let Some(score) = fuzzy_score(&query, &meta.title) {
                        threads.push((
                            score,
                            Item {
                                subtitle: Some(crate::project_icon::label(&group.project)),
                                provider: Some((meta.provider, meta.profile_id.clone())),
                                updated_at: Some(meta.updated_at),
                                ..Item::new(
                                    IconName::SquareTerminal,
                                    meta.title.clone(),
                                    Action::OpenThread {
                                        thread: store.thread_key(&meta.id),
                                        turn: None,
                                    },
                                )
                            },
                        ));
                    }
                }
            }
            threads.sort_by_key(|b| std::cmp::Reverse(b.0));
            if !threads.is_empty() {
                groups.push(Group {
                    label: match on_host(store) {
                        Some(host) => t!("threads_on", host = host),
                        None => t!("threads"),
                    }
                    .into_owned(),
                    items: threads.into_iter().map(|(_, i)| i).collect(),
                    hits_of: None,
                });
            }
        }

        if query.trim().is_empty() {
            return groups;
        }
        for host in &hosts {
            let store = host.store.read(cx);
            let key = store.host_key();
            let Some(found) = self.content_hits.get(&key) else {
                continue;
            };
            if !found.unreadable.is_empty() {
                groups.push(Group {
                    label: ts!("messages_unreadable", reason = found.unreadable.join("; ")),
                    items: Vec::new(),
                    hits_of: None,
                });
            }
            if found.hits.is_empty() {
                continue;
            }
            let sessions = store.sidebar_sessions();
            let mut messages: Vec<Item> = found
                .hits
                .iter()
                .map(|hit| {
                    let meta = sessions.iter().find(|meta| meta.id == hit.session_id);
                    Item {
                        subtitle: Some(hit.snippet.clone()),
                        provider: meta.map(|meta| (meta.provider, meta.profile_id.clone())),
                        updated_at: meta.map(|meta| meta.updated_at),
                        ..Item::new(
                            IconName::Search,
                            hit.session_title.clone(),
                            Action::OpenThread {
                                thread: store.thread_key(&hit.session_id),
                                turn: Some(hit.turn),
                            },
                        )
                    }
                })
                .collect();
            if found.truncated {
                messages.push(Item::new(
                    IconName::Plus,
                    ts!("more_messages"),
                    Action::MoreHits(key.clone()),
                ));
            }
            groups.push(Group {
                label: match on_host(store) {
                    Some(host) => t!("messages_on", host = host),
                    None => t!("messages"),
                }
                .into_owned(),
                items: messages,
                hits_of: Some(key),
            });
        }
        groups
    }

    fn picker_group(
        &self,
        query: &str,
        current: Option<&DraftTarget>,
        cx: &ModelCx<Self>,
    ) -> Group {
        let visible = crate::machines::visible(cx);
        let offered: Vec<&WorkspaceStore> = self
            .hosts
            .iter()
            .map(|host| host.store.read(cx))
            .filter(|store| {
                let host = store.host_key();
                visible.contains(&host) || current.is_some_and(|current| current.host == host)
            })
            .collect();
        let items = draft_choices(offered.into_iter())
            .into_iter()
            .filter_map(|choice| {
                let matches = fuzzy_score(query, &choice.label).is_some()
                    || choice
                        .host_name
                        .as_ref()
                        .is_some_and(|host| host.to_lowercase().starts_with(&query.to_lowercase()));
                matches.then(|| Item {
                    updated_at: choice.updated_at,
                    host_name: choice.host_name,
                    current: current == Some(&choice.target),
                    ..Item::new(
                        IconName::Folder,
                        choice.label,
                        Action::NewThread(choice.target),
                    )
                })
            })
            .collect();
        Group {
            label: String::new(),
            items,
            hits_of: None,
        }
    }

    fn activate_selected(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let results = self.results(window, cx);
        if let Some(item) = results.items.get(self.selected) {
            self.activate(item.action.clone(), window, cx);
        }
    }

    fn activate(&mut self, action: Action, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let store = action.host().and_then(|host| self.store_of(host, cx));
        match action {
            Action::NewThread(target) => {
                self.close(cx);
                if let Some(store) = store {
                    store.update(cx, |store, cx| store.start_draft_in(target.project_id, cx));
                }
            }
            Action::OpenUsage => self
                .window_state
                .update(cx, |state, cx| state.open_usage(cx)),
            Action::OpenSettings => {
                self.window_state
                    .update(cx, |state, cx| state.open_settings(cx));
            }
            Action::ToggleTheme => {
                let next = if cx.theme().mode.is_dark() {
                    ThemeMode::Light
                } else {
                    ThemeMode::Dark
                };
                crate::device::DevicePreferences::set_theme(next, window, cx);
                self.close(cx);
            }
            Action::ToggleDiff => {
                if let Some((store, Some(session_id))) = self.current(cx) {
                    store.update(cx, |store, cx| {
                        store.toggle_tab_panel_for(&session_id, tcode_core::ui::RightTab::Diff, cx)
                    });
                }
                self.close(cx);
            }
            Action::ToggleTerminal => {
                if let Some((store, Some(session_id))) = self.current(cx) {
                    store.update(cx, |store, cx| {
                        store.toggle_terminal_panel_for(session_id, cx)
                    });
                }
                self.close(cx);
            }
            Action::OpenPreview => {
                if let Some((store, session_id)) = self.current(cx) {
                    store.update(cx, |store, cx| {
                        store.open_preview_panel_for(session_id.as_deref(), cx)
                    });
                }
                self.close(cx);
            }
            Action::CheckUpdates(_) => {
                if let Some(store) = store {
                    store.update(cx, |store, _cx| store.check_provider_versions());
                }
                self.close(cx);
            }
            Action::MergeWorktree(thread) => {
                if let Some(store) = store {
                    store.update(cx, |store, _cx| store.merge_worktree(thread.session_id));
                }
                self.close(cx);
            }
            Action::ExportThread {
                thread,
                cwd,
                format,
            } => {
                self.close(cx);
                if let Some(store) = store {
                    crate::thread_export::prompt_thread_export(
                        store,
                        thread.session_id,
                        cwd,
                        format,
                        window,
                        cx,
                    );
                }
            }
            Action::Pane(action) => {
                self.close(cx);
                crate::shell::select_current_pane(window, cx);
                window.dispatch_action(action.boxed_clone(), cx);
            }
            Action::MoreHits(host) => self.more_hits(&host, cx),
            Action::OpenThread { thread, turn } => {
                if let Some(store) = store {
                    store.update(cx, |store, cx| {
                        if let Some(turn) = turn {
                            store.show_thread_at_turn(thread.session_id, turn, cx);
                        } else {
                            store.show_thread(thread.session_id, cx);
                        }
                    });
                }
                self.close(cx);
            }
        }
    }

    fn on_key(&mut self, ev: &fuju::KeyInput, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let results = self.results(window, cx);
        let total = results.items.len();
        let selected = match ev.key.as_str() {
            "ArrowDown" if total > 0 => (self.selected + 1).min(total - 1),
            "ArrowDown" => self.selected,
            "ArrowUp" => self.selected.saturating_sub(1),
            _ => return,
        };
        cx.stop_propagation();
        self.selected = selected;
        if let Some(row) = results
            .rows
            .iter()
            .position(|row| matches!(row, Row::Item(index) if *index == selected))
        {
            self.list_scroll.reveal(&self.list_state, row, cx);
        }
        cx.changed();
    }
}

impl CommandPalette {
    fn render_row(
        &self,
        row: &Row,
        items: &[Item],
        compact: bool,
        window: &Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let muted = cx.theme().muted_foreground;
        let index = match row {
            Row::Caption(label) => {
                let caption = label.clone();
                return block()
                    .dbg(format!("palette-caption-{caption}"))
                    .pad_x(8.0)
                    .pad_top(4.0)
                    .pad_bottom(4.0)
                    .text_caption(cx)
                    .child(fade_text(label.clone()))
                    .widget();
            }
            Row::Item(index) => *index,
        };
        let item = &items[index];
        let store = item.action.host().and_then(|host| self.store_of(host, cx));
        let is_sel = index == self.selected;
        if self.window_state.read(cx).picking_project() {
            return self.render_picker_row(index, item, store, compact, window, cx);
        }
        let action = item.action.clone();
        let key = match &item.action {
            Action::Pane(action) => {
                crate::widgets::kbd::Kbd::binding_for_action(action.as_ref(), None, cx)
            }
            _ => None,
        };
        let row = crate::material::selectable_row_two_line(
            hstack().id(("palette-row", index)),
            is_sel,
            compact,
            cx,
        );
        block()
            .pad_bottom(4.0)
            .child(
                kids!(
                    row.dbg(match &action {
                        Action::NewThread(DraftTarget {
                            host,
                            project_id: Some(project_id),
                        }) => format!(
                            "palette-new-thread-{}",
                            crate::sidebar::named(self.hosts.len(), host, project_id)
                        ),
                        _ => format!("palette-row-{index}"),
                    })
                    .role(Role::Option)
                    .aria_label(item.label.clone())
                    .aria_selected(is_sel)
                    .when(is_sel, |row| row.aria_active_descendant())
                    .fixed()
                    .fill_width()
                    .pointer(),
                    match (&item.action, &store) {
                        (
                            Action::NewThread(DraftTarget {
                                project_id: Some(project_id),
                                ..
                            }),
                            Some(store),
                        ) => store
                            .read(cx)
                            .project(project_id)
                            .map(|project| {
                                crate::project_icon::artwork(
                                    store.read(cx).image_host(),
                                    project,
                                    16.,
                                )
                                .widget()
                            })
                            .unwrap_or_else(|| {
                                Icon::new(item.icon.clone()).ink(muted).widget()
                            }),
                        _ => Icon::new(item.icon.clone()).ink(muted).widget(),
                    },
                    vstack()
                        .grow_min()
                        .child(
                            block()
                                .text_body(compact, cx)
                                .clip()
                                .child(fade_text(item.label.clone())),
                        )
                        .when_some(item.subtitle.clone(), |this, sub| {
                            this.child(
                                block()
                                    .text_secondary(compact, cx)
                                    .clip()
                                    .child(fade_text(sub)),
                            )
                        })
                )
                .when_some(
                    item.provider.clone().zip(store),
                    |this, ((provider, profile_id), store)| {
                        this.child(
                            hstack()
                                .fixed()
                                .gap(6.0)
                                .items_center()
                                .text_secondary(compact, cx)
                                .when_some(item.updated_at, |this, at| {
                                    let ago = store.read(cx).host_now_secs(cx).saturating_sub(at);
                                    this.child(block().child(fade_text(humanize_ago(ago))))
                                })
                                .child(profile_glyph(
                                    store.read(cx),
                                    provider,
                                    profile_id.as_deref(),
                                )),
                        )
                    },
                )
                .when_some(key, |this, key| {
                    this.child(
                        block()
                            .fixed()
                            .text_secondary(compact, cx)
                            .child(key.appearance(false)),
                    )
                })
                .on_activate(cx.handler(move |this, _, window, cx| {
                    this.activate(action.clone(), window, cx);
                })),
            )
            .widget()
    }
}

impl CommandPalette {
    fn render_picker_row(
        &self,
        index: usize,
        item: &Item,
        store: Option<Model<WorkspaceStore>>,
        compact: bool,
        window: &Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let is_sel = index == self.selected;
        let action = item.action.clone();
        let drop = {
            let theme = cx.theme();
            let typography = &theme.tokens.typography;
            let (name, secondary) = if compact {
                (&typography.md, &typography.sm)
            } else {
                (&typography.sm, &typography.xs)
            };
            let below = |size| {
                crate::typography::baseline_below_centre(
                    "x".into(),
                    theme.font_family.clone(),
                    size,
                    window,
                )
            };
            below(name.size) - below(secondary.size)
        };
        let host = item.host_name.clone().map(|host| {
            block()
                .flex_shrink(1.)
                .clip_min()
                .text_secondary(compact, cx)
                .top(drop)
                .child(fade_text(host))
        });
        let ago = item.updated_at.map(|at| {
            let ago = humanize_ago(crate::time::now_secs(cx).saturating_sub(at));
            block()
                .fixed()
                .text_secondary(compact, cx)
                .top(drop)
                .child(fade_text(ago))
        });
        let aria_label = match &item.host_name {
            Some(host) => format!("{} · {host}", item.label),
            None => item.label.clone(),
        };
        let icon = match (&item.action, &store) {
            (
                Action::NewThread(DraftTarget {
                    project_id: Some(project_id),
                    ..
                }),
                Some(store),
            ) => {
                let store = store.read(cx);
                store
                    .project(project_id)
                    .map(|project| crate::project_icon::artwork(store.image_host(), project, 16.))
            }
            _ => None,
        }
        .unwrap_or_else(|| match item.action {
            Action::NewThread(DraftTarget {
                project_id: None, ..
            }) => Icon::empty()
                .path("icons/message-square.svg")
                .size(16.)
                .fixed()
                .widget(),
            _ => Icon::new(IconName::Folder).widget(),
        });
        let row = crate::material::selectable_row(
            hstack().id(("palette-row", index)),
            is_sel,
            compact,
            cx,
        );
        block()
            .pad_bottom(4.0)
            .child(
                kids!(
                    row.dbg(match &action {
                        Action::NewThread(DraftTarget {
                            host,
                            project_id: Some(project_id),
                        }) => format!(
                            "picker-project-{}",
                            crate::sidebar::named(self.hosts.len(), host, project_id)
                        ),
                        Action::NewThread(DraftTarget {
                            project_id: None, ..
                        }) => "picker-quick".into(),
                        _ => format!("palette-row-{index}"),
                    })
                    .role(Role::Option)
                    .aria_label(aria_label)
                    .aria_selected(is_sel)
                    .when(is_sel, |row| row.aria_active_descendant())
                    .fixed()
                    .fill_width()
                    .gap(8.0)
                    .pointer(),
                    icon,
                    kids!(
                        hstack().grow_min().gap(8.0),
                        block()
                            .flex_shrink(0.)
                            .max_width(crate::scene::fraction(0.7))
                            .clip()
                            .text_body(compact, cx)
                            .when(item.current, |name| { name.font_weight(500) })
                            .child(fade_text(item.label.clone())),
                        ..host
                    ),
                    ..ago,
                    block().fixed().width(16.).when(item.current, |mark| {
                        mark.dbg("picker-current")
                            .child(Icon::new(IconName::Check).size(14.).ink(cx.theme().primary))
                    })
                )
                .on_activate(cx.handler(move |this, _, window, cx| {
                    this.activate(action.clone(), window, cx);
                })),
            )
            .widget()
    }
}

impl Component for CommandPalette {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let (compact, open, focus_query, picker) = {
            let state = self.window_state.read(cx);
            (
                state.compact,
                state.palette_open,
                state.palette_focuses_query(),
                state.picking_project(),
            )
        };
        if !open {
            self.opened = false;
            if self.focus_handle.contains_focused(window, cx) {
                window.blur(cx);
            }
        } else if !self.opened {
            self.open(focus_query, window, cx);
        }
        let presence = self.motion.appear("presence", open, window, cx);
        if !open && presence == 0. {
            if self.window_state.read(cx).palette_leaving() {
                let state = self.window_state.clone();
                window.defer(cx, move |_, cx| {
                    state.update(cx, |state, cx| state.palette_left(cx));
                });
            }
            return crate::empty();
        }
        let exiting = !open;
        let results = self.results(window, cx);
        if std::mem::take(&mut self.select_current)
            && let Some(selected) = results.items.iter().position(|item| item.current)
        {
            self.selected = selected;
            self.list_state.reveal(selected);
        }
        for row in self.arrived.settle(window, cx) {
            let row = row as usize;
            if row < results.rows.len() {
                self.list_state.remeasure_rows(row..row + 1);
            }
        }
        self.list_scroll.step(&self.list_state, window, cx);
        let total = results.items.len();
        if total > 0 && self.selected >= total {
            self.selected = total - 1;
        }
        let muted = cx.theme().muted_foreground;
        let viewport = window.viewport_size();
        let insets = crate::window_seam::content_insets_gliding(
            "palette-seam",
            Some(&self.motion),
            window,
            cx,
        );
        let reserve = if compact {
            crate::window_caption::CAPTION_STRIP_HEIGHT
        } else {
            DESKTOP_TOP_OFFSET + crate::material::section_gap(cx)
        };
        let available = (viewport.height - insets.top - insets.bottom - reserve).max(0.);
        let height = (crate::overlay::DIALOG_LIST_HEIGHT).min(available);
        let pad = if compact { insets.bottom } else { 0. };

        let body = if total == 0 {
            crate::material::empty_row(t!("no_matches"), cx)
                .grow_min_h()
                .widget()
        } else {
            self.list_state.estimate(
                if picker {
                    crate::material::selectable_row_height(compact)
                } else {
                    crate::material::selectable_row_two_line_height(compact)
                } + cx.theme().tokens.spacing.xs,
            );
            crate::scroll::page_viewport(
                "palette-list-bounce",
                &self.list_state,
                kids!(
                    block()
                        .id("palette-list")
                        .role(Role::ListBox)
                        .aria_label(t_if!(picker, "projects_results", "results"))
                        .grow_min_h()
                        .pad_x(if compact {
                            crate::material::COMPACT_PAGE_INSET
                        } else {
                            cx.theme().tokens.spacing.sm
                        })
                        .pad_y(8.0),
                    list(
                        self.list_state.clone(),
                        cx.processor(move |this, ix: usize, window, cx| {
                            let row = this.render_row(
                                &results.rows[ix],
                                &results.items,
                                compact,
                                window,
                                cx,
                            );
                            this.arrived.around(ix as u64, cx).draw(
                                "palette-row",
                                ix as u64,
                                crate::motion::list_rows::Glide::Rest,
                                row,
                                |_, _| crate::empty(),
                                window,
                            )
                        }),
                    )
                    .fill()
                ),
            )
            .widget()
        };

        let width = if compact {
            viewport.width
        } else {
            crate::sizing::fit_viewport(640., viewport.width)
        };
        let glide = self.motion.glide_state("card-size");
        let size = glide.toward(u64::from(compact), fuju::Size::new(width, height + pad), cx);
        let reflow = self
            .motion
            .reflow("card-place", u64::from(compact))
            .in_window();
        glide.painted_at(size, window);
        let surface = vstack().height(size.height).pad_bottom(pad).clip();
        let card = if compact {
            crate::material::sheet_contour(surface.width(size.width), cx)
        } else {
            crate::material::overlay_contour(
                surface
                    .width(size.width)
                    .round(crate::material::radius_overlay(cx)),
                cx,
            )
        }
        .child(kids!(
            crate::material::bar("palette-header", crate::material::Bar::Toolbar, compact, cx)
                .items_center(),
            Icon::new(IconName::Search).ink(muted),
            block().grow().child(
                Input::new(&self.query)
                    .placeholder(t_if!(picker, "projects_placeholder", "placeholder"))
                    .appearance(false),
            )
        ))
        .child(body)
        .child_if(!compact, || {
            kids!(
                crate::material::bar("palette-footer", crate::material::Bar::Section, false, cx)
                    .items_center()
                    .gap_md(cx)
                    .text_secondary(false, cx),
                fade_text(t!("navigate")),
                fade_text(t!("select")),
                fade_text(t!("close"))
            )
            .when(picker, |footer| {
                footer.spacer().child(fade_text(t!("recent_first")))
            })
        });

        let card = card
            .id_dbg("palette-card")
            .intercept_pointer()
            .on_key(cx.handler(Self::on_key))
            .on_press(crate::scene::PointerButton::Primary, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            });
        let palette = cx.owner();
        if compact {
            let close = palette.clone();
            let binding = crate::overlay::bind_sheet(
                "command-palette".into(),
                self.focus_handle.clone(),
                open,
                move |_, cx| close.update(cx, |palette, cx| palette.close(cx)),
                window,
                cx,
            );
            let drag = binding.read(cx);
            let progress = crate::edge_back::settle(
                "palette-edge-offset",
                drag.progress,
                drag.dragging,
                window,
                cx,
            );
            let progress = if open {
                progress
            } else {
                progress.max(1. - presence)
            };
            let close: crate::overlay::SheetClose =
                std::rc::Rc::new(move |_, cx| palette.update(cx, |this, cx| this.close(cx)));
            let sheet = crate::overlay::modal(
                self.focus_handle.clone(),
                open,
                (open).then(|| close.clone()),
                close,
                block()
                    .fill_abs()
                    .background(crate::material::scrim(1. - progress, cx)),
                block()
                    .absolute()
                    .left(0.)
                    .bottom(-crate::edge_back::BackProgress::offset(
                        progress,
                        height + pad,
                    ))
                    .child(reflow.part("card", card)),
            );
            return reflow.render(sheet);
        }
        let card = card
            .top(crate::motion::lift(presence))
            .opacity(presence)
            .child_if(exiting, || {
                block()
                    .fill_abs()
                    .on_wheel(|_, _, cx| cx.stop_propagation())
            });
        let close: crate::overlay::SheetClose =
            std::rc::Rc::new(move |_, cx| palette.update(cx, |this, cx| this.close(cx)));
        let dialog = crate::overlay::modal(
            self.focus_handle.clone(),
            !exiting,
            (!exiting).then(|| close.clone()),
            close,
            block()
                .fill_abs()
                .background(crate::material::scrim(presence, cx))
                .on_wheel(|_, _, cx| cx.stop_propagation()),
            reflow.part("card", card),
        )
        .vertical()
        .items_center()
        .justify_start()
        .pad_top(insets.top + DESKTOP_TOP_OFFSET);
        reflow.render(dialog)
    }
}

impl Focusable for CommandPalette {
    fn focus_handle(&self, _: &crate::session::ClientUi) -> Focus {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_frames::Driver;

    struct PaletteHarness {
        palette: Model<CommandPalette>,
        window_state: Model<WindowState>,
    }

    impl PaletteHarness {
        fn new(store: Model<WorkspaceStore>, window: &mut Surface, cx: &mut ModelCx<Self>) -> Self {
            let window_state = cx.model(|cx| {
                let mut state = WindowState::default();
                state.enter_workspace(cx);
                state
            });
            Self {
                palette: cx.model(|cx| {
                    let mut palette = CommandPalette::new(window_state.clone(), window, cx);
                    palette.set_stores(vec![store], cx);
                    palette
                }),
                window_state,
            }
        }
    }

    impl Component for PaletteHarness {
        fn view(&mut self, _: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
            let open = self.window_state.read(cx).palette_mounted();
            block()
                .fill()
                .when(open, |root| root.child(self.palette.clone()))
        }
    }

    use crate::test_frames::draw;

    fn dispatch_palette_key(palette: &Model<CommandPalette>, cx: &mut Driver, key: &'static str) {
        let event = fuju::KeyInput::press(crate::scene::key_name(key), Default::default());
        cx.update(|window, cx| {
            palette.update(cx, |palette, cx| {
                palette.on_key(&event, window, cx);
            });
        });
    }

    #[test]
    fn the_picker_lists_quick_thread_before_recent_projects_and_starts_the_chosen_one() {
        let cx = &mut crate::test_frames::Driver::new();
        use tcode_protocol::{EventEnvelope, HostMessage, IndexSnapshot, ServerEvent, Topic};
        let (store, requests, incoming, _link, _pump) =
            crate::test_client::scripted_store(crate::store::WorkspaceAttachment::Local, cx);
        let project = |id: &str, quick: bool| {
            let mut project = tcode_core::project::Project::from_root(format!("/{id}").into());
            project.id = id.into();
            project.name = id.into();
            project.quick_chat = quick;
            project
        };
        let thread = |id: &str, project: &str, at: u64| {
            let mut meta =
                crate::store::tests::thread(std::path::Path::new("/"), id, project, None);
            meta.updated_at = at;
            meta
        };
        let index = |event| {
            tcode_protocol::encode_line(&HostMessage::Event(EventEnvelope {
                request_id: None,
                topic: Topic::Index,
                event,
            }))
            .unwrap()
        };
        incoming
            .try_send(index(ServerEvent::IndexSnapshot(IndexSnapshot {
                summary: Default::default(),
                sessions: vec![
                    thread("a", "alpha", 100),
                    thread("g", "gamma", 200),
                    thread("q", "scratch", 50),
                ],
                projects: vec![
                    project("alpha", false),
                    project("beta", false),
                    project("gamma", false),
                    project("scratch", true),
                ],
            })))
            .unwrap();
        let palette_store = store.clone();
        let (harness, cx) =
            cx.mount(move |window, cx| PaletteHarness::new(palette_store.clone(), window, cx));
        let cx: &mut Driver = cx;
        cx.flush();
        while requests.try_recv().is_ok() {}
        let (palette, window_state) = cx.update(|_, cx| {
            let harness = harness.read(cx);
            (harness.palette.clone(), harness.window_state.clone())
        });
        window_state.update(cx, |state, cx| {
            state.open_project_picker(
                Some(crate::store::DraftTarget {
                    host: HostKey::Local,
                    project_id: Some("alpha".into()),
                }),
                cx,
            )
        });
        draw(cx);

        cx.update(|window, cx| {
            palette.update(cx, |palette, cx| {
                let results = palette.results(window, cx);
                let listed: Vec<_> = results
                    .items
                    .iter()
                    .map(|item| (item.label.as_str(), item.current))
                    .collect();
                assert_eq!(
                    listed,
                    [
                        (crate::tr!("sidebar.quick_chat").as_ref(), false),
                        ("gamma", false),
                        ("alpha", true),
                        ("beta", false),
                    ]
                );
                assert!(
                    results.rows.iter().all(|row| matches!(row, Row::Item(_))),
                    "the picker's list is not grouped"
                );
                assert_eq!(palette.selected, 2, "it opens on where it was opened from");
            });
        });

        dispatch_palette_key(&palette, cx, "up");
        cx.update(|window, cx| {
            palette.update(cx, |palette, cx| palette.activate_selected(window, cx))
        });
        cx.flush();
        let started = std::iter::from_fn(|| requests.try_recv().ok())
            .filter_map(|line| tcode_protocol::decode_client_line(&line).ok())
            .find_map(|request| match request.payload {
                tcode_protocol::ClientPayload::Command(tcode_protocol::Command::StartDraft {
                    project_id,
                    ..
                }) => Some(project_id),
                _ => None,
            });
        assert_eq!(started.as_deref(), Some("gamma"));
        assert!(!window_state.read_with(cx, |state, _| state.palette_open));
    }

    #[test]
    fn switching_language_relocalizes_the_query_placeholder() {
        let cx = &mut crate::test_frames::Driver::new();
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        crate::settings::apply_locale(Some(crate::LANGUAGE_SIMPLIFIED_CHINESE));
        let (store, _outgoing, _incoming, _link, _pump) =
            crate::test_client::scripted_store(crate::store::WorkspaceAttachment::Local, cx);
        let (harness, cx) = cx.mount(move |window, cx| PaletteHarness::new(store, window, cx));
        let (palette, window_state) = harness.read_with(cx, |harness, _| {
            (harness.palette.clone(), harness.window_state.clone())
        });
        window_state.update(cx, |state, cx| {
            state.palette_open = true;
            cx.changed();
        });
        crate::settings::assert_follows_language_switch(cx, "palette.placeholder", |cx| {
            palette.read_with(cx, |palette, cx| {
                let query = palette.query.read(cx);
                query.hint().to_string()
            })
        });
    }
}
