use crate::ui_prelude::*;
mod compact;
mod events;
mod hosts;
mod moves;
mod navigation;
mod pane_layout;
mod wide;

use crate::motion::Instant;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use crate::overlay::Notification;
use crate::widgets::tabs::{TabBar, TabItem};
use crate::window_state::{NavigationPanel, NavigationSnapshot};
use gpui::{
    AnyView, AnyWindowHandle, ClipboardItem, Div, EntityId, Focusable as _, Global, HitboxBehavior,
    MouseButton, MouseDownEvent, Subscription, Task, TouchPhase, WeakEntity, actions, canvas,
};
use gpui_base::{
    NavMotion, NavOperation, NavStack, NavStackState, ResizableState, h_resizable,
    motion::PresencePhase, motion::Transition, resizable_panel,
};
use tcode_client::host::ClientHost;
use tcode_core::ui::RightTab;
use tcode_protocol::{
    RuntimeEffect, RuntimeError, RuntimeNotice, RuntimeNotification as RuntimeEvent,
    RuntimeOperationId, RuntimeToast,
};

use crate::attachment::{Attachment, LocalTransport, same_target};
use crate::chat::ChatView;
use crate::device::DevicePreferences;
use crate::palette::CommandPalette;
use crate::panes::{
    CloseOtherPanes, ClosePane, FocusPane, MoveThreadToPane, OpenInNewPane, PaneLayout, Side,
    SplitDown, SplitRight, SwapPane, ThreadPanel, ZoomPane,
};
use crate::preview_panel::PreviewPanel;
use crate::remote::{AttachmentTarget, HostRequest, RemotePanel};
use crate::runtime_event::{
    RuntimeEventSeverity, RuntimeToastAction, RuntimeToastDisposition, present_runtime_event,
    present_runtime_toast,
};
use crate::settings_page::SettingsPage;
use crate::sidebar::{QuickChat, SessionsSidebar, StartDraftForProject};
use crate::store::{HostKey, ShowThread, StoreChange, ThreadKey, TopicKind, WorkspaceStore};
use crate::toast::{RuntimeToastNotification, ToastAction, ToastId, ToastKind};
use crate::window_caption;
use crate::window_state::{Destination, OpenPanel, Route, WindowState};
use gpui_base::dock::{DockArea, DockEvent, DockLayout, DockPlacement, InsertTarget, PanelId};

actions!(tcode, [Quit, TogglePalette]);

struct WindowDragState {
    should_move: bool,
}

impl Render for WindowDragState {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

const WINDOW_DRAGGABLE: bool = cfg!(not(any(
    target_os = "ios",
    target_os = "android",
    target_family = "wasm"
)));

pub(crate) fn open_thread(
    store: &Entity<WorkspaceStore>,
    thread_id: String,
    window: &mut Window,
    cx: &mut App,
) {
    crate::address::open_thread(
        &tcode_core::mention::MentionRef::thread(thread_id),
        Some(store),
        window,
        cx,
    );
}

pub(crate) fn window_drag_area<E: gpui::InteractiveElement>(
    id: impl Into<ElementId>,
    el: E,
    window: &mut Window,
    cx: &mut App,
) -> E {
    if !WINDOW_DRAGGABLE {
        return el;
    }
    let state = window.use_keyed_state(id, cx, |_, _| WindowDragState { should_move: false });
    el.on_mouse_down_out(window.listener_for(&state, |state, _, _, _| {
        state.should_move = false;
    }))
    .on_mouse_down(
        MouseButton::Left,
        window.listener_for(&state, |state, event: &MouseDownEvent, window, _| {
            window.prevent_default();
            if event.click_count >= 2 {
                state.should_move = false;
                window.titlebar_double_click();
            } else {
                state.should_move = true;
            }
        }),
    )
    .on_mouse_up(
        MouseButton::Left,
        window.listener_for(&state, |state, _, _, _| {
            state.should_move = false;
        }),
    )
    .on_mouse_move(window.listener_for(&state, |state, _, window, _| {
        if state.should_move {
            state.should_move = false;
            window.start_window_move();
        }
    }))
}

struct DestinationView {
    shell: WeakEntity<AppShell>,
    destination: Destination,
}

impl Render for DestinationView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let destination = self.destination;
        let page = cx.entity_id();
        self.shell
            .upgrade()
            .map(|shell| {
                shell.update(cx, |shell, cx| match destination {
                    Destination::Hosts => shell.render_hosts_page(window, cx),
                    Destination::Pair => shell.render_pair_page(window, cx),
                    Destination::Threads => shell.render_threads_page(window, cx),
                    Destination::Thread => shell.render_thread_page(page, window, cx),
                    Destination::Panel => shell.render_panel_page(window, cx),
                    Destination::PullRequest => shell.render_pull_request_page(window, cx),
                    Destination::Terminal => shell.render_terminal_page(window, cx),
                    Destination::Usage => shell.render_usage_page(window, cx),
                    Destination::Settings => {
                        shell.render_settings_page(Destination::Settings, window, cx)
                    }
                    Destination::SettingsSection
                    | Destination::SettingsThreadRules
                    | Destination::SettingsSourceControlHost
                    | Destination::SettingsHarness => {
                        shell.render_settings_page(destination, window, cx)
                    }
                    Destination::ArrangeThreads => shell.render_arrange_page(window, cx),
                })
            })
            .unwrap_or_else(crate::empty)
    }
}

