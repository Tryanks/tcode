use crate::ui_prelude::*;
use gpui::{EventEmitter, WindowBackgroundAppearance};
use serde::{Deserialize, Serialize};

use crate::device::DevicePreferences;
use crate::store::{DraftTarget, HostKey, ThreadKey};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Destination {
    Hosts,
    Pair,
    Threads,
    Thread,
    Panel,
    PullRequest,
    Terminal,
    Usage,
    Settings,
    SettingsSection,
    SettingsThreadRules,
    SettingsSourceControlHost,
    SettingsHarness,
    SettingsCollaboration,
    ArrangeThreads,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct NavigationSnapshot {
    pub history: Vec<Destination>,
    pub thread: Option<ThreadKey>,
    pub panel: NavigationPanel,
}

#[derive(Deserialize)]
struct SavedNavigation {
    history: Vec<Destination>,
    #[serde(default)]
    thread: Option<ThreadKey>,
    #[serde(default)]
    host_id: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    panel: NavigationPanel,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NavigationPanel {
    Terminal,
    #[default]
    Diff,
    Plan,
    Agents,
    PullRequests,
    Preview,
}

impl NavigationPanel {
    pub fn id(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Diff => "diff",
            Self::Plan => "plan",
            Self::Agents => "agents",
            Self::PullRequests => "pr",
            Self::Preview => "preview",
        }
    }
}

impl NavigationSnapshot {
    pub fn from_preferences(value: serde_json::Value) -> Option<Self> {
        let saved: SavedNavigation = serde_json::from_value(value).ok()?;
        let thread = saved.thread.or_else(|| {
            Some(ThreadKey {
                host: saved.host_id.map_or(HostKey::Local, HostKey::Remote),
                session_id: saved.session_id?,
            })
        });
        let mut snapshot = Self {
            history: saved.history,
            thread,
            panel: saved.panel,
        };
        snapshot.history.retain(|destination| {
            !matches!(
                destination,
                Destination::Usage
                    | Destination::Settings
                    | Destination::SettingsSection
                    | Destination::SettingsThreadRules
                    | Destination::SettingsSourceControlHost
                    | Destination::SettingsHarness
                    | Destination::SettingsCollaboration
                    | Destination::ArrangeThreads
                    | Destination::Pair
                    | Destination::PullRequest
                    | Destination::Terminal
            )
        });
        if snapshot.history.first() == Some(&Destination::Hosts) {
            snapshot.history.remove(0);
        }
        if snapshot.history.first() != Some(&Destination::Threads) {
            snapshot.history.insert(0, Destination::Threads);
        }
        snapshot.history.dedup();
        if snapshot.thread.is_none() {
            snapshot.without_thread();
        }
        Some(snapshot)
    }

    pub fn without_thread(&mut self) {
        self.thread = None;
        if let Some(index) = self.history.iter().position(|destination| {
            matches!(
                destination,
                Destination::Thread
                    | Destination::Panel
                    | Destination::PullRequest
                    | Destination::Terminal
            )
        }) {
            self.history.truncate(index);
        }
    }
}

impl Destination {
    pub fn route(self) -> Route {
        match self {
            Self::Hosts | Self::Pair => Route::Hosts,
            Self::Usage => Route::Usage,
            Self::Settings
            | Self::SettingsSection
            | Self::SettingsThreadRules
            | Self::SettingsSourceControlHost
            | Self::SettingsHarness
            | Self::SettingsCollaboration => Route::Settings,
            Self::Threads
            | Self::Thread
            | Self::Panel
            | Self::PullRequest
            | Self::Terminal
            | Self::ArrangeThreads => Route::Chat,
        }
    }

    pub fn back_label(self) -> SharedString {
        tr_s!(match self {
            Self::Hosts | Self::Pair => "hosts.title",
            Self::Threads | Self::ArrangeThreads => "mobile.threads",
            Self::Thread => "mobile.thread",
            Self::Panel => "chat.panels",
            Self::PullRequest => "pull_requests.title",
            Self::Terminal => "terminal.title",
            Self::Usage => "usage.title",
            Self::Settings
            | Self::SettingsSection
            | Self::SettingsThreadRules
            | Self::SettingsSourceControlHost
            | Self::SettingsHarness
            | Self::SettingsCollaboration => "settings.title",
        })
        .into()
    }
}

pub(crate) enum PaletteMode {
    Commands,
    Projects(Option<DraftTarget>),
}

pub struct WindowState {
    pub compact: bool,
    pub(crate) glass_available: bool,
    history: Vec<Destination>,
    pub(crate) page_dialog: Option<crate::overlay::PageDialog<Route>>,
    pub palette_open: bool,
    palette_leaving: bool,
    pub(crate) palette_mode: PaletteMode,
    pub quit_prompt_open: bool,
    pub pending_settings_section: Option<String>,
    pub pending_settings_group: Option<String>,
    pub(crate) pending_collaboration: Option<crate::collaboration_settings::PlanTarget>,
    pub settings_host: Option<HostKey>,
    pub(crate) pending_usage: Option<UsageRequest>,
}

pub(crate) struct UsageRequest {
    pub(crate) host: HostKey,
    pub(crate) limits: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            compact: false,
            glass_available: false,
            history: vec![Destination::Threads],
            page_dialog: None,
            palette_open: false,
            palette_leaving: false,
            palette_mode: PaletteMode::Commands,
            quit_prompt_open: false,
            pending_settings_section: None,
            pending_settings_group: None,
            pending_collaboration: None,
            settings_host: None,
            pending_usage: None,
        }
    }
}

