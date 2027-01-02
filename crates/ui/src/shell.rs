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
use crate::scene::{Block, Focusable as _, Pointer, PointerButton};
use crate::session::{ModelId, Subscription, Task, WeakModel};
use crate::widgets::tabs::{TabBar, TabItem};
use crate::window_state::{NavigationPanel, NavigationSnapshot};
use fuju::Touch;

use crate::motion::Curve;
use crate::widgets::split::{Pane, Split, SplitState};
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
use crate::panes::dock::{PanelId, ThreadPanes};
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

crate::actions!(tcode @copy => pub struct Quit; pub struct TogglePalette;);

struct WindowDragState {
    should_move: bool,
}

impl Component for WindowDragState {
    fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
        block()
    }
}

const WINDOW_DRAGGABLE: bool = cfg!(not(any(target_os = "ios", target_os = "android")));

pub(crate) fn open_thread(
    store: &Model<WorkspaceStore>,
    thread_id: String,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    crate::address::open_thread(
        &tcode_core::mention::MentionRef::thread(thread_id),
        Some(store),
        window,
        cx,
    );
}

pub(crate) fn window_drag_area<E: crate::scene::Interactive>(
    id: impl Into<ViewKey>,
    el: E,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> E {
    if !WINDOW_DRAGGABLE || cx.is_browser() {
        return el;
    }
    let state = window.local(id, cx, |_, _| WindowDragState { should_move: false });
    el.on_press_outside(window.listener_for(&state, |state, _, _, _| {
        state.should_move = false;
    }))
    .on_press(
        PointerButton::Primary,
        window.listener_for(&state, |state, event: &Pointer, window, cx| {
            window.prevent_default();
            if event.clicks >= 2 {
                state.should_move = false;
                cx.window_action(crate::session::WindowAction::Zoom);
            } else {
                state.should_move = true;
            }
        }),
    )
    .on_release_pointer(
        PointerButton::Primary,
        window.listener_for(&state, |state, _, _, _| {
            state.should_move = false;
        }),
    )
    .on_move_pointer(window.listener_for(&state, |state, _, _, cx| {
        if state.should_move {
            state.should_move = false;
            cx.window_action(crate::session::WindowAction::Move);
        }
    }))
}

struct DestinationView {
    shell: WeakModel<AppShell>,
    destination: Destination,
}

impl Component for DestinationView {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let destination = self.destination;
        let page = cx.owner_id();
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
                    | Destination::SettingsHarness
                    | Destination::SettingsCollaboration => {
                        shell.render_settings_page(destination, window, cx)
                    }
                    Destination::ArrangeThreads => shell.render_arrange_page(window, cx),
                })
            })
            .unwrap_or_else(crate::empty)
    }
}

struct Column {
    thread_panes: Model<ThreadPanes>,
    glides: crate::panes::Glides,
    window_seen: Option<(fuju::Size, (bool, bool))>,
    zoom: crate::panes::Zoom,
    layout_swap: crate::panes::LayoutSwap,
    thread_body: crate::motion::Scene<ThreadBody>,
    thread_body_shown: Option<ThreadBody>,
    leads: Vec<ThreadPage>,
    leaving: Vec<ThreadPage>,
    split_handle_held: crate::panes::HandleHeld,
    drop_landing: Rc<Cell<Option<fuju::Rect>>>,
    held_split: Option<crate::panes::dock::NodeId>,
    current_pane: Model<ThreadPanel>,
    handed: HashMap<crate::session::ModelId, HandedToChat>,
    split: Model<SplitState>,
    panel_glide: crate::motion::resize_glide::ResizeGlide,
    sidebar_width: Rc<Cell<f32>>,
    sidebar_overlay_visible: bool,
    sidebar_focus: crate::session::Focus,
    sidebar_pointer_in_window: bool,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, PartialEq)]
struct HandedToChat {
    edges: crate::chat::WindowEdges,
    recedes: bool,
    close: Option<crate::motion::Shown<crate::session::WeakModel<ThreadPanel>>>,
    controls: Option<PaneControls>,
    host: Option<SmolStr>,
}