struct Column {
    thread_panes: Entity<DockArea>,
    glides: crate::panes::Glides,
    window_seen: Option<(gpui::Size<Pixels>, (bool, bool))>,
    zoom: crate::panes::Zoom,
    layout_swap: crate::panes::LayoutSwap,
    thread_body: crate::motion::Scene<ThreadBody>,
    thread_body_shown: Option<ThreadBody>,
    leads: Vec<ThreadPage>,
    leaving: Vec<ThreadPage>,
    split_handle_held: crate::panes::HandleHeld,
    drop_landing: Rc<Cell<Option<gpui::Bounds<Pixels>>>>,
    held_split: Option<gpui_base::dock::NodeId>,
    current_pane: Entity<ThreadPanel>,
    handed: HashMap<gpui::EntityId, HandedToChat>,
    split: Entity<ResizableState>,
    panel_glide: crate::motion::resize_glide::ResizeGlide,
    sidebar_width: Rc<Cell<Pixels>>,
    sidebar_overlay_visible: bool,
    sidebar_focus: gpui::FocusHandle,
    sidebar_pointer_in_window: bool,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, PartialEq)]
struct HandedToChat {
    edges: crate::chat::WindowEdges,
    recedes: bool,
    close: Option<crate::motion::Shown<gpui::WeakEntity<ThreadPanel>>>,
    controls: Option<PaneControls>,
    host: Option<SharedString>,
}

struct Link {
    target: AttachmentTarget,
    store: Entity<WorkspaceStore>,
    open: Option<Attachment>,
    preview: Entity<PreviewPanel>,
    settings_page: Entity<SettingsPage>,
    stamped: bool,
    connected: bool,
    attention: crate::attention::ApprovalAttention,
    cut_off: crate::cut_off::CutOffPrompt,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Link {
    fn key(&self) -> HostKey {
        self.target.key()
    }

    fn link(&self) -> Option<tcode_client::HostLink> {
        self.open.as_ref().map(Attachment::link)
    }

    fn close(&mut self, cx: &mut App) {
        crate::cut_off::withdraw(&self.key(), cx);
        if let Some(open) = self.open.take() {
            open.close(cx).close();
        }
        self._subscriptions.clear();
        self._tasks.clear();
    }
}

impl Column {
    fn panes(&self, cx: &App) -> Vec<Entity<ThreadPanel>> {
        self.all_panes(cx)
            .into_iter()
            .filter(|pane| !pane.read(cx).is_closing())
            .collect()
    }

