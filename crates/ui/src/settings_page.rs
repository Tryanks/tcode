use crate::ui_prelude::*;
pub(crate) mod about;
mod archived;
mod browser;
mod computer_use;
mod control;
mod disk_usage;
mod general;
mod nav;
mod network;
mod providers;
mod terminal;
pub(crate) mod thread_behavior;
mod voice;

pub(crate) use nav::{machine_body, machine_tabs, popup_header};

use std::rc::Rc;
use tcode_protocol::SettingsPatch;

use crate::overlay::ConfirmSpec;
use crate::overlay::DialogActions;
use crate::widgets::input::{Input, InputEvent, InputState};
use crate::widgets::tabs::{TabBar, TabItem};
use gpui::Role;
use gpui::ScrollHandle;
use gpui::Subscription;
use gpui_base::{InteractiveElementExt as _, StyledExt as _};

use crate::acp_panel::AcpPanel;
use crate::device::DevicePreferences;
use crate::harness_dialog::{HarnessDialog, HarnessId, ManagePlugins};
use crate::plugins_settings::PluginsSettingsPanel;
use crate::provider_model_picker::ProviderModelPicker;
use crate::settings::{
    ImageMode, LANGUAGE_ENGLISH, LANGUAGE_JAPANESE, LANGUAGE_SIMPLIFIED_CHINESE, ThemeMode,
};
use crate::store::{HostKey, StoreChange, TopicKind, WorkspaceStore};
use crate::time::humanize_ago;
use crate::window_state::WindowState;
use tcode_core::project::SessionMeta;
use tcode_core::settings::TitleGenerationSettings;

use crate::settings_rows::{SelectRowOption, ToggleRow};

const ARCHIVED_PER_PAGE: usize = 50;

fn page_bounds(total: usize, page: usize, per_page: usize) -> (usize, usize, usize) {
    let last_page = total.saturating_sub(1) / per_page.max(1);
    let page = page.min(last_page);
    let start = page * per_page;
    (page, start, start.saturating_add(per_page).min(total))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    General,
    Network,
    Terminal,
    Threads,
    ProjectThreadRules,
    Providers,
    Harness,
    SourceControl,
    SourceControlHost,
    Browser,
    ComputerUse,
    Control,
    Collaboration,
    Plugins,
    Remote,
    Group,
    Spaces,
    Voice,
    Archived,
    About,
}