struct Link {
    target: AttachmentTarget,
    store: Model<WorkspaceStore>,
    open: Option<Attachment>,
    preview: Model<PreviewPanel>,
    settings_page: Model<SettingsPage>,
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

    fn close(&mut self, cx: &mut ClientUi) {
        crate::cut_off::withdraw(&self.key(), cx);
        if let Some(open) = self.open.take() {
            open.close(cx).close();
        }
        self._subscriptions.clear();
        self._tasks.clear();
    }
}

impl Column {
    fn panes(&self, cx: &ClientUi) -> Vec<Model<ThreadPanel>> {
        self.all_panes(cx)
            .into_iter()
            .filter(|pane| !pane.read(cx).is_closing())
            .collect()
    }

    fn all_panes(&self, cx: &ClientUi) -> Vec<Model<ThreadPanel>> {
        self.thread_panes.read(cx).panels()
    }

    fn closed_panes(&self, cx: &ClientUi) -> Vec<Model<ThreadPanel>> {
        let tree = self.thread_panes.read(cx).tree();
        self.all_panes(cx)
            .into_iter()
            .filter(|pane| {
                pane.read(cx).is_closing()
                    && tree
                        .find_panel_node(PanelId::from(pane.id()))
                        .and_then(|group| crate::panes::parent_split(tree.root(), group))
                        .is_none_or(|split| !self.glides.gliding(split))
            })
            .collect()
    }

    fn final_layout(&self, cx: &ClientUi) -> Option<crate::panes::dock::PaneTree> {
        let mut tree = self.thread_panes.read(cx).tree().clone();
        for pane in self.all_panes(cx) {
            if pane.read(cx).is_closing() {
                tree.remove_panel(PanelId::from(pane.id()));
            }
        }
        Some(tree)
    }

    fn page(&self) -> &Model<ThreadPanel> {
        &self.current_pane
    }

    fn chat(&self, cx: &ClientUi) -> Model<ChatView> {
        self.page().read(cx).chat()
    }