    fn all_panes(&self, cx: &App) -> Vec<Entity<ThreadPanel>> {
        let area = self.thread_panes.read(cx);
        area.layout(DockPlacement::Center)
            .map(|tree| {
                tree.panels()
                    .filter_map(|panel| area.panel(panel)?.view().downcast::<ThreadPanel>().ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn closed_panes(&self, cx: &App) -> Vec<Entity<ThreadPanel>> {
        let Some(tree) = self.thread_panes.read(cx).layout(DockPlacement::Center) else {
            return Vec::new();
        };
        self.all_panes(cx)
            .into_iter()
            .filter(|pane| {
                pane.read(cx).is_closing()
                    && tree
                        .find_panel_node(PanelId::from(pane.entity_id()))
                        .and_then(|group| crate::panes::parent_split(tree.root(), group))
                        .is_none_or(|split| !self.glides.gliding(split))
            })
            .collect()
    }

    fn final_layout(&self, cx: &App) -> Option<gpui_base::dock::PaneTree> {
        let mut tree = self
            .thread_panes
            .read(cx)
            .layout(DockPlacement::Center)?
            .clone();
        for pane in self.all_panes(cx) {
            if pane.read(cx).is_closing() {
                tree.remove_panel(PanelId::from(pane.entity_id()));
            }
        }
        Some(tree)
    }

    fn page(&self) -> &Entity<ThreadPanel> {
        &self.current_pane
    }

    fn chat(&self, cx: &App) -> Entity<ChatView> {
        self.page().read(cx).chat()
    }

    fn thread_page(&self, page: EntityId) -> Option<&ThreadPage> {
        self.leads
            .iter()
            .chain(&self.leaving)
            .find(|kept| kept.page == page)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ThreadBody {
    Skeleton,
    Chat,
}

#[derive(Clone)]
struct ThreadPage {
    page: EntityId,
    chat: Entity<ChatView>,
    frame: Entity<crate::chat::ChatFrame>,
    thread: ThreadKey,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PaneControls {
    pub(crate) split_right: bool,
    pub(crate) split_down: bool,
    pub(crate) close: bool,
    pub(crate) close_others: bool,
    pub(crate) zoom: bool,
    pub(crate) zoomed: bool,
    pub(crate) neighbours: [bool; 4],
    pub(crate) moves: bool,
}

impl PaneControls {
    pub(crate) fn sides(self) -> impl Iterator<Item = Side> {
        Side::ALL
            .into_iter()
            .zip(self.neighbours)
            .filter_map(|(side, beside)| beside.then_some(side))
    }
}

pub(crate) fn pane_controls(window: &Window, cx: &App) -> Option<PaneControls> {
    let shell = current_shell(cx)?;
    let shell = shell.read(cx);
    shell.pane_controls(&shell.acting_pane()?, window, cx)
}

pub(crate) fn select_current_pane(window: &mut Window, cx: &mut App) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    let shell = shell.read(cx);
    if shell.compact(cx) {
        return;
    }
    let Some(handle) = shell
        .column
        .as_ref()
        .map(|column| column.current_pane.focus_handle(cx))
    else {
        return;
    };
    if !handle.contains_focused(window, cx) {
        window.focus(&handle, cx);
    }
}

pub(crate) fn return_keyboard(window: &mut Window, cx: &mut App) {
    if let Some(shell) = current_shell(cx) {
        shell.update(cx, |shell, cx| shell.return_keyboard(window, cx));
    }
}

#[derive(Clone, Copy)]
pub(crate) enum PaneCommand {
    Split(gpui_base::Placement),
    Close,
    CloseOthers,
    Zoom,
    Swap(Side),
    Move(Side),
}

pub(crate) fn pane_command(pane: Entity<ThreadPanel>, command: PaneCommand, cx: &mut App) {
    let Some((window, shell)) = current_window_shell(cx) else {
        return;
    };
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.run_on_pane(pane, command, window, cx));
        });
    });
}

pub(crate) fn drop_on_pane_of(
    chat: &Entity<ChatView>,
    item: &gpui_base::dock::AnyDrag,
    window: &mut Window,
    cx: &mut App,
) {
    let group = current_shell(cx).and_then(|shell| {
        let panes = shell.read(cx).column.as_ref()?.panes(cx);
        let pane = panes.iter().find(|pane| pane.read(cx).chat() == *chat)?;
        pane.read(cx).group()
    });
    if let Some(group) = group {
        let context = group.read(cx).context(cx);
        let placement = context
            .drop_indicator()
            .and_then(|indicator| indicator.placement());
        context.drop_item(item.clone(), placement, window, cx);
    }
}

pub(crate) fn focus_pane_composer(window: &mut Window, cx: &mut App) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    let shell = shell.read(cx);
    if shell.compact(cx) {
        return;
    }
    let Some(chat) = shell.column.as_ref().and_then(|column| {
        let pane = column
            .panes(cx)
            .into_iter()
            .find(|pane| pane.focus_handle(cx).contains_focused(window, cx))?;
        let pane = pane.read(cx);
        pane.session_id().is_some().then(|| pane.chat())
    }) else {
        return;
    };
    chat.update(cx, |chat, cx| chat.focus_composer(window, cx));
}

pub(crate) fn pane_layouts(window: &Window, cx: &App) -> Vec<PaneLayout> {
    let Some(shell) = current_shell(cx) else {
        return Vec::new();
    };
    let shell = shell.read(cx);
    PaneLayout::ALL
        .into_iter()
        .filter(|layout| shell.plan_layout(*layout, window, cx).is_some())
        .collect()
}

pub(crate) fn shown_in_pane(thread: &ThreadKey, cx: &App) -> bool {
    current_shell(cx).is_some_and(|shell| {
        let shell = shell.read(cx);
        !shell.compact(cx) && shell.pane_showing(thread, cx).is_some()
    })
}

pub(crate) fn current_thread(cx: &App) -> Option<ThreadKey> {
    current_shell(cx)?.read(cx).page_thread(cx)
}

pub(crate) fn current_store(cx: &App) -> Option<Entity<WorkspaceStore>> {
    current_shell(cx)?.read(cx).store(cx)
}

pub(crate) fn store_of_host(host: &HostKey, cx: &App) -> Option<Entity<WorkspaceStore>> {
    Some(current_shell(cx)?.read(cx).link_of(host)?.store.clone())
}

pub(crate) fn open_stores(cx: &App) -> Vec<Entity<WorkspaceStore>> {
    machine_directory(cx).map_or_else(Vec::new, |directory| directory.read(cx).stores())
}

pub(crate) fn machine_directory(cx: &App) -> Option<Entity<crate::machines::Directory>> {
    cx.try_global::<ShellBackTarget>()?.machines.upgrade()
}

pub(crate) fn several_hosts(cx: &App) -> bool {
    current_shell(cx).is_some_and(|shell| shell.read(cx).shown_links(cx).len() > 1)
}

pub(crate) fn choose_settings_host(host: HostKey, cx: &mut App) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    let shell = shell.read(cx);
    let (Some(from), Some(to)) = (
        shell
            .settings_link(cx)
            .map(|link| link.settings_page.clone()),
        shell.link_of(&host).map(|link| link.settings_page.clone()),
    ) else {
        return;
    };
    let window_state = shell.window_state.clone();
    SettingsPage::carry_section(&from, &to, cx);
    window_state.update(cx, |state, cx| {
        state.settings_host = Some(host);
        cx.notify();
    });
}

pub(crate) fn open_settings_section(section: &str, cx: &mut App) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    let window_state = shell.read(cx).window_state.clone();
    window_state.update(cx, |state, cx| {
        state.pending_settings_section = Some(section.into());
        state.open_settings(cx);
    });
}

pub(crate) fn take_requested_group(cx: &mut App) -> Option<String> {
    let window_state = current_shell(cx)?.read(cx).window_state.clone();
    window_state.read(cx).pending_settings_group.as_ref()?;
    window_state.update(cx, |state, _| state.pending_settings_group.take())
}