const SECTIONS: &[Section] = &[
    Section::General,
    Section::Voice,
    Section::Remote,
    Section::Group,
    Section::Spaces,
    Section::Threads,
    Section::Terminal,
    Section::Control,
    Section::Collaboration,
    Section::Providers,
    Section::SourceControl,
    Section::Network,
    Section::Plugins,
    Section::Archived,
    Section::ComputerUse,
    Section::Browser,
    Section::About,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Subject {
    ThisMachine,
    ThisDevice,
    OtherMachine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SettingsCapabilities {
    preview_backend: bool,
    hosting: bool,
    local_permissions: bool,
    remote_attachment: bool,
    voice: bool,
}

impl SettingsCapabilities {
    #[cfg_attr(not(feature = "remote-hosting"), allow(unused_variables))]
    fn current(store: &WorkspaceStore, voice: bool, cx: &App) -> Self {
        #[cfg(feature = "remote-hosting")]
        let hosting = cx.has_global::<crate::remote::RemoteController>();
        #[cfg(not(feature = "remote-hosting"))]
        let hosting = cfg!(target_family = "wasm");
        Self {
            preview_backend: crate::preview_backend(),
            hosting,
            local_permissions: cfg!(all(feature = "local-permissions", target_os = "macos")),
            remote_attachment: !store.is_own(),
            voice,
        }
    }

    fn can_manage_local_permissions(self) -> bool {
        self.local_permissions && !self.remote_attachment
    }
}

impl Section {
    const fn meta(self) -> (&'static str, IconName, &'static str) {
        macro_rules! m {
            ($id:literal, $i:ident, $k:literal) => {
                (concat!("settings-nav-", $id), IconName::$i, $k)
            };
        }
        match self {
            Self::General => m!("general", Settings, "settings.general"),
            Self::Threads => m!("threads", MessageSquare, "settings.threads"),
            Self::ProjectThreadRules => m!("project-rules", MessageSquare, "settings.threads"),
            Self::SourceControl => m!("source-control", Github, "settings.source_control"),
            Self::SourceControlHost => {
                m!("source-control-host", Github, "settings.source_control")
            }
            Self::Providers => m!("providers", Bot, "settings.providers"),
            Self::Harness => m!("harness", Bot, "settings.providers"),
            Self::Network => m!("network", Network, "settings.network.title"),
            Self::Terminal => m!("terminal", SquareTerminal, "terminal.title"),
            Self::Browser => m!("browser", Globe, "settings.browser"),
            Self::ComputerUse => m!("computer-use", LayoutDashboard, "settings.computer_use"),
            Self::Control => m!("control", Layers, "control.title"),
            Self::Collaboration => m!("collaboration", GitMerge, "collaborations.title"),
            Self::Plugins => m!("plugins", Puzzle, "settings.plugins"),
            Self::Remote => m!("remote", Link, "settings.remote"),
            Self::Spaces => m!("spaces", Users, "settings.spaces"),
            Self::Group => m!("group", HardDrive, "settings.group"),
            Self::Voice => m!("voice", Mic, "settings.voice.title"),
            Self::Archived => m!("archived", Inbox, "settings.archived"),
            Self::About => m!("about", Info, "settings.about.title"),
        }
    }

    fn of_this_device(self) -> bool {
        matches!(self, Self::General | Self::Voice)
    }

    fn applies(self, subject: Subject, cx: &SettingsCapabilities) -> bool {
        let of_subject = match subject {
            Subject::ThisMachine => true,
            Subject::ThisDevice => self.of_this_device(),
            Subject::OtherMachine => !self.of_this_device(),
        };
        of_subject
            && match self {
                Self::Browser => cx.preview_backend,
                Self::Remote | Self::Spaces | Self::Group => cx.remote_attachment || cx.hosting,
                Self::Voice => cx.voice,
                _ => true,
            }
    }

    fn named(name: &str) -> Self {
        match name {
            "providers" => Self::Providers,
            "source_control" => Self::SourceControl,
            "browser" => Self::Browser,
            "computer_use" => Self::ComputerUse,
            "control" => Self::Control,
            "collaboration" => Self::Collaboration,
            "plugins" => Self::Plugins,
            "remote" => Self::Remote,
            "spaces" => Self::Spaces,
            "group" => Self::Group,
            "voice" => Self::Voice,
            "archived" => Self::Archived,
            "thread_behavior" | "threads" => Self::Threads,
            "network" => Self::Network,
            "terminal" => Self::Terminal,
            "about" => Self::About,
            _ => Self::General,
        }
    }

    fn id(self) -> &'static str {
        self.meta().0
    }

    fn label(self) -> SharedString {
        tr!(self.meta().2).into_owned().into()
    }

    fn icon(self) -> IconName {
        self.meta().1
    }
}

pub(crate) fn section_of_this_device(name: &str) -> bool {
    Section::named(name).of_this_device()
}

fn remote_attachment_limit_value(cx: &App) -> String {
    (DevicePreferences::remote_attachment_limit_bytes(cx) / (1024 * 1024)).to_string()
}

struct SettingsInput {
    state: Entity<InputState>,
    pushed: String,
    dirty: bool,
}

impl SettingsInput {
    fn new(state: Entity<InputState>) -> Self {
        Self {
            state,
            pushed: String::new(),
            dirty: false,
        }
    }

    fn is_user_edit(&mut self, value: &str) -> bool {
        if value == self.pushed {
            return false;
        }
        self.dirty = true;
        true
    }

    fn follow(&mut self, value: String, window: &mut Window, cx: &mut App) {
        if crate::settings_rows::follow_input(&self.state, &value, window, cx) {
            self.pushed = value;
        }
    }

    fn push(&mut self, value: String, window: &mut Window, cx: &mut App) {
        self.pushed = value.clone();
        self.state
            .update(cx, |input, cx| input.set_value(value, window, cx));
    }
}

pub struct SettingsPage {
    store: Entity<WorkspaceStore>,
    hosts: Vec<Entity<WorkspaceStore>>,
    window_state: Entity<WindowState>,
    harness_page: Option<Entity<HarnessDialog>>,
    harness_page_scroll: ScrollHandle,
    harness_subscriptions: Vec<Subscription>,
    acp_panel: Entity<AcpPanel>,
    plugins_panel: Entity<PluginsSettingsPanel>,
    collaborations_panel: Entity<crate::collaboration_settings::CollaborationsPanel>,
    collaboration_page_scroll: ScrollHandle,
    source_control_panel: Entity<crate::source_control_settings::SourceControlPanel>,
    connection: Entity<crate::remote::ConnectionSection>,
    group: Entity<crate::remote::GroupSection>,
    spaces: Entity<crate::remote::SpacesSection>,
    title_model_picker: Entity<ProviderModelPicker>,
    device_name_input: SettingsInput,
    section: Section,
    archived_held: bool,
    about_held: bool,
    providers_shown: bool,
    disk_usage_open: std::collections::HashSet<agent::ProviderKind>,
    capabilities: SettingsCapabilities,
    home_url_input: SettingsInput,
    network_proxy_input: SettingsInput,
    proxy_test: network::ConnectionTest,
    terminal: terminal::TerminalSection,
    new_project_dir_input: SettingsInput,
    project_start_custom_input: SettingsInput,
    auto_settle_input: SettingsInput,
    project_rules_editor: Option<Entity<thread_behavior::ProjectRulesEditor>>,
    project_rules_subscription: Option<Subscription>,
    control: control::ControlSection,
    motion: crate::motion::owned::Owned,
    remote_attachment_limit_input: SettingsInput,
    copied: crate::widgets::copy::CopiedMark,
    _device_update_changes: Option<gpui::Task<()>>,
    launch_at_login: Option<Entity<general::LaunchAtLogin>>,
    speech: Option<tcode_client::speech::ModelSpeech>,
    _speech_changes: Option<gpui::Task<()>>,
    records_voice: bool,
    archived_page: usize,
    hydrated: bool,
    #[cfg(all(feature = "local-permissions", target_os = "macos"))]
    local_permissions: Option<Entity<crate::local_permissions::LocalPermissions>>,
    host_permissions: Option<Entity<crate::host_permissions::HostPermissions>>,
    section_scroll: ScrollHandle,
    content_scroll: ScrollHandle,
    project_rules_scroll: ScrollHandle,
    source_control_host: Option<Entity<crate::source_control_settings::HostEditor>>,
    source_control_host_subscription: Option<Subscription>,
    source_control_host_scroll: ScrollHandle,
    _source_control_subscription: Subscription,
    _subscriptions: Vec<Subscription>,
}

impl SettingsPage {
    fn flip_row(&self, id: impl Into<SharedString>, cx: &App) -> crate::settings_rows::FlipRow {
        crate::settings_rows::flip_row(&self.motion, id, self.window_state.read(cx).compact)
    }

    pub(crate) fn set_hosts(&mut self, hosts: Vec<Entity<WorkspaceStore>>, cx: &mut Context<Self>) {
        self.hosts = hosts;
        cx.notify();
    }

    fn subject(&self, cx: &App) -> Subject {
        if !self.capabilities.remote_attachment {
            Subject::ThisMachine
        } else if self.window_state.read(cx).settings_host == Some(HostKey::Local) {
            Subject::ThisDevice
        } else {
            Subject::OtherMachine
        }
    }

    fn section_applies(&self, section: Section, cx: &App) -> bool {
        use tcode_protocol::BuildVersion;
        section.applies(self.subject(cx), &self.capabilities)
            && match section {
                Section::Network => self
                    .store
                    .read(cx)
                    .host_takes(BuildVersion::takes_network_proxy),
                Section::Terminal => self
                    .store
                    .read(cx)
                    .host_takes(BuildVersion::takes_terminal_shell),
                _ => true,
            }
    }

    fn sections(&self, cx: &App) -> Vec<Section> {
        SECTIONS
            .iter()
            .copied()
            .filter(|section| self.section_applies(*section, cx))
            .collect()
    }

    fn leave_inapplicable_section(&mut self, cx: &mut Context<Self>) {
        if self.section_applies(self.section, cx) {
            return;
        }
        if let Some(section) = self.sections(cx).first().copied() {
            self.section = section;
            self.sync_holds(cx);
        }
    }

    fn unserved(&self, cx: &App) -> Option<SharedString> {
        let store = self.store.read(cx);
        if self.section.of_this_device() {
            None
        } else if crate::sidebar::host_down(store) {
            Some(crate::remote::connection_detail(store, cx).into())
        } else if matches!(self.section, Section::Archived | Section::About) {
            None
        } else if !store.scope().is_full() {
            Some(tr!("member.unavailable").into())
        } else if store.view_only() {
            Some(tr!("machines.access.composer", machine = store.host_title()).into())
        } else {
            None
        }
    }

    pub(crate) fn shows_about(&self, cx: &App) -> bool {
        let state = self.window_state.read(cx);
        self.section == Section::About
            && match state.destination() {
                crate::window_state::Destination::SettingsSection => true,
                crate::window_state::Destination::Settings => !state.compact,
                _ => false,
            }
    }

    pub(crate) fn open_section(&mut self, name: &str, cx: &mut Context<Self>) {
        self.select_section(Section::named(name), cx);
    }

    pub(crate) fn carry_section(from: &Entity<Self>, to: &Entity<Self>, cx: &mut App) {
        let section = match from.read(cx).section {
            Section::ProjectThreadRules => Section::Threads,
            Section::Harness => Section::Providers,
            Section::SourceControlHost => Section::SourceControl,
            section => section,
        };
        to.update(cx, |page, cx| {
            if page.section == section || !page.section_applies(section, cx) {
                return;
            }
            page.section = section;
            page.sync_holds(cx);
            cx.notify();
        });
    }

    fn return_to_settings_root(window_state: &Entity<WindowState>, cx: &mut Context<Self>) {
        window_state.update(cx, |state, cx| {
            if state.compact
                && state.destination() == crate::window_state::Destination::SettingsSection
            {
                state.back(cx);
            }
        });
    }

    pub fn new(
        store: Entity<WorkspaceStore>,
        window_state: Entity<WindowState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let speech = cx
            .try_global::<crate::attachment::ClientAttachment>()
            .and_then(|attachment| attachment.host().model_speech(&store.read(cx).host_link()));
        let speech_changes = speech.as_ref().map(|speech| {
            use crate::ContextSpawnExt as _;
            cx.spawn_recv(speech.model.changes(), |_, (), cx| cx.notify())
        });
        let device_update_changes = about::device_update(cx).map(|update| {
            use crate::ContextSpawnExt as _;
            cx.spawn_recv(update.changes(), |_, (), cx| cx.notify())
        });
        let records_voice = cx
            .try_global::<crate::attachment::ClientAttachment>()
            .is_some_and(|attachment| attachment.host().voice_recorder().is_some());
        let capabilities =
            SettingsCapabilities::current(store.read(cx), speech.is_some() || records_voice, cx);
        let launch_at_login = general::LaunchAtLogin::shared(cx);
        let title_generation = store.read(cx).settings().title_generation;
        let title_model_picker = cx.new(|cx| {
            ProviderModelPicker::selection(
                store.clone(),
                "title-model-popover",
                "title-model-dropdown",
                title_generation.map(|title| (title.provider, title.model, title.profile_id)),
                cx,
            )
        });
        let device = DevicePreferences::entity(cx);
        let subscriptions = vec![
            cx.subscribe(&store, |this, _, change: &StoreChange, cx| {
                if change.topic != TopicKind::Settings {
                    return;
                }
                let settings = this.store.read(cx).settings();
                let selection = settings
                    .title_generation
                    .map(|title| (title.provider, title.model, title.profile_id));
                this.title_model_picker
                    .update(cx, |picker, cx| picker.set_selected(selection, cx));
                cx.notify();
            }),
            cx.observe(&window_state, |_, _, cx| cx.notify()),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active()
                    && let Some(launch) = &this.launch_at_login
                {
                    launch.update(cx, |launch, cx| launch.mark_outdated(cx));
                }
            }),
            cx.observe_in(&store, window, |this, _, window, cx| {
                this.hydrate_inputs(window, cx);
                this.sync_holds(cx);
            }),
            cx.observe_in(&device, window, |this, _, window, cx| {
                let name = DevicePreferences::device_name(cx);
                this.device_name_input.follow(name, window, cx);
                let limit = remote_attachment_limit_value(cx);
                this.remote_attachment_limit_input.follow(limit, window, cx);
            }),
            cx.subscribe(&title_model_picker, |this, _, event, cx| {
                let selected = event.0.clone();
                this.dispatch_settings(
                    move |store| {
                        store.patch_settings(SettingsPatch::TitleGeneration(Some(
                            TitleGenerationSettings {
                                provider: selected.provider,
                                model: selected.id,
                                profile_id: selected.profile_id,
                            },
                        )));
                    },
                    cx,
                );
            }),
        ];

        let acp_panel = cx.new(|cx| AcpPanel::new(store.clone(), window, cx));
        let collaborations_panel = cx.new(|cx| {
            crate::collaboration_settings::CollaborationsPanel::new(
                store.clone(),
                window_state.clone(),
                window,
                cx,
            )
        });
        let collaboration_pages = cx.subscribe(
            &collaborations_panel,
            |page: &mut Self, _, _: &crate::collaboration_settings::PanelEvent, cx| {
                page.collaboration_page_scroll = ScrollHandle::new();
                cx.notify();
            },
        );
        let content_scroll = ScrollHandle::new();
        let plugins_panel = cx.new(|cx| {
            PluginsSettingsPanel::new(
                store.clone(),
                window_state.clone(),
                content_scroll.clone(),
                window,
                cx,
            )
        });
        let resolve = crate::remote::spaces::for_store;
        let connection = cx.new(|_| crate::remote::ConnectionSection::new(store.clone(), resolve));
        let group = cx.new(|cx| crate::remote::GroupSection::new(store.clone(), resolve, cx));
        let spaces = cx.new(|_| crate::remote::SpacesSection::new(store.clone(), resolve));
        let home_url_input = cx.new(|cx| InputState::new(window, cx));
        let network_proxy_input = cx.new(|cx| InputState::new(window, cx));
        let new_project_dir_input = cx.new(|cx| InputState::new(window, cx));
        let project_start_custom_input = cx.new(|cx| InputState::new(window, cx));
        let device_name = DevicePreferences::device_name(cx);
        let device_name_input =
            cx.new(|cx| InputState::new(window, cx).default_value(device_name.clone()));
        let remote_attachment_limit = remote_attachment_limit_value(cx);
        let remote_attachment_limit_input = cx.new(|cx| {
            InputState::new(window, cx)
                .step(1.)
                .min(1.)
                .max(u32::MAX as f64)
                .default_value(remote_attachment_limit.clone())
        });
        #[cfg(all(feature = "local-permissions", target_os = "macos"))]
        let local_permissions = capabilities.can_manage_local_permissions().then(|| {
            let store = store.clone();
            cx.new(|cx| crate::local_permissions::LocalPermissions::new(store, window, cx))
        });
        let auto_settle_input = cx.new(|cx| {
            InputState::new(window, cx)
                .step(1.)
                .min(*tcode_core::settings::AUTO_SETTLE_DAYS.start())
                .max(*tcode_core::settings::AUTO_SETTLE_DAYS.end())
        });
        let source_control_panel = cx.new(|cx| {
            crate::source_control_settings::SourceControlPanel::new(
                store.clone(),
                window_state.clone(),
                cx,
            )
        });
        let source_control_subscription = cx.subscribe_in(
            &source_control_panel,
            window,
            |page: &mut Self, _, crate::source_control_settings::ManageHost(host), window, cx| {
                page.manage_source_control_host(host.clone(), window, cx)
            },
        );
        let mut page = Self {
            store,
            hosts: Vec::new(),
            window_state,
            harness_page: None,
            harness_page_scroll: ScrollHandle::new(),
            harness_subscriptions: Vec::new(),
            acp_panel,
            plugins_panel,
            collaborations_panel,
            collaboration_page_scroll: ScrollHandle::new(),
            source_control_panel,
            connection,
            group,
            spaces,
            title_model_picker,
            device_name_input: SettingsInput {
                state: device_name_input.clone(),
                pushed: device_name,
                dirty: false,
            },
            section: Section::General,
            archived_held: false,
            about_held: false,
            providers_shown: false,
            disk_usage_open: Default::default(),
            capabilities,
            home_url_input: SettingsInput::new(home_url_input.clone()),
            proxy_test: network::ConnectionTest::Idle,
            network_proxy_input: SettingsInput::new(network_proxy_input.clone()),
            terminal: terminal::TerminalSection::new(window, cx),
            new_project_dir_input: SettingsInput::new(new_project_dir_input.clone()),
            project_start_custom_input: SettingsInput::new(project_start_custom_input.clone()),
            auto_settle_input: SettingsInput::new(auto_settle_input.clone()),
            project_rules_editor: None,
            project_rules_subscription: None,
            control: control::ControlSection::default(),
            motion: Default::default(),
            remote_attachment_limit_input: SettingsInput {
                state: remote_attachment_limit_input.clone(),
                pushed: remote_attachment_limit,
                dirty: false,
            },
            copied: Default::default(),
            _device_update_changes: device_update_changes,
            launch_at_login: launch_at_login.clone(),
            speech,
            _speech_changes: speech_changes,
            records_voice,
            archived_page: 0,
            hydrated: false,
            #[cfg(all(feature = "local-permissions", target_os = "macos"))]
            local_permissions,
            host_permissions: None,
            section_scroll: ScrollHandle::new(),
            content_scroll,
            project_rules_scroll: ScrollHandle::new(),
            source_control_host: None,
            source_control_host_subscription: None,
            source_control_host_scroll: ScrollHandle::new(),
            _source_control_subscription: source_control_subscription,
            _subscriptions: subscriptions,
        };
        page._subscriptions.push(collaboration_pages);
        page._subscriptions
            .extend(launch_at_login.map(|launch| cx.observe(&launch, |_, _, cx| cx.notify())));
        page._subscriptions
            .push(cx.subscribe(&home_url_input, |this, input, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value().to_string();
                    if this.home_url_input.is_user_edit(&value) {
                        this.commit_home_url(cx);
                    }
                }
            }));
        page._subscriptions.push(cx.subscribe_in(
            &network_proxy_input,
            window,
            |this, _, event, window, cx| match event {
                InputEvent::Change => {
                    this.proxy_test = network::ConnectionTest::Idle;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.apply_proxy(window, cx),
                _ => {}
            },
        ));
        page._subscriptions.push(
            cx.subscribe(&new_project_dir_input, |this, input, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value().to_string();
                    if this.new_project_dir_input.is_user_edit(&value) {
                        let dir = Some(value.trim().to_owned()).filter(|dir| !dir.is_empty());
                        this.dispatch_settings(
                            move |store| store.patch_settings(SettingsPatch::NewProjectDir(dir)),
                            cx,
                        );
                    }
                }
            }),
        );
        page._subscriptions.push(cx.subscribe(
            &project_start_custom_input,
            |this, input, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value().to_string();
                    if this.project_start_custom_input.is_user_edit(&value) {
                        let dir = Some(value.trim().to_owned()).filter(|dir| !dir.is_empty());
                        this.dispatch_settings(
                            move |store| {
                                store.patch_settings(SettingsPatch::ProjectStartCustom(dir))
                            },
                            cx,
                        );
                    }
                }
            },
        ));
        page._subscriptions
            .push(cx.subscribe(&device_name_input, |this, input, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value().to_string();
                    if this.device_name_input.is_user_edit(&value) {
                        this.commit_device_name(cx);
                    }
                }
            }));
        page._subscriptions.push(cx.subscribe_in(
            &remote_attachment_limit_input,
            window,
            |this, input, event, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.remote_attachment_limit_input
                        .is_user_edit(input.read(cx).value().as_ref());
                } else if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. })
                    && this.remote_attachment_limit_input.dirty
                {
                    this.commit_remote_attachment_limit(window, cx);
                }
            },
        ));

        page._subscriptions.push(cx.subscribe_in(
            &auto_settle_input,
            window,
            |this, input, event, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.auto_settle_input
                        .is_user_edit(input.read(cx).value().as_ref());
                } else if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    this.commit_auto_settle_days(window, cx);
                }
            },
        ));
        page.hydrate_inputs(window, cx);
        page._subscriptions.push(cx.on_release(|this, cx| {
            this.store.update(cx, |store, _| {
                if this.archived_held {
                    store.release_archived_sessions();
                }
                if this.about_held {
                    store.release_storage_migration();
                    store.release_disk_usage();
                }
            });
        }));
        page.sync_holds(cx);
        page
    }

    fn hydrate_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shell = self
            .store
            .read(cx)
            .settings_ref()
            .terminal_shell
            .as_deref()
            .unwrap_or_default();
        if self.terminal.input.pushed != shell {
            self.terminal.hydrate(shell.to_owned(), window, cx);
        }
        let proxy = self
            .store
            .read(cx)
            .settings_ref()
            .network_proxy()
            .unwrap_or_default();
        if self.network_proxy_input.pushed != proxy
            && self.network_proxy_input.state.read(cx).value() == self.network_proxy_input.pushed
        {
            self.network_proxy_input.push(proxy.to_owned(), window, cx);
        }
        if self.hydrated || !self.store.read(cx).settings_hydrated() {
            return;
        }
        self.hydrated = true;
        let settings = self.store.read(cx).settings();
        if !self.auto_settle_input.dirty {
            self.auto_settle_input.push(
                settings
                    .auto_settle_after_days
                    .unwrap_or(tcode_core::settings::AUTO_SETTLE_DEFAULT_DAYS)
                    .to_string(),
                window,
                cx,
            );
        }
        if !self.home_url_input.dirty {
            let value = settings.browser.home_url.clone().unwrap_or_default();
            self.home_url_input.push(value, window, cx);
        }
        if !self.new_project_dir_input.dirty {
            let value = settings.new_project_dir.clone().unwrap_or_default();
            self.new_project_dir_input.push(value, window, cx);
        }
        if !self.project_start_custom_input.dirty {
            let value = settings.project_start_custom.clone().unwrap_or_default();
            self.project_start_custom_input.push(value, window, cx);
        }
    }

    fn commit_home_url(&self, cx: &mut Context<Self>) {
        let value = self
            .home_url_input
            .state
            .read(cx)
            .value()
            .trim()
            .to_string();
        let home_url = (!value.is_empty()).then_some(value);
        self.dispatch_settings(
            move |store| store.patch_settings(SettingsPatch::BrowserHomeUrl(home_url)),
            cx,
        );
    }

    fn commit_device_name(&self, cx: &mut Context<Self>) {
        let value = self
            .device_name_input
            .state
            .read(cx)
            .value()
            .trim()
            .to_string();
        let name = (!value.is_empty()).then_some(value);
        DevicePreferences::set_device_name(name, cx);
    }

    fn commit_remote_attachment_limit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self
            .remote_attachment_limit_input
            .state
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .ok();
        if let Some(limit) = typed {
            DevicePreferences::set_remote_attachment_limit_mib(Some(limit), cx);
        }
        self.remote_attachment_limit_input.dirty = false;
        let limit = remote_attachment_limit_value(cx);
        self.remote_attachment_limit_input.push(limit, window, cx);
    }

    fn open_harness(&mut self, harness: HarnessId, window: &mut Window, cx: &mut Context<Self>) {
        let compact = self.window_state.read(cx).compact;
        let store = self.store.clone();
        let dialog = if compact {
            let page = cx.new(|cx| HarnessDialog::new(store, harness, true, window, cx));
            self.harness_page = Some(page.clone());
            self.section = Section::Harness;
            self.window_state.update(cx, |state, cx| {
                state.go(crate::window_state::Destination::SettingsHarness, cx)
            });
            page
        } else {
            crate::harness_dialog::open(store, harness, window, cx)
        };
        self.harness_subscriptions = vec![
            cx.subscribe(&dialog, |this, _, ManagePlugins(profile_id), cx| {
                if this.section == Section::Harness {
                    this.window_state.update(cx, |state, cx| state.back(cx));
                    this.harness_page = None;
                }
                this.select_section(Section::Plugins, cx);
                let profile_id = profile_id.clone();
                this.plugins_panel
                    .update(cx, |panel, cx| panel.focus_profile(profile_id, cx));
            }),
            cx.subscribe(&dialog, |this, _, _: &gpui::DismissEvent, cx| {
                if this.section == Section::Harness {
                    this.window_state.update(cx, |state, cx| state.back(cx));
                    this.section = Section::Providers;
                    this.harness_page = None;
                    cx.notify();
                }
            }),
        ];
        cx.notify();
    }

    pub(crate) fn open_collaboration(
        &mut self,
        target: crate::collaboration_settings::PlanTarget,
        cx: &mut Context<Self>,
    ) {
        if self.section == Section::Collaboration {
            self.collaborations_panel
                .update(cx, |panel, cx| panel.request(target, cx));
        }
    }

    fn collaboration_footer(&self, cx: &App) -> Option<gpui::AnyView> {
        (self.section == Section::Collaboration)
            .then(|| self.collaborations_panel.read(cx).footer())
            .flatten()
    }

    fn open_acp_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.acp_panel
            .update(cx, |panel, cx| panel.prepare_to_open(cx));
        let panel = self.acp_panel.clone();
        window.open_dialog(cx, move |dialog, _, _| {
            let panel = panel.clone();
            dialog
                .wide()
                .title(tr_s!("providers.acp.add_agent"))
                .content(move |content, _, _| {
                    content
                        .h(px(crate::overlay::DIALOG_LIST_HEIGHT))
                        .child(div().size_full().child(panel.clone()))
                })
        });
    }

    fn patch(&self, patch: SettingsPatch, cx: &mut Context<Self>) {
        self.dispatch_settings(|store| store.patch_settings(patch), cx);
    }

    fn dispatch_settings(&self, intent: impl FnOnce(&mut WorkspaceStore), cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            intent(store);
            store.local_settings_changed(cx);
        });
    }

    fn reset_patch(
        &self,
        id: &'static str,
        overridden: bool,
        patch: SettingsPatch,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        crate::settings_rows::reset_action(
            id,
            overridden,
            cx.listener(move |this, _, _, cx| this.patch(patch.clone(), cx)),
        )
    }

    fn bool_setting<T: Into<SharedString>, D: Into<SharedString>>(
        &self,
        ids: (&'static str, &'static str),
        labels: (T, D),
        state: (bool, bool),
        cx: &mut Context<Self>,
        patch: fn(bool) -> SettingsPatch,
    ) -> AnyElement {
        let (checked, default_checked) = state;
        let reset = self.reset_patch(
            ids.1,
            checked != default_checked,
            patch(default_checked),
            cx,
        );
        self.toggle_row(ids.0, labels.0, labels.1, checked, reset, cx, patch)
    }

    fn labeled_row<T: Into<SharedString>, D: Into<SharedString>>(
        &self,
        id: &'static str,
        labels: (T, D),
        reset: impl Into<Option<AnyElement>>,
        selector: Option<&'static str>,
        control: impl FnOnce(&crate::settings_rows::FlipRow, &App) -> AnyElement,
        cx: &App,
    ) -> AnyElement {
        let row = self.flip_row(id, cx);
        let body = control(&row, cx);
        let layout = row
            .row(
                crate::settings_rows::row_labels(
                    labels.0,
                    Some(labels.1.into()),
                    reset,
                    row.compact(),
                    cx,
                ),
                body,
                cx,
            )
            .when_some(selector, |layout, s| layout.dbg(s));
        row.render(layout)
    }

    fn sync_holds(&mut self, cx: &mut Context<Self>) {
        let archived = self.section == Section::Archived;
        if archived != self.archived_held {
            self.archived_held = archived;
            self.store.update(cx, |store, cx| {
                if archived {
                    store.hold_archived_sessions(cx);
                } else {
                    store.release_archived_sessions();
                }
            });
        }
        let about = self.section == Section::About && self.store.read(cx).may_operate();
        if about != self.about_held {
            self.about_held = about;
            self.store.update(cx, |store, _| {
                if about {
                    store.hold_storage_migration();
                    store.hold_disk_usage();
                } else {
                    store.release_storage_migration();
                    store.release_disk_usage();
                }
            });
        }
        let providers = matches!(self.section, Section::Providers | Section::Harness);
        if providers && !self.providers_shown {
            self.store.update(cx, |store, _| {
                if store.can_manage_host() {
                    store.refresh_acp_registry();
                }
            });
        }
        self.providers_shown = providers;
    }

    fn confirm_restore(&self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let page = cx.entity();
        window.confirm_dialog(
            cx,
            ConfirmSpec::new(
                tr!("settings.restore_title"),
                tr!("settings.restore_description"),
                tr!("settings.restore"),
                move |window, cx| {
                    store.update(cx, |store, _cx| store.reset_settings());
                    DevicePreferences::restore_defaults(window, cx);
                    page.update(cx, |page, cx| {
                        let home_url = page
                            .store
                            .read(cx)
                            .settings()
                            .browser
                            .home_url
                            .clone()
                            .unwrap_or_default();
                        page.home_url_input.push(home_url, window, cx);
                        let settings = page.store.read(cx).settings();
                        let proxy = settings.network_proxy().unwrap_or_default().to_owned();
                        page.network_proxy_input.push(proxy, window, cx);
                        page.terminal.input.push(String::new(), window, cx);
                        page.new_project_dir_input.push(String::new(), window, cx);
                        page.project_start_custom_input
                            .push(String::new(), window, cx);
                        let device_name = DevicePreferences::device_name(cx);
                        page.device_name_input.push(device_name, window, cx);
                        let limit = remote_attachment_limit_value(cx);
                        page.remote_attachment_limit_input.push(limit, window, cx);
                    });
                    true
                },
            )
            .danger(),
        );
    }

    fn render_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.leave_inapplicable_section(cx);
        if self.section != Section::ComputerUse {
            self.host_permissions = None;
        }
        if self.section != Section::Control {
            self.control.hidden();
        }
        if self.section != Section::Terminal {
            self.terminal.shells = None;
        }
        if self.section != Section::Plugins {
            self.plugins_panel.update(cx, |panel, _| panel.hide());
        }
        let unserved = self.unserved(cx);
        if unserved.is_none()
            && matches!(
                self.section,
                Section::SourceControl | Section::SourceControlHost
            )
        {
            self.source_control_panel
                .update(cx, |panel, cx| panel.show(cx));
        } else {
            self.source_control_panel
                .update(cx, |panel, _| panel.hide());
        }
        let column = match (unserved, self.section) {
            (Some(state), _) => v_flex()
                .dbg("settings-unserved")
                .child(crate::typography::secondary(state, true, cx)),
            (None, section) => self.render_section(section, window, cx),
        };
        let entering = self.motion.entered("section", self.section, window, cx);
        let column = if self.window_state.read(cx).compact {
            column
        } else {
            kids!(
                v_flex()
                    .opacity(entering)
                    .gap(cx.theme().tokens.spacing.lg),
                if !crate::window_seam::compact_for(window.viewport_size().width) =>
                    crate::typography::title(self.section_title(cx), cx).font_semibold(),
                column
            )
        };
        let scroll = match self.section {
            Section::ProjectThreadRules => &self.project_rules_scroll,
            Section::SourceControlHost => &self.source_control_host_scroll,
            Section::Harness => &self.harness_page_scroll,
            Section::Collaboration if self.collaborations_panel.read(cx).showing_page() => {
                &self.collaboration_page_scroll
            }
            _ => &self.content_scroll,
        };
        self.render_content_column(column, scroll, window, cx)
    }

    fn render_section(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        match section {
            Section::General => self.render_general(window, cx),
            Section::Threads => self.render_threads(window, cx),
            Section::ProjectThreadRules => v_flex().children(self.project_rules_editor.clone()),
            Section::SourceControl => self.render_source_control(cx),
            Section::SourceControlHost => v_flex().children(self.source_control_host.clone()),
            Section::Providers => self.render_providers(window, cx),
            Section::Harness => v_flex().children(self.harness_page.clone()),
            Section::Browser => self.render_browser(cx),
            Section::ComputerUse => self.render_computer_use(cx),
            Section::Control => self.render_control(window, cx),
            Section::Collaboration => v_flex().child(self.collaborations_panel.clone()),
            Section::Plugins => v_flex().child(self.plugins_panel.clone()),
            Section::Remote => v_flex().child(self.connection.clone()),
            Section::Group => v_flex().child(self.group.clone()),
            Section::Spaces => v_flex().child(self.spaces.clone()),
            Section::Voice => self.render_voice(window, cx),
            Section::Archived => self.render_archived(window, cx),
            Section::Network => self.render_network(cx),
            Section::Terminal => self.render_terminal(cx),
            Section::About => self.render_about(window, cx),
        }
    }

    fn render_content_column(
        &self,
        column: gpui::Div,
        scroll: &ScrollHandle,
        window: &mut Window,
        cx: &App,
    ) -> AnyElement {
        let compact = self.window_state.read(cx).compact;
        crate::scroll::page_viewport(
            "settings-scroll-bounce",
            scroll,
            div()
                .id("settings-scroll")
                .grow_min_h()
                .overflow_y_scroll()
                .lock_scroll_axis()
                .track_scroll(scroll)
                .child(crate::settings_rows::content_column(
                    column,
                    compact,
                    &self.motion,
                    window,
                    cx,
                )),
        )
        .into_any_element()
    }

    fn permissions_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let column = v_flex().child(crate::material::group_caption(
            tr!("computer_use.permissions_section"),
            cx,
        ));
        if self.capabilities.can_manage_local_permissions()
            && let Some(rows) = self.local_permission_rows()
        {
            return column.child(rows).into_any_element();
        }
        let rows = self.host_permissions.get_or_insert_with(|| {
            cx.new(|cx| crate::host_permissions::HostPermissions::new(self.store.clone(), cx))
        });
        column.child(rows.clone()).into_any_element()
    }

    #[cfg(all(feature = "local-permissions", target_os = "macos"))]
    fn local_permission_rows(&self) -> Option<AnyElement> {
        self.local_permissions
            .clone()
            .map(gpui::IntoElement::into_any_element)
    }

    #[cfg(not(all(feature = "local-permissions", target_os = "macos")))]
    fn local_permission_rows(&self) -> Option<AnyElement> {
        None
    }

    fn manage_source_control_host(
        &mut self,
        host: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        let editor = cx.new(|cx| {
            crate::source_control_settings::HostEditor::new(store, host, false, true, window, cx)
        });
        self.source_control_host_subscription = Some(cx.subscribe(
            &editor,
            |this, _, _: &gpui::DismissEvent, cx| {
                this.window_state.update(cx, |state, cx| state.back(cx));
                this.section = Section::SourceControl;
                this.source_control_host = None;
                cx.notify();
            },
        ));
        self.source_control_host = Some(editor);
        self.section = Section::SourceControlHost;
        self.window_state.update(cx, |state, cx| {
            state.go(
                crate::window_state::Destination::SettingsSourceControlHost,
                cx,
            )
        });
        cx.notify();
    }

    fn render_source_control(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        let remove_credits = self.store.read(cx).settings().remove_agent_credits_on_merge;
        let row = self.bool_setting(
            ("remove-agent-credits", "reset-remove-agent-credits"),
            (
                tr!("source_control.remove_agent_credits"),
                tr!("source_control.remove_agent_credits_description"),
            ),
            (remove_credits, false),
            cx,
            SettingsPatch::RemoveAgentCreditsOnMerge,
        );
        kids!(
            v_flex().gap(crate::material::section_gap(cx)),
            self.source_control_panel.clone(),
            kids!(
                v_flex(),
                crate::material::group_caption(tr!("source_control.merge_section"), cx,),
                crate::material::group(cx).child(row)
            )
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn toggle_row(
        &self,
        id: &'static str,
        title: impl Into<SharedString>,
        desc: impl Into<SharedString>,
        checked: bool,
        reset: impl Into<Option<AnyElement>>,
        cx: &mut Context<Self>,
        patch: fn(bool) -> SettingsPatch,
    ) -> AnyElement {
        let compact = self.window_state.read(cx).compact;
        ToggleRow::new(
            id,
            title,
            checked,
            compact,
            cx.listener(move |this, checked: &bool, _, cx| {
                this.patch(patch(*checked), cx);
            }),
        )
        .description(desc)
        .reset(reset)
        .into_any_element()
    }

    fn theme_row(&self, mode: ThemeMode, cx: &mut Context<Self>) -> AnyElement {
        let label = match mode {
            ThemeMode::System => tr!("settings.theme.system"),
            ThemeMode::Light => tr!("settings.theme.light"),
            ThemeMode::Dark => tr!("settings.theme.dark"),
        };
        let option = |value, id: &'static str, label_key: &'static str| SelectRowOption {
            value,
            id: id.into(),
            label: tr!(label_key).into(),
            description: None,
            selected: value == mode,
        };
        crate::settings_rows::SelectRow::new(
            "theme-dropdown",
            tr!("settings.theme.title"),
            label.into_owned(),
            vec![
                option(
                    ThemeMode::System,
                    "theme-option-system",
                    "settings.theme.system",
                ),
                option(
                    ThemeMode::Light,
                    "theme-option-light",
                    "settings.theme.light",
                ),
                option(ThemeMode::Dark, "theme-option-dark", "settings.theme.dark"),
            ],
            DevicePreferences::set_theme,
        )
        .popover_id("theme-popover")
        .menu_id("theme-options-menu")
        .menu_width(160.)
        .render_with(self.flip_row("theme-dropdown", cx), cx)
    }

    fn language_row(&self, language: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let selected = language.map(str::to_owned);
        let label = match language {
            Some(LANGUAGE_ENGLISH) => tr!("settings.language.english"),
            Some(LANGUAGE_SIMPLIFIED_CHINESE) => tr!("settings.language.chinese"),
            Some(LANGUAGE_JAPANESE) => tr!("settings.language.japanese"),
            _ => tr!("settings.language.system"),
        };
        let option = |value, key: &'static str| SelectRowOption {
            value,
            id: key.into(),
            label: tr!(key).into(),
            description: None,
            selected: selected.as_deref() == value,
        };
        crate::settings_rows::SelectRow::new(
            "language-dropdown",
            tr!("settings.language.title"),
            label.into_owned(),
            vec![
                option(None, "settings.language.system"),
                option(Some(LANGUAGE_ENGLISH), "settings.language.english"),
                option(
                    Some(LANGUAGE_SIMPLIFIED_CHINESE),
                    "settings.language.chinese",
                ),
                option(Some(LANGUAGE_JAPANESE), "settings.language.japanese"),
            ],
            DevicePreferences::set_language,
        )
        .popover_id("language-popover")
        .menu_id("language-options-menu")
        .menu_width(160.)
        .render_with(self.flip_row("language-dropdown", cx), cx)
    }
}