    fn thread_page(&self, page: ModelId) -> Option<&ThreadPage> {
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
    page: ModelId,
    chat: Model<ChatView>,
    frame: Model<crate::chat::ChatFrame>,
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

pub(crate) fn pane_controls(window: &Surface, cx: &ClientUi) -> Option<PaneControls> {
    let shell = current_shell(cx)?;
    let shell = shell.read(cx);
    shell.pane_controls(&shell.acting_pane()?, window, cx)
}

pub(crate) fn select_current_pane(window: &mut Surface, cx: &mut ClientUi) {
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

pub(crate) fn return_keyboard(window: &mut Surface, cx: &mut ClientUi) {
    if let Some(shell) = current_shell(cx) {
        shell.update(cx, |shell, cx| shell.return_keyboard(window, cx));
    }
}

#[derive(Clone, Copy)]
pub(crate) enum PaneCommand {
    Split(crate::overlay::Placement),
    Close,
    CloseOthers,
    Zoom,
    Swap(Side),
    Move(Side),
}

pub(crate) fn pane_command(pane: Model<ThreadPanel>, command: PaneCommand, cx: &mut ClientUi) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    cx.queue(move |window, cx| {
        shell.update(cx, |shell, cx| shell.run_on_pane(pane, command, window, cx));
    });
}

pub(crate) fn drop_on_pane_of(
    chat: &Model<ChatView>,
    thread: &ThreadKey,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    shell.update(cx, |shell, cx| {
        let Some(column) = shell.column.as_ref() else {
            return;
        };
        let Some(pane) = column
            .panes(cx)
            .into_iter()
            .find(|pane| pane.read(cx).chat() == *chat)
        else {
            return;
        };
        let (side, _) =
            crate::panes::dock::landing(pane.read(cx).bounds(), window.mouse_position());
        shell.drop_thread(thread.clone(), pane, side, window, cx);
    });
}

pub(crate) fn focus_pane_composer(window: &mut Surface, cx: &mut ClientUi) {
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

pub(crate) fn pane_layouts(window: &Surface, cx: &ClientUi) -> Vec<PaneLayout> {
    let Some(shell) = current_shell(cx) else {
        return Vec::new();
    };
    let shell = shell.read(cx);
    PaneLayout::ALL
        .into_iter()
        .filter(|layout| shell.plan_layout(*layout, window, cx).is_some())
        .collect()
}

pub(crate) fn shown_in_pane(thread: &ThreadKey, cx: &ClientUi) -> bool {
    current_shell(cx).is_some_and(|shell| {
        let shell = shell.read(cx);
        !shell.compact(cx) && shell.pane_showing(thread, cx).is_some()
    })
}

pub(crate) fn current_thread(cx: &ClientUi) -> Option<ThreadKey> {
    current_shell(cx)?.read(cx).page_thread(cx)
}

pub(crate) fn current_store(cx: &ClientUi) -> Option<Model<WorkspaceStore>> {
    current_shell(cx)?.read(cx).store(cx)
}

pub(crate) fn store_of_host(host: &HostKey, cx: &ClientUi) -> Option<Model<WorkspaceStore>> {
    Some(current_shell(cx)?.read(cx).link_of(host)?.store.clone())
}

pub(crate) fn open_stores(cx: &ClientUi) -> Vec<Model<WorkspaceStore>> {
    machine_directory(cx).map_or_else(Vec::new, |directory| directory.read(cx).stores())
}

pub(crate) fn machine_directory(cx: &ClientUi) -> Option<Model<crate::machines::Directory>> {
    cx.try_global::<ShellBackTarget>()?.machines.upgrade()
}

pub(crate) fn several_hosts(cx: &ClientUi) -> bool {
    current_shell(cx).is_some_and(|shell| shell.read(cx).links.len() > 1)
}

pub(crate) fn choose_settings_host(host: HostKey, cx: &mut ClientUi) {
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
        cx.changed();
    });
}

pub(crate) fn open_settings_section(section: &str, cx: &mut ClientUi) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    let window_state = shell.read(cx).window_state.clone();
    window_state.update(cx, |state, cx| {
        state.pending_settings_section = Some(section.into());
        state.open_settings(cx);
    });
}

pub(crate) fn take_requested_group(cx: &mut ClientUi) -> Option<String> {
    let window_state = current_shell(cx)?.read(cx).window_state.clone();
    window_state.read(cx).pending_settings_group.as_ref()?;
    window_state.update(cx, |state, _| state.pending_settings_group.take())
}

pub(crate) fn open_add_machine(cx: &mut ClientUi) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    let window_state = shell.read(cx).window_state.clone();
    window_state.update(cx, |state, cx| state.go(Destination::Pair, cx));
}

pub(crate) fn open_collaboration(
    host: HostKey,
    target: crate::collaboration_settings::PlanTarget,
    cx: &mut ClientUi,
) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    let window_state = shell.read(cx).window_state.clone();
    window_state.update(cx, |state, cx| {
        state.pending_settings_section = Some("collaboration".into());
        state.pending_collaboration = Some(target);
        state.open_settings_on(host, cx);
    });
}

pub(crate) fn open_limits(host: HostKey, cx: &mut ClientUi) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    let window_state = shell.read(cx).window_state.clone();
    window_state.update(cx, |state, cx| state.open_limits_on(host, cx));
}

pub(crate) fn settings_offer_update(cx: &ClientUi) -> bool {
    current_shell(cx).is_some_and(|shell| shell.read(cx).offers_update(cx))
}

pub(crate) fn pane_shows(thread: &ThreadKey, cx: &ClientUi) -> bool {
    current_shell(cx).is_some_and(|shell| shell.read(cx).pane_showing(thread, cx).is_some())
}