pub(crate) fn open_add_machine(cx: &mut App) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    let window_state = shell.read(cx).window_state.clone();
    window_state.update(cx, |state, cx| state.go(Destination::Pair, cx));
}

pub(crate) fn settings_offer_update(cx: &App) -> bool {
    current_shell(cx).is_some_and(|shell| shell.read(cx).offers_update(cx))
}

pub(crate) fn pane_shows(thread: &ThreadKey, cx: &App) -> bool {
    current_shell(cx).is_some_and(|shell| shell.read(cx).pane_showing(thread, cx).is_some())
}

pub(crate) fn side_host_for(lead: &ThreadKey, cx: &App) -> Option<Entity<ChatView>> {
    let shell = current_shell(cx)?;
    let shell = shell.read(cx);
    if shell.compact(cx) {
        return None;
    }
    let column = shell.column.as_ref()?;
    let chats: Vec<_> = column
        .panes(cx)
        .into_iter()
        .filter(|pane| pane.read(cx).host(cx) == lead.host)
        .map(|pane| pane.read(cx).chat())
        .collect();
    let lead = lead.session_id.as_str();
    let showing = |shown: fn(&ChatView) -> Option<&str>| {
        chats
            .iter()
            .find(|chat| shown(chat.read(cx)) == Some(lead))
            .cloned()
    };
    showing(ChatView::session_id).or_else(|| showing(ChatView::side_session_id))
}

pub(crate) fn open_agent_page(
    store: &Entity<WorkspaceStore>,
    session_id: String,
    window: &mut Window,
    cx: &mut App,
) {
    let thread = store.read(cx).thread_key(&session_id);
    let opened = current_shell(cx).is_some_and(|shell| {
        shell.update(cx, |shell, cx| shell.open_over_lead(thread, window, cx))
    });
    if !opened {
        store.update(cx, |store, cx| store.show_thread(session_id, cx));
    }
}

fn drawn_beside(panes: &[Entity<ThreadPanel>], thread: &ThreadKey, cx: &App) -> bool {
    panes.iter().any(|pane| shows_beside(pane, thread, cx))
}

fn shows_beside(pane: &Entity<ThreadPanel>, thread: &ThreadKey, cx: &App) -> bool {
    let pane = pane.read(cx);
    pane.host(cx) == thread.host
        && pane.chat().read(cx).side_session_id() == Some(thread.session_id.as_str())
}

#[derive(Clone)]
enum Slot {
    Pane(Entity<ThreadPanel>),
    Thread(ThreadKey),
    Waiting,
}

fn refused(store: &Entity<WorkspaceStore>, cx: &App) -> bool {
    matches!(
        store.read(cx).connection_state(),
        tcode_client::ConnectionState::Offline { reason } if reason.is_terminal()
    )
}

#[derive(Default)]
pub struct ShellSetup {
    pub local: Option<LocalTransport>,
    pub local_failure: Option<String>,
    pub initial: Option<AttachmentTarget>,
    pub initial_pairing_error: Option<String>,
    pub local_settings: Option<tcode_core::settings::Settings>,
    pub restore_navigation: bool,
    pub reopen: Option<ShellPlace>,
}

pub struct ShellPlace {
    target: Option<AttachmentTarget>,
    navigation: NavigationSnapshot,
}

struct NavigationPersistence {
    scheduled: Option<NavigationSnapshot>,
    task: Option<Task<()>>,
}

struct PendingNavigationRestore {
    thread: ThreadKey,
    panel: NavigationPanel,
    panel_open: bool,
    withheld: bool,
}

pub struct AppShell {
    window_state: Entity<WindowState>,
    setup: ShellSetup,
    client: Rc<dyn ClientHost>,
    links: Vec<Link>,
    column: Option<Column>,
    known_local_group: Option<String>,
    machines: Entity<crate::machines::Directory>,
    sidebar: Entity<SessionsSidebar>,
    palette: Entity<CommandPalette>,
    hosts: Entity<RemotePanel>,
    nav: Entity<NavStackState>,
    back_swipe: Option<BackSwipe>,
    page_back: Option<PageBack>,
    mounted: Vec<Destination>,
    pages_changing: Rc<Cell<bool>>,
    panel_shows_terminal: bool,
    navigation: Option<NavigationPersistence>,
    pending_navigation_restore: Option<PendingNavigationRestore>,
    pending_moved: Vec<moves::PendingMoved>,
    pending_drafts: Vec<moves::PendingDraft>,
    operation_toasts: HashMap<(HostKey, RuntimeOperationId), ToastId>,
    next_toast_id: ToastId,
    palette_was_open: bool,
    window_title: String,
    scene_key: u64,
    attachments: crate::motion::Scene<u64>,
    departed: Vec<Departed>,
    departing: Option<Departing>,
    layout_flipped: bool,
    layout_reflow: Option<crate::motion::reflow::Reflow>,
    _saved_hosts: Option<Task<()>>,
    _dropped_files: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

struct Departed {
    key: u64,
    column: Option<Column>,
    links: Vec<Link>,
    sidebar: Entity<SessionsSidebar>,
    destination: Destination,
}

struct Departing {
    destination: Destination,
    hosts_withheld: bool,
}

struct BackSwipe {
    origin: gpui::Point<Pixels>,
    progress: crate::edge_back::BackProgress,
    sheet: Option<Entity<crate::overlay::SheetBack>>,
    last_moved_at: Instant,
    finished: bool,
}

struct PageBack {
    previous: AnyView,
    current: AnyView,
    progress: f32,
    target: Option<f32>,
}

const CHAT_MIN_WIDTH: f32 = crate::chat::HEADER_COMPACT_MIN_WIDTH;
pub(crate) const PANE_MIN_WIDTH: f32 =
    crate::chat::HEADER_OVERFLOW_MIN_WIDTH + crate::chat::PANE_CLOSE_WIDTH;
pub(crate) const SIDEBAR_WIDTH: f32 = 255.;
pub(crate) const SIDEBAR_MIN_WIDTH: f32 = 220.;
pub const DEFAULT_WINDOW_WIDTH: f32 = 1200.;
const SIDEBAR_HOVER_EDGE: f32 = 12.;
impl AppShell {
    pub(super) fn bind_shell_actions<E: InteractiveElement>(el: E, cx: &Context<Self>) -> E {
        on_actions!(
            el.on_action(cx.listener(Self::on_toggle_palette))
                .on_action(cx.listener(Self::on_open_source_control))
                .key_context("TcodeShell"),
            cx =>
                Self::on_thread_undo,
                Self::on_open_thread_anchor,
                Self::on_open_machine_thread_anchor,
                Self::on_start_draft_for_project,
                Self::on_quick_chat
        )
    }