impl WindowState {
    pub(crate) fn for_window(
        background: WindowBackgroundAppearance,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        if background == WindowBackgroundAppearance::Opaque {
            return Self::default();
        }
        let mut enabled = true;
        let device = DevicePreferences::entity(cx);
        window
            .observe(&device, cx, move |_, window, cx| {
                let next = DevicePreferences::glass_effect(cx);
                if next != enabled {
                    enabled = next;
                    window.set_background_appearance(if enabled {
                        background
                    } else {
                        WindowBackgroundAppearance::Opaque
                    });
                    window.refresh();
                }
            })
            .detach();
        Self {
            glass_available: true,
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub fn with_compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    pub fn set_compact(&mut self, compact: bool, cx: &mut Context<Self>) -> bool {
        if self.compact == compact {
            return false;
        }
        self.page_dialog = None;
        self.compact = compact;
        cx.notify();
        true
    }

    pub fn history(&self) -> &[Destination] {
        &self.history
    }

    pub(crate) fn restore(&mut self, snapshot: &NavigationSnapshot, cx: &mut Context<Self>) {
        self.history.clone_from(&snapshot.history);
        cx.notify();
    }

    pub(crate) fn drop_thread_pages(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.history.iter().position(|destination| {
            matches!(
                destination,
                Destination::Thread
                    | Destination::Panel
                    | Destination::PullRequest
                    | Destination::Terminal
            )
        }) {
            self.history.truncate(index);
            cx.notify();
        }
    }

    pub fn destination(&self) -> Destination {
        *self.history.last().expect("the history is never empty")
    }

    pub fn parent(&self) -> Option<Destination> {
        (self.history.len() > 1).then(|| self.history[self.history.len() - 2])
    }

    pub fn route(&self) -> Route {
        self.destination().route()
    }

    pub fn go(&mut self, destination: Destination, cx: &mut Context<Self>) {
        if self.destination() == destination {
            return;
        }
        self.history.push(destination);
        cx.notify();
    }

    pub(crate) fn stack_thread(&mut self, cx: &mut Context<Self>) {
        if let Some(at) = self.thread_page_at() {
            self.history.truncate(at + 1);
            self.history.push(Destination::Thread);
            cx.notify();
        }
    }

    pub(crate) fn unstack_threads(&mut self, count: usize, cx: &mut Context<Self>) {
        for _ in 0..count {
            if let Some(at) = self.thread_page_at() {
                self.history.remove(at);
                cx.notify();
            }
        }
    }

    fn thread_page_at(&self) -> Option<usize> {
        self.history
            .iter()
            .rposition(|destination| *destination == Destination::Thread)
    }

    pub fn close_pair(&mut self, cx: &mut Context<Self>) {
        if self.destination() != Destination::Pair {
            return;
        }
        self.history.pop();
        if self.destination() != Destination::Hosts {
            self.history.push(Destination::Hosts);
        }
        cx.notify();
    }

    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.history.len() < 2 {
            return false;
        }
        if self.compact {
            self.history.pop();
            cx.notify();
            return true;
        }
        let route = self.route();
        if route == Route::Chat {
            return false;
        }
        while self.history.len() > 1 && self.route() == route {
            self.history.pop();
        }
        cx.notify();
        true
    }

    pub fn enter_workspace(&mut self, cx: &mut Context<Self>) {
        self.history = vec![Destination::Threads];
        cx.notify();
    }

    pub fn leave_workspace(&mut self, cx: &mut Context<Self>) {
        self.page_dialog = None;
        self.history.retain(|destination| {
            matches!(
                destination,
                Destination::Threads | Destination::Hosts | Destination::Pair
            )
        });
        self.history.dedup();
        cx.notify();
    }

    pub fn leave_hosts(&mut self, cx: &mut Context<Self>) {
        if self.route() != Route::Hosts {
            return;
        }
        while self.history.len() > 1 && self.route() == Route::Hosts {
            self.history.pop();
        }
        cx.notify();
    }

    pub fn leave_route_for_chat(&mut self, cx: &mut Context<Self>) {
        if self.compact || self.route() != Route::Hosts {
            return;
        }
        while self.history.len() > 1 && self.route() == Route::Hosts {
            self.history.pop();
        }
        if self.route() != Route::Chat {
            return;
        }
        if self.history.len() == 1 {
            self.history.push(Destination::Thread);
        } else {
            *self.history.last_mut().expect("the history is never empty") = Destination::Thread;
        }
        cx.notify();
    }

    pub fn open_usage(&mut self, cx: &mut Context<Self>) {
        self.palette_open = false;
        self.palette_leaving = false;
        self.go(Destination::Usage, cx);
    }

    pub(crate) fn open_usage_on(&mut self, host: HostKey, cx: &mut Context<Self>) {
        self.pending_usage = Some(UsageRequest {
            host,
            limits: false,
        });
        self.open_usage(cx);
    }

    pub(crate) fn open_limits_on(&mut self, host: HostKey, cx: &mut Context<Self>) {
        self.pending_usage = Some(UsageRequest { host, limits: true });
        self.open_usage(cx);
    }

    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_host = None;
        self.palette_open = false;
        self.palette_leaving = false;
        self.go(Destination::Settings, cx);
    }