pub(crate) fn side_host_for(lead: &ThreadKey, cx: &ClientUi) -> Option<Model<ChatView>> {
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
    store: &Model<WorkspaceStore>,
    session_id: String,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let thread = store.read(cx).thread_key(&session_id);
    let opened = current_shell(cx).is_some_and(|shell| {
        shell.update(cx, |shell, cx| shell.open_over_lead(thread, window, cx))
    });
    if !opened {
        store.update(cx, |store, cx| store.show_thread(session_id, cx));
    }
}

fn drawn_beside(panes: &[Model<ThreadPanel>], thread: &ThreadKey, cx: &ClientUi) -> bool {
    panes.iter().any(|pane| shows_beside(pane, thread, cx))
}

fn shows_beside(pane: &Model<ThreadPanel>, thread: &ThreadKey, cx: &ClientUi) -> bool {
    let pane = pane.read(cx);
    pane.host(cx) == thread.host
        && pane.chat().read(cx).side_session_id() == Some(thread.session_id.as_str())
}

#[derive(Clone)]
enum Slot {
    Pane(Model<ThreadPanel>),
    Thread(ThreadKey),
    Waiting,
}

fn refused(store: &Model<WorkspaceStore>, cx: &ClientUi) -> bool {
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
    pub navigation: Option<NavigationStore>,
    pub reopen: Option<ShellPlace>,
}

pub struct ShellPlace {
    host: Option<HostKey>,
    navigation: NavigationSnapshot,
}

#[derive(Clone)]
pub enum NavigationStore {
    Device,
    Window {
        saved: Option<serde_json::Value>,
        save: Rc<dyn Fn(serde_json::Value)>,
    },
}

impl NavigationStore {
    fn load(&mut self, cx: &ClientUi) -> Option<NavigationSnapshot> {
        let value = match self {
            Self::Device => DevicePreferences::navigation(cx),
            Self::Window { saved, .. } => saved.take(),
        };
        value.and_then(NavigationSnapshot::from_preferences)
    }

    fn save(&self, snapshot: NavigationSnapshot, cx: &mut ClientUi) {
        if let Ok(value) = serde_json::to_value(snapshot) {
            match self {
                Self::Device => DevicePreferences::save_navigation(value, cx),
                Self::Window { save, .. } => save(value),
            }
        }
    }
}

struct NavigationPersistence {
    store: NavigationStore,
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
    window_state: Model<WindowState>,
    setup: ShellSetup,
    client: Rc<dyn ClientHost>,
    links: Vec<Link>,
    column: Option<Column>,
    machines: Model<crate::machines::Directory>,
    sidebar: Model<SessionsSidebar>,
    palette: Model<CommandPalette>,
    hosts: Model<RemotePanel>,
    usage_glance: Model<crate::usage_page::UsageGlance>,
    pages: Vec<(Destination, Model<DestinationView>)>,
    back_swipe: Option<BackSwipe>,
    page_back: Option<PageBack>,
    changing: Option<PageChange>,
    panel_shows_terminal: bool,
    navigation: Option<NavigationPersistence>,
    pending_navigation_restore: Option<PendingNavigationRestore>,
    pending_moved: Vec<moves::PendingMoved>,
    pending_drafts: Vec<moves::PendingDraft>,
    operation_toasts: HashMap<(HostKey, RuntimeOperationId), ToastId>,
    next_toast_id: ToastId,
    palette_was_open: bool,
    window_title: String,
    attachments: crate::motion::Scene<bool>,
    layout_flipped: bool,
    layout_reflow: Option<crate::motion::reflow::Reflow>,
    _saved_hosts: Option<Task<()>>,
    _dropped_files: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

struct BackSwipe {
    origin: fuju::Point,
    progress: crate::edge_back::BackProgress,
    sheet: Option<Model<crate::overlay::SheetBack>>,
    last_moved_at: Instant,
    finished: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NavMotion {
    Immediate,
    Animated,
}

struct PageChange {
    previous: Model<DestinationView>,
    pop: bool,
    since: Instant,
}

struct PageBack {
    previous: Model<DestinationView>,
    current: Model<DestinationView>,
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
    pub(super) fn bind_shell_actions<E: Interactive>(el: E, cx: &ModelCx<Self>) -> E {
        on_actions!(
            el.on_action(cx.handler(Self::on_open_source_control))
                .shortcuts("TcodeShell"),
            cx =>
                Self::on_thread_undo,
                Self::on_open_thread_anchor,
                Self::on_open_machine_thread_anchor,
                Self::on_start_draft_for_project,
                Self::on_quick_chat
        )
    }