    pub fn new(
        window_state: Entity<WindowState>,
        mut setup: ShellSetup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let device = DevicePreferences::entity(cx);
        let preferences_failures = cx.subscribe_in(
            &device,
            window,
            |_, _, failure: &crate::device::PreferencesFailure, window, cx| {
                let message = match failure {
                    crate::device::PreferencesFailure::Unreadable(error) => {
                        tr!("errors.file_unreadable", error = error)
                    }
                    crate::device::PreferencesFailure::Unsaved(error) => {
                        tr!("errors.device_preferences_unsaved", error = error)
                    }
                };
                window.notify_error(message.into_owned(), cx);
            },
        );
        let client = cx.global::<crate::remote::ClientAttachment>().host();
        DevicePreferences::install(client.clone(), cx);
        for error in [client.load_hosts().err(), client.local_machine_id().err()]
            .into_iter()
            .flatten()
        {
            let message = tr_s!("errors.file_unreadable", error = error);
            cx.defer_in(window, move |_, window, cx| {
                window.notify_error(message, cx);
            });
        }
        if let Some(settings) = &setup.local_settings
            && DevicePreferences::adopt(settings, cx)
        {
            crate::settings::apply_locale(DevicePreferences::language(cx).as_deref());
        }
        if let Some(mode) = DevicePreferences::appearance(cx) {
            crate::theme::apply_theme(mode, window, cx);
        }
        let mut restored = match setup.reopen.take() {
            Some(place) => {
                setup.initial = place.target;
                Some(place.navigation)
            }
            None => setup
                .restore_navigation
                .then(|| {
                    DevicePreferences::navigation(cx).and_then(NavigationSnapshot::from_preferences)
                })
                .flatten(),
        };
        if let Some(thread) = restored
            .as_ref()
            .and_then(|snapshot| snapshot.thread.as_ref())
        {
            match &thread.host {
                HostKey::Local => {
                    if setup.local.is_some() {
                        setup.initial = Some(AttachmentTarget::Local);
                    }
                }
                HostKey::Remote(host_id) => {
                    if let Some(saved) = client
                        .load_hosts()
                        .ok()
                        .and_then(|hosts| hosts.into_iter().find(|saved| saved.host_id == *host_id))
                    {
                        setup.initial = Some(AttachmentTarget::Remote(Box::new(saved)));
                    }
                }
            }
        }
        if let Some(host) = client.load_hosts().ok().and_then(|hosts| {
            hosts.into_iter().find(|host| {
                client.outbox_storage(&host.host_id).is_some_and(|storage| {
                    storage.load().map_or(true, |entries| !entries.is_empty())
                })
            })
        }) {
            setup.initial = Some(AttachmentTarget::Remote(Box::new(host)));
            restored = None;
        }
        let compact = crate::window_seam::window_is_compact(window, cx);
        window_state.update(cx, |state, cx| {
            state.set_compact(compact, cx);
        });
        let subscriptions = vec![
            preferences_failures,
            cx.observe_in(&window_state, window, |this, _, window, cx| {
                if this.mounted != this.window_state.read(cx).history() {
                    this.blur_navigation(window, cx);
                }
                this.open_requested_settings_section(cx);
                this.sync_nav(NavMotion::Animated, cx);
                this.schedule_navigation_save(cx);
                cx.notify();
            }),
            cx.subscribe(&window_state, |this, _, event: &OpenPanel, cx| {
                this.show_panel(event.0.id(), cx);
                if this.window_state.read(cx).compact {
                    this.go(Destination::Panel, cx);
                }
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                this.sync_layout(window, cx);
            }),
        ];
        let hosts = cx.new(|cx| {
            let mut panel = RemotePanel::new(window_state.clone(), window, cx);
            panel.set_pairing_error(setup.initial_pairing_error.clone());
            panel
        });
        let sidebar = cx.new(|cx| SessionsSidebar::new(Vec::new(), window_state.clone(), cx));
        let palette = cx.new(|cx| CommandPalette::new(window_state.clone(), window, cx));
        let known_local_group = client
            .local_machine_groups()
            .unwrap_or_default()
            .into_iter()
            .next()
            .map(|group| group.id);
        let machines = cx.new(|_| crate::machines::Directory::read(client.as_ref()));
        let mut shell = Self {
            window_state,
            client,
            links: Vec::new(),
            column: None,
            known_local_group,
            machines,
            sidebar,
            palette,
            hosts,
            nav: cx.new(|_| NavStackState::new()),
            back_swipe: None,
            page_back: None,
            pages_changing: Rc::default(),
            mounted: Vec::new(),
            panel_shows_terminal: false,
            navigation: setup.restore_navigation.then_some(NavigationPersistence {
                scheduled: None,
                task: None,
            }),
            pending_navigation_restore: None,
            pending_moved: Vec::new(),
            pending_drafts: Vec::new(),
            operation_toasts: HashMap::new(),
            next_toast_id: 1,
            palette_was_open: false,
            window_title: String::new(),
            scene_key: 0,
            attachments: Default::default(),
            departed: Vec::new(),
            departing: None,
            layout_flipped: false,
            layout_reflow: None,
            _saved_hosts: None,
            _dropped_files: None,
            _subscriptions: subscriptions,
            setup,
        };
        let local_started = match shell.setup.local_failure.take() {
            Some(reason) => {
                shell
                    .hosts
                    .update(cx, |hosts, cx| hosts.set_local_failure(Some(reason), cx));
                if shell.setup.initial == Some(AttachmentTarget::Local) {
                    shell.setup.initial = None;
                }
                false
            }
            None => true,
        };
        let initial = shell.setup.initial.take();
        shell.open_workspace(initial, local_started, window, cx);
        use crate::ContextSpawnExt as _;
        shell._saved_hosts = shell.client.saved_hosts_changes().map(|changes| {
            cx.spawn_in_recv(window, changes, |shell, (), window, cx| {
                shell.on_saved_hosts_changed(window, cx);
            })
        });
        shell._dropped_files = shell.client.dropped_files().map(|drops| {
            cx.spawn_in_recv(window, drops, |shell, dropped, window, cx| {
                shell.on_dropped_files(dropped, window, cx);
            })
        });
        if let Some(mut snapshot) = restored {
            let pane = shell.column.as_ref().and_then(|column| {
                let thread = snapshot.thread.as_ref()?;
                shell
                    .link_of(&thread.host)
                    .map(|_| column.current_pane.clone())
            });
            if pane.is_none() {
                snapshot.without_thread();
            }
            shell
                .window_state
                .update(cx, |state, cx| state.restore(&snapshot, cx));
            shell.panel_shows_terminal = snapshot.panel == NavigationPanel::Terminal;
            if let Some(pane) = pane
                && let Some(thread) = snapshot.thread
            {
                shell.bind_pane(&pane, &thread, window, cx);
                shell.return_keyboard(window, cx);
                shell.pending_navigation_restore = Some(PendingNavigationRestore {
                    thread,
                    panel: snapshot.panel,
                    panel_open: snapshot.history.contains(&Destination::Panel),
                    withheld: false,
                });
            }
        }
        shell.schedule_navigation_save(cx);
        shell
    }