impl SettingsPage {
    pub(crate) fn render_compact_section(
        &mut self,
        destination: crate::window_state::Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if destination == crate::window_state::Destination::SettingsSection
            && self.window_state.read(cx).destination()
                == crate::window_state::Destination::SettingsThreadRules
        {
            let column = self.render_threads(window, cx);
            return self.render_content_column(column, &self.content_scroll, window, cx);
        }
        if destination == crate::window_state::Destination::SettingsSection
            && self.window_state.read(cx).destination()
                == crate::window_state::Destination::SettingsSourceControlHost
        {
            let column = self.render_source_control(cx);
            return self.render_content_column(column, &self.content_scroll, window, cx);
        }
        if self.section == Section::SourceControlHost
            && self.window_state.read(cx).destination()
                != crate::window_state::Destination::SettingsSourceControlHost
        {
            self.section = Section::SourceControl;
            self.source_control_host = None;
            self.source_control_host_subscription = None;
        }
        if self.section == Section::ProjectThreadRules
            && self.window_state.read(cx).destination()
                != crate::window_state::Destination::SettingsThreadRules
        {
            self.section = Section::Threads;
            self.project_rules_editor = None;
        }
        if destination == crate::window_state::Destination::SettingsSection
            && self.window_state.read(cx).destination()
                == crate::window_state::Destination::SettingsHarness
        {
            let column = self.render_providers(window, cx);
            return self.render_content_column(column, &self.content_scroll, window, cx);
        }
        if self.section == Section::Harness
            && self.window_state.read(cx).destination()
                != crate::window_state::Destination::SettingsHarness
        {
            self.section = Section::Providers;
            self.harness_page = None;
        }
        if self.section == Section::Collaboration {
            let paged = self.window_state.read(cx).destination()
                == crate::window_state::Destination::SettingsCollaboration;
            if destination == crate::window_state::Destination::SettingsSection && paged {
                let list = self
                    .collaborations_panel
                    .update(cx, |panel, cx| panel.render_list(window, cx));
                return self.render_content_column(
                    v_flex().child(list),
                    &self.content_scroll,
                    window,
                    cx,
                );
            }
            if !paged {
                self.collaborations_panel
                    .update(cx, |panel, cx| panel.leave(cx));
            }
        }
        let content = self.render_content(window, cx);
        kids!(
            v_flex().grow_min_h().w_full(),
            content,
            ..self.collaboration_footer(cx)
        )
        .into_any_element()
    }
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.leave_inapplicable_section(cx);
        let narrow = crate::window_seam::compact_for(window.viewport_size().width);
        kids!(
            gpui_base::h_flex().size_full().items_start().fg(cx),
            if !narrow => self.render_nav(None, cx),
            kids!(
                v_flex().grow_min().h_full(),
                if narrow => self.section_menu(cx),
                self.render_content(window, cx),
                ..self.collaboration_footer(cx)
            )
        )
    }
}

#[cfg(test)]
mod tests;