    pub fn new(
        window_state: Model<WindowState>,
        mut setup: ShellSetup,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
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
        let mut returning = None;
        let mut restored = match setup.reopen.take() {
            Some(place) => {
                returning = place.host;
                Some(place.navigation)
            }
            None => setup.navigation.as_mut().and_then(|store| store.load(cx)),
        };
        if let Some(thread) = restored
            .as_ref()
            .and_then(|snapshot| snapshot.thread.as_ref())
        {
            returning = Some(thread.host.clone());
        }
        if let Some(host) = client.load_hosts().ok().and_then(|hosts| {
            hosts.into_iter().find(|host| {
                client.outbox_storage(&host.host_id).is_some_and(|storage| {
                    storage.load().map_or(true, |entries| !entries.is_empty())
                })
            })
        }) {
            returning = Some(HostKey::Remote(host.host_id));
            restored = None;
        }
        let compact = crate::window_seam::window_is_compact(window, cx);
        window_state.update(cx, |state, cx| {
            state.set_compact(compact, cx);
        });
        let subscriptions = vec![
            preferences_failures,
            cx.observe(&device, |this, _, cx| this.sync_scope(cx)),
            cx.observe_in(&window_state, window, |this, _, window, cx| {
                if this
                    .pages
                    .iter()
                    .map(|(d, _)| d)
                    .ne(this.window_state.read(cx).history())
                {
                    this.blur_navigation(window, cx);
                }
                this.open_requested_settings_section(cx);
                this.sync_nav(NavMotion::Animated, cx);
                this.schedule_navigation_save(cx);
                cx.changed();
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
        let hosts = cx.model(|cx| {
            let mut panel = RemotePanel::new(window_state.clone(), window, cx);
            panel.set_pairing_error(setup.initial_pairing_error.clone());
            panel
        });
        let sidebar = cx.model(|cx| SessionsSidebar::new(Vec::new(), window_state.clone(), cx));
        let palette = cx.model(|cx| CommandPalette::new(window_state.clone(), window, cx));
        let machines = cx.model(|_| crate::machines::Directory::read(client.as_ref()));
        let usage_glance =
            cx.model(|cx| crate::usage_page::UsageGlance::new(window_state.clone(), cx));
        let mut shell = Self {
            window_state,
            client,
            links: Vec::new(),
            column: None,
            machines,
            sidebar,
            palette,
            hosts,
            usage_glance,
            pages: Vec::new(),
            back_swipe: None,
            page_back: None,
            changing: None,
            panel_shows_terminal: false,
            navigation: setup.navigation.take().map(|store| NavigationPersistence {
                store,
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
            attachments: Default::default(),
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
                false
            }
            None => true,
        };
        let initial = shell.setup.initial.take();
        shell.open_workspace(initial, returning, local_started, window, cx);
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

    pub fn window_state(&self) -> Model<WindowState> {
        self.window_state.clone()
    }

    pub fn store(&self, cx: &ClientUi) -> Option<Model<WorkspaceStore>> {
        Some(self.current_link(cx)?.store.clone())
    }

    pub fn local_store(&self) -> Option<Model<WorkspaceStore>> {
        Some(self.link_of(&HostKey::Local)?.store.clone())
    }

    pub fn link(&self, cx: &ClientUi) -> Option<tcode_client::HostLink> {
        self.current_link(cx)?.link()
    }

    pub fn current_place(&self, cx: &ClientUi) -> ShellPlace {
        ShellPlace {
            host: self.current_link(cx).map(Link::key),
            navigation: self.navigation_snapshot(cx),
        }
    }

    fn link_of(&self, host: &HostKey) -> Option<&Link> {
        self.links.iter().find(|link| link.key() == *host)
    }

    fn visible_links(&self, cx: &ClientUi) -> Vec<&Link> {
        let visible = &self.machines.read(cx).view().visible;
        self.links
            .iter()
            .filter(|link| visible.contains(&link.key()))
            .collect()
    }

    fn link_of_mut(&mut self, host: &HostKey) -> Option<&mut Link> {
        self.links.iter_mut().find(|link| link.key() == *host)
    }

    fn current_link(&self, cx: &ClientUi) -> Option<&Link> {
        self.link_of(&self.column.as_ref()?.current_pane.read(cx).host(cx))
    }

    fn offers_update(&self, cx: &ClientUi) -> bool {
        self.current_link(cx).is_some_and(|link| {
            crate::settings_page::about::update_offered(link.store.read(cx), cx)
        })
    }

    fn usage_page(
        &self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Option<Model<crate::usage_page::UsagePage>> {
        let current = self.current_link(cx)?;
        let page = window.local("usage-page", cx, |_, cx| {
            crate::usage_page::UsagePage::new(self.window_state.clone(), cx)
        });
        let hosts = self.links.iter().map(|link| link.store.clone()).collect();
        let request = self
            .window_state
            .update(cx, |state, _| state.pending_usage.take());
        page.update(cx, |page, cx| {
            page.set_hosts(hosts, &current.store, cx);
            if let Some(request) = request {
                page.show(request, cx);
            }
        });
        Some(page)
    }

    fn settings_link(&self, cx: &ClientUi) -> Option<&Link> {
        self.window_state
            .read(cx)
            .settings_host
            .as_ref()
            .and_then(|host| self.link_of(host))
            .or_else(|| self.current_link(cx))
    }
}

struct ShellBackTarget {
    shell: WeakModel<AppShell>,
    machines: WeakModel<crate::machines::Directory>,
}

pub(crate) fn set_back_target(shell: &Model<AppShell>, cx: &mut ClientUi) {
    let machines = shell.read(cx).machines.downgrade();
    cx.set_global(ShellBackTarget {
        shell: shell.downgrade(),
        machines,
    });
}

pub(crate) fn current_shell(cx: &ClientUi) -> Option<Model<AppShell>> {
    cx.try_global::<ShellBackTarget>()?.shell.upgrade()
}

impl AppShell {
    pub(crate) fn capture_chat(&self, cx: &ClientUi) -> Option<Model<ChatView>> {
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
            && !cx.has_open_popup())
        .then(|| column.chat(cx))
    }
}

pub(crate) fn navigate_thread(action: &crate::shortcut::NavigateThread, cx: &mut ClientUi) {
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

pub(crate) fn init_actions(cx: &mut ClientUi) {
    fn act(
        cx: &mut ClientUi,
        command: impl FnOnce(&mut AppShell, &mut Surface, &mut ModelCx<AppShell>) + 'static,
    ) {
        let Some(shell) = current_shell(cx) else {
            return;
        };
        cx.queue(move |window, cx| {
            shell.update(cx, |shell, cx| command(shell, window, cx));
        });
    }
    fn act_on_pane(cx: &mut ClientUi, command: PaneCommand) {
        act(cx, move |shell, window, cx| {
            if let Some(pane) = shell.acting_pane() {
                shell.run_on_pane(pane, command, window, cx);
            }
        });
    }
    cx.on_action(|_: &TogglePalette, cx| {
        act(cx, |shell, window, cx| {
            if !cx.has_open_popup() && !crate::overlay::dialog_open(window, cx) {
                shell.toggle_palette(cx);
            }
        });
    });
    cx.on_action(|_: &SplitRight, cx| {
        act_on_pane(cx, PaneCommand::Split(crate::overlay::Placement::Right))
    });
    cx.on_action(|_: &SplitDown, cx| {
        act_on_pane(cx, PaneCommand::Split(crate::overlay::Placement::Bottom))
    });
    cx.on_action(|action: &OpenInNewPane, cx| {
        let thread = action.0.clone();
        act(cx, move |shell, window, cx| {
            if let Some(from) = shell.acting_pane() {
                shell.open_in_new_pane(
                    thread,
                    &from,
                    &[crate::overlay::Placement::Right],
                    window,
                    cx,
                );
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

pub(crate) fn undo_thread_action(action: &crate::sidebar::ThreadUndo, cx: &mut ClientUi) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    let action = action.clone();
    cx.queue(move |window, cx| {
        shell.update(cx, |shell, cx| shell.on_thread_undo(&action, window, cx));
    });
}

pub(crate) fn request_host(request: HostRequest, window: &mut Surface, cx: &mut ClientUi) {
    let Some(shell) = current_shell(cx) else {
        return;
    };
    window.defer(cx, move |window, cx| {
        shell.update(cx, |shell, cx| match request {
            HostRequest::Open(target) => shell.open_host(target, window, cx),
            HostRequest::Paired(host) => shell.open_paired(*host, window, cx),
            HostRequest::Scope(scope) => shell.choose_scope(scope, cx),
            HostRequest::Machine(machine) => {
                if let Some(host) = &machine {
                    shell.ask_again(host, window, cx);
                }
                shell.select_machine(machine, cx)
            }
            HostRequest::Hide { host_id, hidden } => shell.hide_host(&host_id, hidden, window, cx),
        });
    });
}

pub fn handle_back(window: &mut Surface, cx: &mut ClientUi) -> bool {
    current_shell(cx).is_some_and(|shell| shell.update(cx, |shell, cx| shell.back(window, cx)))
}

pub fn can_swipe_back(window: &mut Surface, cx: &mut ClientUi) -> bool {
    let Some(shell) = current_shell(cx) else {
        return false;
    };
    let shell = shell.read(cx);
    crate::overlay::active_sheet(window, cx).is_some()
        || (!crate::overlay::dialog_open(window, cx)
            && shell.compact(cx)
            && !shell.window_state.read(cx).palette_mounted()
            && !cx.has_open_popup()
            && shell.pages.len() > 1)
}

pub fn update_edge_back(
    phase: Touch,
    travel: f32,
    velocity: f32,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    if let Some(shell) = current_shell(cx) {
        shell.update(cx, |shell, cx| {
            if phase == Touch::Start {
                shell.begin_edge_back(fuju::Point::ZERO, window.viewport_size().width, window, cx);
            }
            if let Some(swipe) = &mut shell.back_swipe {
                swipe.progress.travel = travel;
                swipe.progress.velocity = velocity;
            }
            shell.move_edge_back(phase, window, cx);
        });
    }
}

impl Component for AppShell {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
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
                window.set_title(&title);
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
            self.attachments = Default::default();
            self.render_compact(window, cx)
        } else {
            self.render_wide(window, cx)
        };
        let body = reflow.render(body);
        let body = if crate::window_seam::is_mobile(cx) && !cfg!(target_os = "ios") {
            Self::swipe_back_stack(block().fill().child(body)).widget()
        } else {
            body
        };
        let back = palette_open
            || self.pages.len() > 1
            || crate::window_seam::keyboard_covers_window(window)
            || crate::overlay::dialog_open(window, cx);
        kids!(block()
            .fill()
            .on_back(back,|window,cx|{handle_back(window,cx);})
            .on_press(PointerButton::Primary, |_, window, cx| {
                if crate::window_seam::is_mobile(cx) && !window.prevent {
                    window.blur(cx);
                }
            })
            .font_family(cx.theme().font_family.clone()), if !cfg!(any(target_os = "ios", target_os = "android")) => crate::scroll::MiddleAutoscroll, body, ..self.links
                    .iter()
                    .filter_map(|link| link.preview.read(cx).native_fade(cx)))
    }
}

#[cfg(test)]
pub(crate) mod tests;