    pub fn window_state(&self) -> Entity<WindowState> {
        self.window_state.clone()
    }

    pub fn store(&self, cx: &App) -> Option<Entity<WorkspaceStore>> {
        Some(self.current_link(cx)?.store.clone())
    }

    pub fn local_store(&self) -> Option<Entity<WorkspaceStore>> {
        Some(self.link_of(&HostKey::Local)?.store.clone())
    }

    pub fn link(&self, cx: &App) -> Option<tcode_client::HostLink> {
        self.current_link(cx)?.link()
    }

    pub fn current_place(&self, cx: &App) -> ShellPlace {
        ShellPlace {
            target: self.current_link(cx).map(|link| link.target.clone()),
            navigation: self.navigation_snapshot(cx),
        }
    }

    fn link_of(&self, host: &HostKey) -> Option<&Link> {
        self.links.iter().find(|link| link.key() == *host)
    }

    fn shown_links(&self, cx: &App) -> Vec<&Link> {
        let machines = self.machines.read(cx);
        let invisible = |link: &Link| match link.key() {
            HostKey::Local => false,
            HostKey::Remote(id) => machines.invisible(&id, cx),
        };
        let withheld = self.links.iter().any(invisible)
            && matches!(
                self.active_scope(cx),
                tcode_client::host::WorkspaceScope::Group { .. }
            );
        self.links
            .iter()
            .filter(|link| !withheld || !invisible(link))
            .collect()
    }

    fn link_of_mut(&mut self, host: &HostKey) -> Option<&mut Link> {
        self.links.iter_mut().find(|link| link.key() == *host)
    }

    fn current_link(&self, cx: &App) -> Option<&Link> {
        self.link_of(&self.column.as_ref()?.current_pane.read(cx).host(cx))
    }

    fn offers_update(&self, cx: &App) -> bool {
        self.current_link(cx).is_some_and(|link| {
            crate::settings_page::about::update_offered(link.store.read(cx), cx)
        })
    }