    pub fn open_settings_on(&mut self, host: HostKey, cx: &mut Context<Self>) {
        self.open_settings(cx);
        self.settings_host = Some(host);
    }

    pub fn close_settings(&mut self, cx: &mut Context<Self>) {
        while self.history.len() > 1 && self.route() == Route::Settings {
            self.history.pop();
        }
        cx.notify();
    }

    pub fn open_palette(&mut self, cx: &mut Context<Self>) {
        self.show_palette(PaletteMode::Commands, cx);
    }

    pub(crate) fn open_project_picker(
        &mut self,
        current: Option<DraftTarget>,
        cx: &mut Context<Self>,
    ) {
        self.show_palette(PaletteMode::Projects(current), cx);
    }

    pub(crate) fn picking_project(&self) -> bool {
        matches!(self.palette_mode, PaletteMode::Projects(_))
    }

    pub(crate) fn palette_focuses_query(&self) -> bool {
        !self.compact || !self.picking_project()
    }

    fn show_palette(&mut self, mode: PaletteMode, cx: &mut Context<Self>) {
        self.palette_mode = mode;
        self.palette_open = true;
        self.palette_leaving = false;
        cx.notify();
    }

    pub fn palette_mounted(&self) -> bool {
        self.palette_open || (self.palette_leaving && (self.compact || self.route() == Route::Chat))
    }

    pub(crate) fn palette_leaving(&self) -> bool {
        self.palette_leaving
    }

    pub fn close_palette(&mut self, cx: &mut Context<Self>) {
        if !self.palette_open {
            return;
        }
        self.palette_open = false;
        self.palette_leaving = true;
        cx.notify();
    }

    pub(crate) fn palette_left(&mut self, cx: &mut Context<Self>) {
        if self.palette_leaving {
            self.palette_leaving = false;
            cx.notify();
        }
    }

    pub fn toggle_palette(&mut self, cx: &mut Context<Self>) {
        if self.palette_open {
            self.close_palette(cx);
        } else {
            self.open_palette(cx);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Route {
    Usage,
    #[default]
    Chat,
    Hosts,
    Settings,
}

#[derive(Clone, Copy)]
pub(crate) struct OpenPanel(pub NavigationPanel);
impl EventEmitter<OpenPanel> for WindowState {}