    fn usage_page(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(current) = self.current_link(cx) else {
            return empty();
        };
        let page = window.use_keyed_state("usage-page", cx, |_, cx| {
            crate::usage_page::UsagePage::new(current.store.clone(), self.window_state.clone(), cx)
        });
        let hosts = self
            .shown_links(cx)
            .into_iter()
            .map(|link| link.store.clone())
            .collect();
        page.update(cx, |page, cx| page.set_hosts(hosts, cx));
        page.into_any_element()
    }

    fn settings_link(&self, cx: &App) -> Option<&Link> {
        self.window_state
            .read(cx)
            .settings_host
            .as_ref()
            .and_then(|host| {
                self.shown_links(cx)
                    .into_iter()
                    .find(|link| link.key() == *host)
            })
            .or_else(|| self.current_link(cx))
    }
}

struct ShellBackTarget {
    window: AnyWindowHandle,
    shell: WeakEntity<AppShell>,
    machines: WeakEntity<crate::machines::Directory>,
}

impl Global for ShellBackTarget {}

pub(crate) fn set_back_target(window: AnyWindowHandle, shell: &Entity<AppShell>, cx: &mut App) {
    let machines = shell.read(cx).machines.downgrade();
    cx.set_global(ShellBackTarget {
        window,
        shell: shell.downgrade(),
        machines,
    });
}

fn current_shell(cx: &App) -> Option<Entity<AppShell>> {
    cx.try_global::<ShellBackTarget>()?.shell.upgrade()
}

pub(crate) fn current_window_shell(cx: &App) -> Option<(AnyWindowHandle, Entity<AppShell>)> {
    let target = cx.try_global::<ShellBackTarget>()?;
    Some((target.window, target.shell.upgrade()?))
}

impl AppShell {
    pub(crate) fn capture_chat(&self, cx: &App) -> Option<Entity<ChatView>> {
        let column = self.column.as_ref()?;
        let store = column.page().read(cx).store().read(cx);
        let state = self.window_state.read(cx);
        let on_screen = if state.compact {
            state.destination() == Destination::Thread
        } else {
            let session_id = self.page_thread(cx).map(|thread| thread.session_id);
            state.route() == Route::Chat
                && !store
                    .panel_state_for(session_id.as_deref())
                    .right_panel_open
        };
        (on_screen
            && !state.palette_mounted()
            && self.pending_navigation_restore.is_none()
            && !gpui_base::GlobalState::is_in_deferred_context(cx))
        .then(|| column.chat(cx))
    }
}

pub(crate) fn navigate_thread(action: &crate::shortcut::NavigateThread, cx: &mut App) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    let current = current_thread(cx);
    shell.update(cx, |shell, cx| {
        let sidebar = shell.sidebar.clone();
        if sidebar.update(cx, |sidebar, cx| {
            sidebar.navigate_thread(action, current.as_ref(), cx)
        }) {
            shell.window_state.update(cx, |state, cx| {
                state.close_palette(cx);
                state.go(Destination::Thread, cx);
            });
        }
    });
}

pub(crate) fn init_pane_actions(cx: &mut App) {
    fn act(
        cx: &mut App,
        command: impl FnOnce(&mut AppShell, &mut Window, &mut Context<AppShell>) + 'static,
    ) {
        let Some((window, shell)) = current_window_shell(cx) else {
            return;
        };
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                shell.update(cx, |shell, cx| command(shell, window, cx));
            });
        });
    }
    fn act_on_pane(cx: &mut App, command: PaneCommand) {
        act(cx, move |shell, window, cx| {
            if let Some(pane) = shell.acting_pane() {
                shell.run_on_pane(pane, command, window, cx);
            }
        });
    }
    cx.on_action(|_: &SplitRight, cx| {
        act_on_pane(cx, PaneCommand::Split(gpui_base::Placement::Right))
    });
    cx.on_action(|_: &SplitDown, cx| {
        act_on_pane(cx, PaneCommand::Split(gpui_base::Placement::Bottom))
    });
    cx.on_action(|action: &OpenInNewPane, cx| {
        let thread = action.0.clone();
        act(cx, move |shell, window, cx| {
            if let Some(from) = shell.acting_pane() {
                shell.open_in_new_pane(thread, &from, &[gpui_base::Placement::Right], window, cx);
            }
        })
    });
    cx.on_action(|layout: &PaneLayout, cx| {
        let layout = *layout;
        act(cx, move |shell, window, cx| {
            shell.apply_layout(layout, window, cx)
        })
    });
    cx.on_action(|_: &ClosePane, cx| act_on_pane(cx, PaneCommand::Close));
    cx.on_action(|_: &CloseOtherPanes, cx| act_on_pane(cx, PaneCommand::CloseOthers));
    cx.on_action(|_: &ZoomPane, cx| act_on_pane(cx, PaneCommand::Zoom));
    cx.on_action(|swap: &SwapPane, cx| act_on_pane(cx, PaneCommand::Swap(swap.0)));
    cx.on_action(|to: &MoveThreadToPane, cx| act_on_pane(cx, PaneCommand::Move(to.0)));
    cx.on_action(|direction: &FocusPane, cx| {
        let direction = *direction;
        act(cx, move |shell, window, cx| {
            shell.focus_pane(direction, window, cx)
        })
    });
}

pub(crate) fn undo_thread_action(action: &crate::sidebar::ThreadUndo, cx: &mut App) {
    let Some((window, shell)) = current_window_shell(cx) else {
        return;
    };
    let action = action.clone();
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            shell.update(cx, |shell, cx| shell.on_thread_undo(&action, window, cx));
        });
    });
}

pub(crate) fn request_host(request: HostRequest, window: &mut Window, cx: &mut App) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    window.defer(cx, move |window, cx| {
        shell.update(cx, |shell, cx| match request {
            HostRequest::Open(target) => shell.open_host(target, window, cx),
            HostRequest::OpenGroup(group_id) => shell.open_group(group_id, None, window, cx),
            HostRequest::Paired(host) => shell.open_paired(*host, window, cx),
            HostRequest::Leave(host) => shell.leave_host(&host, window, cx),
            HostRequest::Move { host, earlier } => shell.move_host(&host, earlier, cx),
            HostRequest::Scope(_) | HostRequest::Machine(_) | HostRequest::Hide { .. } => {}
        });
    });
}

pub fn handle_back(cx: &mut App) -> bool {
    let Some(target) = cx.try_global::<ShellBackTarget>() else {
        return false;
    };
    let (window, shell) = (target.window, target.shell.clone());
    window
        .update(cx, |_, window, cx| {
            shell
                .update(cx, |shell, cx| shell.back(window, cx))
                .unwrap_or(false)
        })
        .unwrap_or(false)
}

pub fn can_swipe_back(cx: &mut App) -> bool {
    let Some((window, shell)) = current_window_shell(cx) else {
        return false;
    };
    window
        .update(cx, |_, window, cx| {
            crate::overlay::active_sheet(window, cx).is_some() || {
                let shell = shell.read(cx);
                !crate::overlay::dialog_open(window, cx)
                    && shell.compact(cx)
                    && !shell.window_state.read(cx).palette_mounted()
                    && !gpui_base::GlobalState::is_in_deferred_context(cx)
                    && shell.nav.read(cx).depth() > 1
            }
        })
        .unwrap_or(false)
}

pub fn update_edge_back(phase: TouchPhase, travel: f32, velocity: f32, cx: &mut App) {
    let Some((window, shell)) = current_window_shell(cx) else {
        return;
    };
    let _ = window.update(cx, |_, window, cx| {
        shell.update(cx, |shell, cx| {
            if phase == TouchPhase::Started {
                shell.begin_edge_back(
                    gpui::point(px(0.), px(0.)),
                    window.viewport_size().width,
                    window,
                    cx,
                );
            }
            if let Some(swipe) = &mut shell.back_swipe {
                swipe.progress.travel = px(travel);
                swipe.progress.velocity = velocity;
            }
            shell.move_edge_back(phase, window, cx);
        });
    });
}

impl Render for AppShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_layout(window, cx);
        self.glide_panes(window, cx);
        self.swap_layout(window, cx);
        self.zoom_panes(window, cx);
        self.sync_panes(window, cx);
        if let Some(link) = self.current_link(cx) {
            let session_id = self.page_thread(cx).map(|thread| thread.session_id);
            let title = link
                .store
                .read(cx)
                .shell_window_title_for(session_id.as_deref(), cx);
            if title != self.window_title {
                window.set_window_title(&title);
                self.window_title = title;
            }
        }
        let (palette_open, focus_query, palette_leaving) = {
            let state = self.window_state.read(cx);
            (
                state.palette_mounted(),
                state.palette_focuses_query(),
                state.palette_leaving(),
            )
        };
        if palette_leaving && self.palette.focus_handle(cx).contains_focused(window, cx) {
            cx.defer_in(window, |this, window, cx| {
                this.return_keyboard(window, cx);
            });
        }
        if palette_open && !self.palette_was_open && self.current_link(cx).is_some() {
            self.palette
                .update(cx, |p, cx| p.open(focus_query, window, cx));
        }
        self.palette_was_open = palette_open;
        let reflow = crate::motion::reflow("shell-layout", window, cx)
            .reflowed(std::mem::take(&mut self.layout_flipped));
        self.layout_reflow = Some(reflow.clone());
        let body = if self.compact(cx) {
            self.departed.clear();
            self.attachments = Default::default();
            self.render_compact(window, cx)
        } else {
            self.render_wide(window, cx)
        };
        let body = reflow.render(body);
        let body = if crate::window_seam::is_mobile(cx) && !cfg!(target_os = "ios") {
            self.swipe_back_stack(body, cx).into_any_element()
        } else {
            body
        };
        let dismissal = self
            .current_link(cx)
            .map(|_| self.palette.read(cx).outside_dismissal.clone());
        kids!(div()
            .size_full()
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                if crate::window_seam::is_mobile(cx) && !window.default_prevented() {
                    window.blur(cx);
                }
            })
            .font_family(cx.theme().font_family.clone()), crate::scroll::gesture_recorder(), if !cfg!(any(target_os = "ios", target_os = "android")) => crate::scroll::MiddleAutoscroll, ..dismissal.map(|dismissal| dismissal.release_listener().into_any_element()), body, ..self.links
                    .iter()
                    .filter_map(|link| link.preview.read(cx).native_fade(cx)))
    }
}

#[cfg(test)]
pub(crate) mod tests;
