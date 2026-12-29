use crate::motion::Instant;
use crate::ui_prelude::*;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{ClipboardItem, EntityId, Global, Subscription, Task, WeakEntity};

crate::tr_scope!("spaces.");
use tcode_core::project::Project;
use tcode_protocol::{
    GroupAction, GroupInfo, GroupInvitation, GroupMachineInfo, HostedDevice, HostingAction,
    HostingState, SpaceAction, SpaceInfo,
};

use super::{open_input_dialog, report};
use crate::overlay::DialogActions;
use crate::store::{HostKey, WorkspaceStore};
use crate::widgets::input::InputState;
use crate::widgets::menu::PopupMenu;

#[cfg(feature = "remote-hosting")]
use super::RemoteController;

crate::actions!(tcode_spaces =>
    pub(crate) struct ToggleShare { pub space_id: String, pub project_id: String }
    pub(crate) struct NewSpaceAndShare(pub HostKey, pub String);
    pub(crate) struct SetSpacePolicy { pub space_id: String, pub policy: tcode_protocol::SpacePolicy }
);

use crate::store::AgentChoice;

enum SpacesHost {
    #[cfg(feature = "remote-hosting")]
    Local,
    Remote(WeakEntity<WorkspaceStore>),
}

pub(crate) struct ShownAs {
    pub machine: GroupMachineInfo,
    pub groups: Vec<String>,
    pub takes_icon: bool,
}

pub(crate) struct Spaces {
    host: SpacesHost,
    state: Option<HostingState>,
    read_at: Instant,
    generation: u64,
    refreshing: bool,
    #[cfg(feature = "remote-hosting")]
    local_projects: Option<Vec<Project>>,
    #[cfg(feature = "remote-hosting")]
    projects_from: Option<(EntityId, Subscription)>,
    #[cfg(feature = "remote-hosting")]
    local_store: Option<WeakEntity<WorkspaceStore>>,
    _follow: Option<Subscription>,
}

impl Spaces {
    fn new(host: SpacesHost, cx: &mut Context<Self>) -> Self {
        let (follow, state) = match &host {
            #[cfg(feature = "remote-hosting")]
            SpacesHost::Local => {
                let follow = cx
                    .try_global::<RemoteController>()
                    .and_then(RemoteController::hosting_events)
                    .map(|events| {
                        let task = cx.spawn(async move |this, cx| {
                            while events.recv().await.is_ok() {
                                if this.update(cx, |spaces, cx| spaces.refresh(cx)).is_err() {
                                    return;
                                }
                            }
                            let _ = this.update(cx, |spaces, cx| {
                                spaces.set_state(None, cx);
                                let this = cx.entity_id();
                                let registry = cx.default_global::<Registry>();
                                if registry
                                    .local
                                    .as_ref()
                                    .is_some_and(|local| local.entity_id() == this)
                                {
                                    registry.local = None;
                                }
                            });
                        });
                        Subscription::new(move || drop(task))
                    });
                (follow, local_hosting(HostingAction::State, cx).ok())
            }
            SpacesHost::Remote(store) => (
                store.upgrade().map(|store| {
                    store.read(cx).follow_hosting(true);
                    cx.subscribe(&store, |spaces, _, state: &HostingState, cx| {
                        spaces.set_state(Some(state.clone()), cx);
                    })
                }),
                None,
            ),
        };
        Self {
            host,
            state,
            read_at: cx.background_executor().now(),
            generation: 0,
            refreshing: false,
            #[cfg(feature = "remote-hosting")]
            local_projects: None,
            #[cfg(feature = "remote-hosting")]
            projects_from: None,
            #[cfg(feature = "remote-hosting")]
            local_store: None,
            _follow: follow,
        }
    }

    pub(crate) fn machine_name(&self, cx: &App) -> String {
        let name = match &self.host {
            #[cfg(feature = "remote-hosting")]
            SpacesHost::Local => super::local_machine_name(cx),
            SpacesHost::Remote(store) => store
                .upgrade()
                .and_then(|store| store.read(cx).remote_host_name().map(str::to_owned)),
        };
        name.filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| ts!("machine_unnamed"))
    }

    pub(crate) fn spaces(&self) -> &[SpaceInfo] {
        self.state
            .as_ref()
            .map(|state| state.spaces.as_slice())
            .unwrap_or_default()
    }

    pub(crate) fn space(&self, id: &str) -> Option<&SpaceInfo> {
        self.spaces().iter().find(|space| space.id == id)
    }

    pub(crate) fn group(&self) -> Option<&GroupInfo> {
        self.state.as_ref()?.group.as_ref()
    }

    pub(crate) fn groups(&self) -> &[GroupInfo] {
        match &self.state {
            Some(state) if !state.groups.is_empty() => &state.groups,
            Some(state) => state.group.as_slice(),
            None => &[],
        }
    }

    pub(crate) fn speaks_groups(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|state| !state.groups.is_empty())
    }

    pub(crate) fn roles(&self) -> Option<tcode_protocol::MachineRoles> {
        self.state.as_ref()?.roles
    }

    pub(crate) fn shown_as(&self) -> Option<ShownAs> {
        let mut own = self.groups().iter().filter_map(|group| {
            let machine = group.machines.iter().find(|machine| machine.this_machine)?;
            Some((group.id.clone(), machine))
        });
        let (first, machine) = own.next()?;
        Some(ShownAs {
            machine: machine.clone(),
            groups: std::iter::once(first)
                .chain(own.map(|(id, _)| id))
                .collect(),
            takes_icon: self.speaks_groups(),
        })
    }

    pub(crate) fn direct_devices(&self) -> impl Iterator<Item = &HostedDevice> {
        self.devices().iter().filter(|device| {
            device.access == tcode_protocol::DeviceAccess::Full
                && !self
                    .groups()
                    .iter()
                    .flat_map(|group| &group.devices)
                    .any(|member| member.id == device.id)
        })
    }

    pub(crate) fn devices(&self) -> &[HostedDevice] {
        self.state
            .as_ref()
            .map(|state| state.devices.as_slice())
            .unwrap_or_default()
    }

    pub(crate) fn loaded(&self) -> bool {
        self.state.is_some()
    }

    fn still_live(&self, expires_in_secs: u64, cx: &App) -> Option<u64> {
        let read_for = cx
            .background_executor()
            .now()
            .saturating_duration_since(self.read_at);
        let remaining = expires_in_secs.saturating_sub(read_for.as_secs());
        (remaining > 0).then_some(remaining)
    }

    pub(crate) fn invitation(&self, cx: &App) -> Option<(String, u64)> {
        let state = self.state.as_ref()?;
        let link = state.invite.clone()?;
        Some((link, self.still_live(state.expires_in_secs, cx)?))
    }

    pub(crate) fn group_invitation(&self, group: &str, cx: &App) -> Option<(GroupInvitation, u64)> {
        let invitation = self
            .groups()
            .iter()
            .find(|info| info.id == group)?
            .invitation
            .clone()?;
        let remaining = self.still_live(invitation.expires_in_secs, cx)?;
        Some((invitation, remaining))
    }

    pub(crate) fn sharing(&self, project_id: &str) -> Vec<String> {
        self.spaces()
            .iter()
            .filter(|space| space.project_ids.iter().any(|id| id == project_id))
            .map(|space| space.name.clone())
            .collect()
    }

    pub(crate) fn hidden_from_threads(&self) -> HashSet<String> {
        self.spaces()
            .iter()
            .filter(|space| space.hidden_from_threads)
            .flat_map(|space| space.project_ids.iter().cloned())
            .collect()
    }

    pub(crate) fn projects(&self, cx: &App) -> Option<Vec<Project>> {
        match &self.host {
            #[cfg(feature = "remote-hosting")]
            SpacesHost::Local => self.local_projects.clone(),
            SpacesHost::Remote(store) => Some(store.upgrade()?.read(cx).projects()),
        }
    }

    pub(crate) fn agent_choices(&self, cx: &App) -> Vec<AgentChoice> {
        let store = match &self.host {
            #[cfg(feature = "remote-hosting")]
            SpacesHost::Local => self.local_store.as_ref().and_then(WeakEntity::upgrade),
            SpacesHost::Remote(store) => store.upgrade(),
        };
        let Some(store) = store else {
            return Vec::new();
        };
        store.read(cx).agent_choices()
    }

    #[cfg(feature = "remote-hosting")]
    fn follow_projects(&mut self, store: &Entity<WorkspaceStore>, cx: &mut Context<Self>) {
        if self
            .projects_from
            .as_ref()
            .is_some_and(|(id, _)| *id == store.entity_id())
        {
            return;
        }
        self.local_projects = Some(store.read(cx).projects());
        let subscription = cx.observe(store, |spaces, store, cx| {
            let projects = store.read(cx).projects();
            if spaces.local_projects.as_ref() != Some(&projects) {
                spaces.local_projects = Some(projects);
                cx.notify();
            }
        });
        self.projects_from = Some((store.entity_id(), subscription));
        self.local_store = Some(store.downgrade());
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        match &self.host {
            #[cfg(feature = "remote-hosting")]
            SpacesHost::Local => {
                let state = local_hosting(HostingAction::State, cx).ok();
                self.set_state(state, cx);
            }
            SpacesHost::Remote(store) => {
                if self.refreshing
                    || !store
                        .upgrade()
                        .is_some_and(|store| store.read(cx).can_manage_host())
                {
                    return;
                }
                let Ok(task) =
                    store.update(cx, |store, cx| store.hosting(HostingAction::State, cx))
                else {
                    return;
                };
                self.refreshing = true;
                let generation = self.generation;
                cx.spawn_then(task, move |spaces, result, cx| {
                    spaces.refreshing = false;
                    if let Ok(state) = result
                        && spaces.generation == generation
                    {
                        spaces.set_state(Some(state), cx);
                    }
                });
            }
        }
    }

    fn set_state(&mut self, state: Option<HostingState>, cx: &mut Context<Self>) {
        let shown = |state: &Option<HostingState>| {
            state.as_ref().map(|state| {
                (
                    state.invite.clone(),
                    state.spaces.clone(),
                    state.devices.clone(),
                    state.group.clone(),
                    state.groups.clone(),
                    state.roles,
                )
            })
        };
        let changed = shown(&self.state) != shown(&state);
        self.state = state;
        self.read_at = cx.background_executor().now();
        if changed {
            cx.notify();
        }
    }

    pub(crate) fn act(
        &mut self,
        actions: Vec<SpaceAction>,
        cx: &mut Context<Self>,
    ) -> Task<Result<HostingState, String>> {
        self.run(actions.into_iter().map(HostingAction::Spaces).collect(), cx)
    }

    pub(crate) fn act_group(
        &mut self,
        action: GroupAction,
        cx: &mut Context<Self>,
    ) -> Task<Result<HostingState, String>> {
        self.act_hosting(HostingAction::Group(action), cx)
    }

    pub(crate) fn act_in_groups(
        &mut self,
        groups: &[String],
        action: GroupAction,
        cx: &mut Context<Self>,
    ) -> Task<Result<HostingState, String>> {
        let actions = if self.speaks_groups() {
            groups
                .iter()
                .map(|group| HostingAction::InGroup {
                    group: group.clone(),
                    action: action.clone(),
                })
                .collect()
        } else {
            vec![HostingAction::Group(action)]
        };
        self.run(actions, cx)
    }

    pub(crate) fn act_hosting(
        &mut self,
        action: HostingAction,
        cx: &mut Context<Self>,
    ) -> Task<Result<HostingState, String>> {
        self.run(vec![action], cx)
    }

    pub(super) fn run(
        &mut self,
        actions: Vec<HostingAction>,
        cx: &mut Context<Self>,
    ) -> Task<Result<HostingState, String>> {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        match &self.host {
            #[cfg(feature = "remote-hosting")]
            SpacesHost::Local if actions.iter().any(dials_out) => {
                let Some(handle) = cx
                    .try_global::<RemoteController>()
                    .and_then(RemoteController::hosting_handle)
                else {
                    return Task::ready(Err(ts!("not_hosting")));
                };
                let run = cx.background_spawn(async move {
                    let mut result = Err(String::new());
                    for action in actions {
                        result = handle.hosting(action).map_err(|error| error.message);
                        if result.is_err() {
                            break;
                        }
                    }
                    result
                });
                cx.spawn(async move |this, cx| {
                    let result = run.await;
                    let _ = this.update(cx, |spaces, cx| spaces.settle(generation, &result, cx));
                    result
                })
            }
            #[cfg(feature = "remote-hosting")]
            SpacesHost::Local => {
                let mut result = Err(String::new());
                for action in actions {
                    result = local_hosting(action, cx);
                    if result.is_err() {
                        break;
                    }
                }
                self.settle(generation, &result, cx);
                Task::ready(result)
            }
            SpacesHost::Remote(store) => {
                if !store
                    .upgrade()
                    .is_some_and(|store| store.read(cx).can_manage_host())
                {
                    return Task::ready(Err(ts!("detached")));
                }
                let store = store.clone();
                cx.spawn(async move |this, cx| {
                    let mut result = Err(String::new());
                    for action in actions {
                        result = match store.update(cx, |store, cx| store.hosting(action, cx)) {
                            Ok(task) => task.await,
                            Err(_) => Err(ts!("detached")),
                        };
                        if result.is_err() {
                            break;
                        }
                    }
                    let _ = this.update(cx, |spaces, cx| spaces.settle(generation, &result, cx));
                    result
                })
            }
        }
    }

    fn settle(
        &mut self,
        generation: u64,
        result: &Result<HostingState, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(state) if self.generation == generation => self.set_state(Some(state.clone()), cx),
            _ => self.refresh(cx),
        }
    }

    pub(crate) fn create(
        &mut self,
        name: String,
        share: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<Result<SpaceInfo, String>> {
        let created = self.act(vec![SpaceAction::Create { name }], cx);
        cx.spawn(async move |this, cx| {
            let state = created.await?;
            let space = state
                .spaces
                .into_iter()
                .find(|space| Some(&space.id) == state.created_space_id.as_ref())
                .ok_or_else(|| ts!("missing"))?;
            let Some(project_id) = share else {
                return Ok(space);
            };
            let shared = this
                .update(cx, |spaces, cx| {
                    spaces.act(
                        vec![SpaceAction::SetProjects {
                            id: space.id.clone(),
                            project_ids: vec![project_id],
                        }],
                        cx,
                    )
                })
                .map_err(|_| ts!("detached"))?;
            shared
                .await?
                .spaces
                .into_iter()
                .find(|shared| shared.id == space.id)
                .ok_or_else(|| ts!("missing"))
        })
    }

    pub(crate) fn toggle_project(
        &mut self,
        space_id: &str,
        project_id: &str,
        cx: &mut Context<Self>,
    ) -> Task<Result<HostingState, String>> {
        let Some(space) = self.space(space_id) else {
            return Task::ready(Err(ts!("missing")));
        };
        let mut project_ids = space.project_ids.clone();
        if let Some(index) = project_ids.iter().position(|id| id == project_id) {
            project_ids.remove(index);
        } else {
            project_ids.push(project_id.to_owned());
        }
        self.act(
            vec![SpaceAction::SetProjects {
                id: space_id.to_owned(),
                project_ids,
            }],
            cx,
        )
    }

    pub(crate) fn remove_member(
        &mut self,
        device_id: String,
        regenerate: bool,
        cx: &mut Context<Self>,
    ) -> Task<Result<HostingState, String>> {
        self.act(
            vec![SpaceAction::RemoveMember {
                device_id,
                regenerate_link: regenerate,
            }],
            cx,
        )
    }
}

#[cfg(feature = "remote-hosting")]
fn dials_out(action: &HostingAction) -> bool {
    matches!(
        action,
        HostingAction::Group(GroupAction::Join { .. })
            | HostingAction::InGroup {
                action: GroupAction::Leave,
                ..
            }
            | HostingAction::Link { .. }
    )
}

#[cfg(feature = "remote-hosting")]
fn local_hosting(action: HostingAction, cx: &App) -> Result<HostingState, String> {
    cx.try_global::<RemoteController>()
        .ok_or_else(|| ts!("not_hosting"))?
        .hosting(action)
}

#[derive(Default)]
struct Registry {
    #[cfg(feature = "remote-hosting")]
    local: Option<Entity<Spaces>>,
    remote: HashMap<EntityId, (Entity<Spaces>, Subscription)>,
}

impl Global for Registry {}

#[cfg(feature = "remote-hosting")]
pub(crate) fn local(cx: &mut App) -> Option<Entity<Spaces>> {
    if !cx.has_global::<RemoteController>() {
        return None;
    }
    if let Some(spaces) = cx.default_global::<Registry>().local.clone() {
        return Some(spaces);
    }
    let spaces = cx.new(|cx| Spaces::new(SpacesHost::Local, cx));
    cx.default_global::<Registry>().local = Some(spaces.clone());
    Some(spaces)
}

pub(crate) fn for_store(store: &Entity<WorkspaceStore>, cx: &mut App) -> Option<Entity<Spaces>> {
    if !store.read(cx).is_remote() {
        #[cfg(feature = "remote-hosting")]
        {
            let spaces = local(cx)?;
            spaces.update(cx, |spaces, cx| spaces.follow_projects(store, cx));
            return Some(spaces);
        }
        #[cfg(not(feature = "remote-hosting"))]
        return None;
    }
    if !store.read(cx).can_manage_host() {
        return None;
    }
    let id = store.entity_id();
    if let Some((spaces, _)) = cx.default_global::<Registry>().remote.get(&id) {
        return Some(spaces.clone());
    }
    let weak = store.downgrade();
    let spaces = cx.new(|cx| Spaces::new(SpacesHost::Remote(weak), cx));
    let observation = cx.observe(store, move |store, cx| {
        if !store.read(cx).can_manage_host()
            && let Some((spaces, _)) = cx.default_global::<Registry>().remote.remove(&id)
        {
            store.read(cx).follow_hosting(false);
            spaces.update(cx, |spaces, cx| {
                spaces.generation = spaces.generation.wrapping_add(1);
                spaces.set_state(None, cx);
            });
        }
    });
    cx.observe_release(store, move |_, cx| {
        cx.default_global::<Registry>().remote.remove(&id);
    })
    .detach();
    cx.default_global::<Registry>()
        .remote
        .insert(id, (spaces.clone(), observation));
    Some(spaces)
}

pub(super) fn unavailable(store: &Entity<WorkspaceStore>, cx: &App) -> AnyElement {
    crate::material::flat_note(unavailable_line(store, cx), false, cx).into_any_element()
}

pub(super) fn unavailable_line(store: &Entity<WorkspaceStore>, cx: &App) -> SharedString {
    let store = store.read(cx);
    if store.view_only() {
        tr!("machines.access.mark").into()
    } else {
        super::connection_detail(store, cx).into()
    }
}

#[derive(Default)]
pub(crate) struct SpacesObserver(Option<(Entity<Spaces>, Subscription)>);

impl SpacesObserver {
    pub(crate) fn watch<V: 'static>(
        &mut self,
        spaces: Option<&Entity<Spaces>>,
        cx: &mut Context<V>,
    ) {
        match spaces {
            Some(spaces) if self.watched() == Some(spaces) => {}
            Some(spaces) => {
                self.0 = Some((spaces.clone(), cx.observe(spaces, |_, _, cx| cx.notify())))
            }
            None => self.0 = None,
        }
    }

    pub(crate) fn watched(&self) -> Option<&Entity<Spaces>> {
        self.0.as_ref().map(|(spaces, _)| spaces)
    }
}

fn quoted(key: &str, name: &str) -> String {
    tr_s!(key, name = name)
}

#[derive(Clone)]
pub(crate) struct ShareTarget {
    pub spaces: Entity<Spaces>,
    pub host: HostKey,
    pub project_id: String,
    pub project_name: String,
}

pub(crate) fn share_items(menu: PopupMenu, target: &ShareTarget, cx: &App) -> PopupMenu {
    let mut menu = menu.separator();
    if target.spaces.read(cx).state.is_none() {
        menu = menu.menu_with_enable(ts!("share.loading"), gpui::NoAction, false);
    }
    for space in target.spaces.read(cx).spaces() {
        menu = menu.menu_with_check(
            quoted("spaces.share.to", &space.name),
            space.project_ids.contains(&target.project_id),
            ToggleShare {
                space_id: space.id.clone(),
                project_id: target.project_id.clone(),
            },
        );
    }
    menu.menu(
        ts!("share.new"),
        NewSpaceAndShare(target.host.clone(), target.project_id.clone()),
    )
}

fn dispatch_space(spaces: &Entity<Spaces>, action: SpaceAction, window: &mut Window, cx: &mut App) {
    let task = spaces.update(cx, |spaces, cx| spaces.act(vec![action], cx));
    report("spaces.failed", task, window, cx);
}

pub(crate) fn toggle_share(
    spaces: &Entity<Spaces>,
    action: &ToggleShare,
    window: &mut Window,
    cx: &mut App,
) {
    let task = spaces.update(cx, |spaces, cx| {
        spaces.toggle_project(&action.space_id, &action.project_id, cx)
    });
    report("spaces.failed", task, window, cx);
}

pub(crate) fn shared_badge(project_id: &str, names: &[String], cx: &App) -> impl IntoElement {
    let tooltip = ts!("share.badge", names = crate::i18n::join_list(names));
    let selector = format!("project-shared-{project_id}");
    div()
        .id(SharedString::from(selector.clone()))
        .dbg(selector)
        .flex_none()
        .child(Icon::empty().path("icons/users.svg").muted_fg(cx))
        .with_text_tooltip(tooltip)
}

type Created = Rc<dyn Fn(&SpaceInfo, &mut Window, &mut App)>;

pub(crate) fn open_create(
    spaces: Entity<Spaces>,
    share: Option<String>,
    on_created: impl Fn(&SpaceInfo, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let name = cx.new(|cx| InputState::new(window, cx).placeholder(t!("create.placeholder")));
    let disclosure = ts!(
        "create.disclosure",
        machine = spaces.read(cx).machine_name(cx)
    );
    let on_created: Created = Rc::new(on_created);
    let title = if share.is_some() {
        t!("create.share_title")
    } else {
        t!("create.title")
    }
    .into_owned();
    open_input_dialog(
        ("spaces-create", title, t!("create.action").into()),
        name,
        Some((
            Some("spaces-create"),
            Rc::new(move |compact, cx| {
                crate::typography::secondary(disclosure.clone(), compact, cx).into_any_element()
            }),
        )),
        move |typed, window, cx| {
            if typed.is_empty() {
                return false;
            }
            let task = spaces.update(cx, |spaces, cx| spaces.create(typed, share.clone(), cx));
            let on_created = on_created.clone();
            window
                .spawn(cx, async move |cx| {
                    let result = task.await;
                    let _ = cx.update(|window, cx| match result {
                        Ok(space) => on_created(&space, window, cx),
                        Err(error) => window.notify_error(t!("failed", error = error), cx),
                    });
                })
                .detach();
            true
        },
        window,
        cx,
    );
}

pub(crate) fn new_space_and_share(
    spaces: Entity<Spaces>,
    project_id: String,
    project_name: String,
    window: &mut Window,
    cx: &mut App,
) {
    let shown = spaces.clone();
    open_create(
        spaces,
        Some(project_id),
        move |space, window, cx| {
            open_shared(
                shown.clone(),
                space.id.clone(),
                project_name.clone(),
                window,
                cx,
            )
        },
        window,
        cx,
    );
}

fn open_shared(
    spaces: Entity<Spaces>,
    space_id: String,
    project_name: String,
    window: &mut Window,
    cx: &mut App,
) {
    window.open_dialog(cx, move |dialog, window, cx| {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let model = spaces.read(cx);
        let Some(space) = model.space(&space_id).cloned() else {
            return dialog;
        };
        let description = ts!("shared.description", project = project_name.clone());
        let title = quoted("spaces.shared.title", &space.name);
        dialog
            .title(title)
            .content(move |content, window, cx| {
                let reflow = crate::motion::reflow("space-shared-link", window, cx);
                content.child(link_block(
                    &space,
                    Some(description.clone()),
                    true,
                    None,
                    reflow,
                    compact,
                    window,
                    cx,
                ))
            })
            .footer(
                DialogActions::new().child(
                    Button::new("spaces-shared-done")
                        .primary()
                        .label(t!("done"))
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
            )
    });
}

fn copy_link(link: String, window: &mut Window, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(link));
    window.notify_info(t!("link.copied"), cx);
}

fn link_unavailable(space: &SpaceInfo) -> Option<SharedString> {
    if space.link.is_some() {
        return None;
    }
    Some(
        if space.link_dead {
            t!("link.dead")
        } else if !space.link_enabled {
            t!("link.paused")
        } else {
            t!("link.unavailable")
        }
        .into_owned()
        .into(),
    )
}

type Regenerate = Rc<dyn Fn(&mut Window, &mut App)>;

#[allow(clippy::too_many_arguments)]
fn link_block(
    space: &SpaceInfo,
    description: Option<String>,
    copy: bool,
    regenerate: Option<Regenerate>,
    reflow: crate::motion::reflow::Reflow,
    compact: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let regenerate_button = |regenerate: Regenerate| {
        Button::new(ss!("space-regenerate-{}", space.id))
            .label(t!("link.regenerate"))
            .on_click(move |_, window, cx| regenerate(window, cx))
    };
    let id = |part: &str| ss!("space-link-{part}-{}", space.id);
    let reason = crate::motion::shown(
        id("reason"),
        space
            .link
            .is_none()
            .then(|| link_unavailable(space).unwrap_or_default()),
        window,
        cx,
    )
    .map(|shown| {
        let color = crate::motion::step(
            id("reason-color"),
            if space.link_dead {
                cx.theme().danger_foreground
            } else {
                cx.theme().muted_foreground
            },
            window,
            cx,
        );
        let fix = crate::motion::shown(
            id("fix"),
            regenerate
                .clone()
                .filter(|_| space.link_dead && space.link.is_none())
                .map(|_| ()),
            window,
            cx,
        )
        .zip(regenerate.clone())
        .map(|(fix, regenerate)| {
            fix.fade(crate::material::outlined_action(
                regenerate_button(regenerate),
                compact,
                cx,
            ))
        });
        shown.fold(kids!(
            h_flex().w_full().gap_3().items_center().flex_wrap(),
            div()
                .flex_1()
                .min_w(px(160.))
                .text_secondary(compact, cx)
                .text_color(color)
                .child(shown.value.clone()),
            ..fix
        ))
    });
    let qr = crate::motion::shown(id("qr"), space.link.clone(), window, cx).map(|shown| {
        let link = shown.value.clone();
        let has_actions = copy || regenerate.is_some();
        let actions = h_flex()
            .gap_2()
            .flex_wrap()
            .child_if(copy, || {
                crate::material::outlined_action(
                    Button::new(ss!("space-copy-{}", space.id)),
                    compact,
                    cx,
                )
                .label(t!("link.copy"))
                .on_click(
                    clone_move!(link => move |_, window, cx| copy_link(link.clone(), window, cx)),
                )
            })
            .when_some(regenerate.clone(), |actions, regenerate| {
                actions.child(crate::material::quiet_action(
                    regenerate_button(regenerate),
                    compact,
                    cx,
                ))
            });
        let text = kids!(
            v_flex().w_full().grow_min().gap_3(),
            ..description.map(|text| crate::typography::secondary(text, compact, cx)),
            fade_mono(link.clone(), compact, cx),
            if has_actions => actions
        );
        shown.fold(
            super::qr::beside_qr(
                id("qr-code"),
                reflow,
                text,
                Some(&link),
                compact,
                window,
                cx,
            )
            .dbg("space-link"),
        )
    });
    kids!(v_flex().w_full(), ..reason, ..qr).into_any_element()
}

fn summary(space: &SpaceInfo) -> String {
    let mut parts = vec![
        crate::i18n::counted(
            "spaces.summary.project_one",
            "spaces.summary.projects",
            space.project_ids.len(),
        ),
        crate::i18n::counted(
            "spaces.summary.member_one",
            "spaces.summary.members",
            space.members.len(),
        ),
    ];
    let online = space
        .members
        .iter()
        .filter(|member| member.path.is_some())
        .count();
    if online > 0 {
        parts.push(ts!("summary.online", count = online));
    }
    parts.join(" · ")
}

pub(crate) type Resolve = fn(&Entity<WorkspaceStore>, &mut App) -> Option<Entity<Spaces>>;

pub(crate) use section::SpacesSection;

#[cfg(feature = "remote-hosting")]
pub(super) use machines::machine_links;

mod section {
    use super::*;
    use crate::icon::IconName;
    use crate::material::{
        flat_children, flat_labels, flat_note, flat_row, flat_section, outlined_action,
        quiet_action,
    };
    use crate::remote::access::stacking_row;
    use crate::scroll::ScrollableElement as _;
    use crate::settings_rows::ToggleRow;
    use crate::widgets::checkbox::Checkbox;
    use crate::widgets::choice::{Choice, ChoiceGroup};

    fn toggle_item(list: &mut Vec<String>, id: &str, chosen: bool) {
        if chosen {
            list.retain(|item| item != id);
        } else {
            list.push(id.to_owned());
        }
    }

    fn checked_menu<A: gpui::Action + Clone>(
        btn: Button,
        items: Vec<(String, bool, A)>,
    ) -> crate::widgets::menu::DropdownMenuPopover<Button> {
        use crate::widgets::menu::DropdownMenu as _;
        btn.dropdown_menu(move |mut menu, _, _| {
            for (label, checked, action) in &items {
                menu = menu.menu_with_check(label.clone(), *checked, action.clone());
            }
            menu
        })
    }
    use crate::widgets::menu::DropdownMenu as _;
    use gpui::StatefulInteractiveElement as _;

    crate::actions!(tcode_spaces => struct MoveMember { device_id: String, space_id: String });

    pub(crate) struct SpacesSection {
        store: Entity<WorkspaceStore>,
        resolve: Resolve,
        observer: SpacesObserver,
        opened: Option<Entity<SpaceDetail>>,
    }

    impl SpacesSection {
        pub(crate) fn new(store: Entity<WorkspaceStore>, resolve: Resolve) -> Self {
            Self {
                store,
                resolve,
                observer: SpacesObserver::default(),
                opened: None,
            }
        }

        fn opened(&self, space_id: &str, cx: &App) -> Option<Entity<SpaceDetail>> {
            self.opened
                .clone()
                .filter(|detail| detail.read(cx).space_id == space_id)
        }

        fn toggle(&mut self, space_id: String, cx: &mut Context<Self>) {
            if self.opened(&space_id, cx).is_some() {
                self.opened = None;
            } else {
                self.open(space_id, cx);
            }
            cx.notify();
        }

        fn open(&mut self, space_id: String, cx: &mut Context<Self>) {
            self.opened = (self.resolve)(&self.store, cx).map(|spaces| {
                cx.new(|cx| SpaceDetail {
                    _observe: cx.observe(&spaces, |_, _, cx| cx.notify()),
                    spaces,
                    space_id,
                })
            });
            cx.notify();
        }

        fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
            let Some(spaces) = (self.resolve)(&self.store, cx) else {
                return;
            };
            let section = cx.entity().downgrade();
            open_create(
                spaces,
                None,
                move |space, _, cx| {
                    let _ = section.update(cx, |section, cx| section.open(space.id.clone(), cx));
                },
                window,
                cx,
            );
        }

        fn space_row(
            &self,
            space: &SpaceInfo,
            compact: bool,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> AnyElement {
            let id = space.id.clone();
            let status = if space.link_dead {
                Some(t!("status.dead"))
            } else if !space.link_enabled {
                Some(t!("status.paused"))
            } else {
                None
            };
            let status = crate::motion::shown(
                ss!("space-status-{id}"),
                status.map(|label| SharedString::from(label.into_owned())),
                window,
                cx,
            )
            .map(|shown| shown.fade(crate::material::tag(shown.value.clone(), cx)));
            let title = kids!(
                h_flex().w_full().gap_1().items_center(),
                div().min_w_0().child(fade_text(space.name.clone())),
                ..status
            );
            let opened = self.opened(&id, cx);
            let row = kids!(
                crate::material::accessible_clickable(
                    flat_row(h_flex().items_center(), compact, cx),
                    ss!("space-row-{id}"),
                    gpui::Role::Button,
                    space.name.clone(),
                    cx,
                )
                .dbg(ss!("space-row-{id}"))
                .aria_expanded(opened.is_some())
                .cursor_pointer()
                .on_click(cx.listener(
                    clone_move!(id => move |section, _, _, cx| {
                        section.toggle(id.clone(), cx);
                    })
                )),
                flat_labels(title, Some(summary(space).into()), compact, cx),
                crate::widgets::Chevron::new(ss!("space-chevron-{id}"), opened.is_some())
            );
            let detail =
                crate::motion::shown(ss!("space-detail-{id}"), opened, window, cx).map(|shown| {
                    let detail = shown.value.clone();
                    shown.fold(flat_children(detail, cx))
                });
            kids!(v_flex().w_full(), row, ..detail).into_any_element()
        }
    }

    impl gpui::Render for SpacesSection {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let compact = crate::window_seam::window_is_compact(window, cx);
            let spaces = (self.resolve)(&self.store, cx);
            self.observer.watch(spaces.as_ref(), cx);
            let Some(spaces) = spaces else {
                return div()
                    .w_full()
                    .dbg("spaces-section")
                    .child(unavailable(&self.store, cx))
                    .into_any_element();
            };
            #[derive(Clone)]
            enum Row {
                Space(SpaceInfo),
                Loading,
            }
            let spaces = spaces.read(cx);
            let list = spaces
                .spaces()
                .iter()
                .map(|space| (ss!("space-{}", space.id), Row::Space(space.clone())))
                .chain(
                    (!spaces.loaded())
                        .then(|| (SharedString::from("spaces-loading"), Row::Loading)),
                )
                .collect::<Vec<_>>();
            let rows = crate::motion::keyed(
                "spaces-rows",
                list,
                window,
                cx,
                |_, row, window, cx| match row {
                    Row::Space(space) => self.space_row(space, compact, window, cx),
                    Row::Loading => flat_note(t!("share.loading"), compact, cx).into_any_element(),
                },
            )
            .render(v_flex().w_full());
            let new = outlined_action(Button::new_dbg("spaces-new"), compact, cx)
                .label(t!("new"))
                .on_click(cx.listener(|section, _, window, cx| section.create(window, cx)));
            flat_section(
                t!("machines.section"),
                vec![new.into_any_element()],
                vec![rows],
                cx,
            )
            .dbg("spaces-section")
            .into_any_element()
        }
    }

    pub(crate) struct SpacePermissions {
        spaces: Entity<Spaces>,
        space_id: String,
        _observe: Subscription,
    }

    pub(crate) struct SpaceDetail {
        spaces: Entity<Spaces>,
        space_id: String,
        _observe: Subscription,
    }

    impl SpacePermissions {
        fn on_set_policy(
            &mut self,
            action: &SetSpacePolicy,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            dispatch_space(
                &self.spaces,
                SpaceAction::SetPolicy {
                    id: action.space_id.clone(),
                    policy: action.policy.clone(),
                },
                window,
                cx,
            );
        }

        fn permissions_section(
            &self,
            space: &SpaceInfo,
            agents: &[AgentChoice],
            machine: &str,
            compact: bool,
            cx: &mut Context<Self>,
        ) -> AnyElement {
            use tcode_protocol::{AgentGrant, AgentScope, ModelGrant, SpaceApproval, SpacePolicy};
            let space_id = space.id.clone();
            let policy = space.policy.clone();
            let set = clone_move!(space_id => move |policy: SpacePolicy| SetSpacePolicy {
                space_id: space_id.clone(),
                policy,
            });
            let mut agent_rows: Vec<AnyElement> = Vec::new();
            match &policy.agents {
                AgentScope::Every => {
                    let chosen = SpacePolicy {
                        agents: AgentScope::Only(
                            agents.iter().map(AgentChoice::whole_grant).collect(),
                        ),
                        ..policy.clone()
                    };
                    let action = set(chosen);
                    agent_rows.push(
                        kids!(
                            stacking_row(compact, cx),
                            div()
                                .grow_min()
                                .text_secondary(compact, cx)
                                .child(tr!("space_policy.agents.every")),
                            outlined_action(
                                Button::new(ss!("space-agents-choose-{space_id}")),
                                compact,
                                cx
                            )
                            .label(tr!("space_policy.agents.choose"))
                            .on_click(move |_, window, cx| {
                                window.dispatch_action(Box::new(action.clone()), cx)
                            })
                        )
                        .into_any_element(),
                    );
                }
                AgentScope::Only(grants) => {
                    if agents.is_empty() {
                        agent_rows.push(
                            stacking_row(compact, cx)
                                .text_secondary(compact, cx)
                                .child(tr!("space_policy.agents.none_available", machine = machine))
                                .into_any_element(),
                        );
                    }
                    for choice in agents {
                        let grant = grants
                            .iter()
                            .find(|grant| grant.profile_id == choice.profile_id)
                            .cloned();
                        let with = |grant: Option<AgentGrant>| {
                            let mut grants: Vec<AgentGrant> = grants
                                .iter()
                                .filter(|other| other.profile_id != choice.profile_id)
                                .cloned()
                                .collect();
                            grants.extend(grant);
                            SpacePolicy {
                                agents: AgentScope::Only(grants),
                                ..policy.clone()
                            }
                        };
                        let on = with(Some(choice.whole_grant()));
                        let off = with(None);
                        let accessory = grant.as_ref().map(|grant| {
                            let (label, items): (String, Vec<(String, bool, SetSpacePolicy)>) =
                                if choice.acp_agents.is_empty() {
                                    let label = match &grant.models {
                                        ModelGrant::Every => {
                                            tr_s!("space_policy.models.every")
                                        }
                                        ModelGrant::Only(models) => {
                                            tr_s!("space_policy.models.some", count = models.len())
                                        }
                                    };
                                    let every = AgentGrant {
                                        models: ModelGrant::Every,
                                        ..grant.clone()
                                    };
                                    let mut items = vec![(
                                        tr_s!("space_policy.models.every"),
                                        grant.models == ModelGrant::Every,
                                        set(with(Some(every))),
                                    )];
                                    for (id, name) in &choice.models {
                                        let chosen = match &grant.models {
                                            ModelGrant::Every => false,
                                            ModelGrant::Only(models) => models.contains(id),
                                        };
                                        let mut models = match &grant.models {
                                            ModelGrant::Every => Vec::new(),
                                            ModelGrant::Only(models) => models.clone(),
                                        };
                                        toggle_item(&mut models, id, chosen);
                                        items.push((
                                            name.clone(),
                                            chosen,
                                            set(with(Some(AgentGrant {
                                                models: ModelGrant::Only(models),
                                                ..grant.clone()
                                            }))),
                                        ));
                                    }
                                    (label, items)
                                } else {
                                    let label = tr_s!(
                                        "space_policy.acp.some",
                                        count = grant.acp_agents.len()
                                    );
                                    let items = choice
                                        .acp_agents
                                        .iter()
                                        .map(|(id, name)| {
                                            let chosen = grant.acp_agents.contains(id);
                                            let mut acp_agents = grant.acp_agents.clone();
                                            toggle_item(&mut acp_agents, id, chosen);
                                            (
                                                name.clone(),
                                                chosen,
                                                set(with(Some(AgentGrant {
                                                    acp_agents,
                                                    ..grant.clone()
                                                }))),
                                            )
                                        })
                                        .collect();
                                    (label, items)
                                };
                            checked_menu(
                                Button::new(ss!("space-models-{space_id}-{}", choice.profile_id))
                                    .ghost_xs()
                                    .label(label),
                                items,
                            )
                            .into_any_element()
                        });
                        let (on, off) = (set(on), set(off));
                        agent_rows.push(
                            ToggleRow::new(
                                ss!("space-agent-{space_id}-{}", choice.profile_id),
                                choice.name.clone(),
                                grant.is_some(),
                                compact,
                                move |checked: &bool, window, cx| {
                                    let action = if *checked { on.clone() } else { off.clone() };
                                    window.dispatch_action(Box::new(action), cx);
                                },
                            )
                            .flat()
                            .accessory(accessory)
                            .when(!policy.allows_provider(choice.provider), |row| {
                                row.description(tr!("space_policy.agents.blocked"))
                            })
                            .into_any_element(),
                        );
                    }
                }
            }

            let approvals = [
                (SpaceApproval::Any, "any"),
                (SpaceApproval::NoUnrestricted, "no_unrestricted"),
                (SpaceApproval::ReviewedOnly, "reviewed_only"),
            ];
            let choices = approvals.into_iter().map(|(approval, name)| {
                let action = set(SpacePolicy {
                    approval,
                    ..policy.clone()
                });
                Choice::new(
                    ss!("space-approval-{space_id}-{name}"),
                    tr_s!(&format!("space_policy.approval.{name}")),
                )
                .selected(policy.approval == approval)
                .on_select(move |window, cx| window.dispatch_action(Box::new(action.clone()), cx))
            });
            let approval_row = kids!(
                stacking_row(compact, cx),
                flat_labels(
                    tr!("space_policy.approval.title"),
                    (policy.approval == SpaceApproval::ReviewedOnly)
                        .then(|| { tr!("space_policy.approval.reviewed_only_description").into() }),
                    compact,
                    cx,
                ),
                ChoiceGroup::new(ss!("space-approval-{space_id}"))
                    .outlined()
                    .compact(compact)
                    .flex_none()
                    .aria_label(tr!("space_policy.approval.title"))
                    .choices(choices)
            )
            .into_any_element();

            type Field = fn(&mut SpacePolicy) -> &mut bool;
            let switches: [(&str, &str, Field); 5] = [
                ("terminals", "terminals", |p| &mut p.terminals),
                ("git-remote", "git_remote", |p| &mut p.git_remote),
                ("preview", "preview", |p| &mut p.preview),
                ("computer-use", "computer_use", |p| &mut p.computer_use),
                ("editor", "editor", |p| &mut p.editor),
            ];
            let switch_rows = switches
                .into_iter()
                .map(|(id, key, field)| {
                    let mut next = policy.clone();
                    let checked = *field(&mut next);
                    *field(&mut next) = !checked;
                    let action = set(next);
                    ToggleRow::new(
                        ss!("space-{id}-{space_id}"),
                        tr!(&format!("space_policy.{key}.title")),
                        checked,
                        compact,
                        move |_: &bool, window, cx| {
                            window.dispatch_action(Box::new(action.clone()), cx)
                        },
                    )
                    .flat()
                    .description(tr!(
                        &format!("space_policy.{key}.description"),
                        machine = machine
                    ))
                    .into_any_element()
                })
                .collect();

            kids!(
                v_flex().w_full().gap(crate::material::section_gap(cx)),
                flat_section(tr!("space_policy.agents.title"), Vec::new(), agent_rows, cx),
                flat_section(
                    tr!("space_policy.approval.section"),
                    Vec::new(),
                    vec![approval_row],
                    cx
                ),
                flat_section(tr!("space_policy.reach.title"), Vec::new(), switch_rows, cx)
            )
            .into_any_element()
        }
    }

    impl gpui::Render for SpacePermissions {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let compact = crate::window_seam::window_is_compact(window, cx);
            let model = self.spaces.read(cx);
            let Some(space) = model.space(&self.space_id).cloned() else {
                return crate::typography::secondary(t!("missing"), compact, cx).into_any_element();
            };
            let machine = model.machine_name(cx);
            let agents = model.agent_choices(cx);
            on_actions!(
                div()
                    .id("space-permissions")
                    .size_full()
                    .overflow_y_scroll_area(),
                cx => Self::on_set_policy
            )
            .child(self.permissions_section(&space, &agents, &machine, compact, cx))
            .into_any_element()
        }
    }

    fn open_permissions(
        spaces: Entity<Spaces>,
        space: &SpaceInfo,
        window: &mut Window,
        cx: &mut App,
    ) {
        let title = tr_s!("space_policy.of", name = space.name.as_str());
        let body = cx.new(|cx| SpacePermissions {
            _observe: cx.observe(&spaces, |_, _, cx| cx.notify()),
            spaces,
            space_id: space.id.clone(),
        });
        window.open_entity_dialog(cx, body, move |dialog, _, _, _| {
            dialog.title(title.clone()).wide().sheet()
        });
    }

    impl SpaceDetail {
        fn act(&self, action: SpaceAction, window: &mut Window, cx: &mut App) {
            dispatch_space(&self.spaces, action, window, cx);
        }

        fn on_toggle_share(
            &mut self,
            action: &ToggleShare,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            toggle_share(&self.spaces, action, window, cx);
        }

        fn on_move_member(
            &mut self,
            action: &MoveMember,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            self.act(
                SpaceAction::MoveMember {
                    device_id: action.device_id.clone(),
                    space_id: action.space_id.clone(),
                },
                window,
                cx,
            );
        }

        fn link_section(
            &self,
            space: &SpaceInfo,
            compact: bool,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> AnyElement {
            let id = space.id.clone();
            let regenerate: Regenerate = Rc::new({
                let (spaces, id) = (self.spaces.clone(), id.clone());
                move |window, cx| {
                    dispatch_space(
                        &spaces,
                        SpaceAction::RegenerateLink { id: id.clone() },
                        window,
                        cx,
                    );
                }
            });
            let reflow = crate::motion::reflow("space-dialog-link", window, cx);
            let link = link_block(
                space,
                None,
                true,
                Some(regenerate),
                reflow,
                compact,
                window,
                cx,
            );
            kids!(
                v_flex().w_full(),
                flat_row(v_flex(), compact, cx).child(link),
                ToggleRow::new(
                    ss!("space-link-enabled-{id}"),
                    t!("link.enabled"),
                    space.link_enabled,
                    compact,
                    cx.listener(move |dialog, enabled: &bool, window, cx| {
                        dialog.act(
                            SpaceAction::SetLinkEnabled {
                                id: id.clone(),
                                enabled: *enabled,
                            },
                            window,
                            cx,
                        );
                    }),
                )
                .flat()
            )
            .into_any_element()
        }

        fn projects_section(
            &self,
            space: &SpaceInfo,
            projects: Option<&[Project]>,
            machine: &str,
            compact: bool,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> AnyElement {
            let space_id = space.id.clone();
            let chip = |project_id: &String, cx: &mut Context<Self>| {
                let known = projects.map(|projects| {
                    projects
                        .iter()
                        .find(|project| &project.id == project_id)
                        .map(|project| project.name.clone())
                });
                let (label, removed) = match known {
                    Some(Some(name)) => (name, false),
                    Some(None) => (ts!("projects.removed"), true),
                    None => (ts!("projects.unknown", machine = machine), false),
                };
                let action = ToggleShare {
                    space_id: space.id.clone(),
                    project_id: project_id.clone(),
                };
                let foreground = if removed {
                    cx.theme().muted_foreground
                } else {
                    cx.theme().foreground
                };
                div()
                    .pr_2()
                    .pb_2()
                    .child(
                        crate::material::semantic_chip(
                            label.clone(),
                            cx.theme().secondary,
                            foreground,
                            cx,
                        )
                        .flex()
                        .items_center()
                        .gap_xs(cx)
                        .when(removed, |chip| chip.italic())
                        .child(
                            Button::new(ss!("space-unshare-{space_id}-{project_id}"))
                                .ghost_xs()
                                .icon(IconName::Close)
                                .aria_label(t!("projects.remove", name = label))
                                .on_click(cx.listener(move |dialog, _, window, cx| {
                                    dialog.on_toggle_share(&action, window, cx);
                                })),
                        ),
                    )
                    .into_any_element()
            };
            let shared = if space.project_ids.is_empty() {
                vec![(SharedString::from("space-projects-empty"), None)]
            } else {
                vec![(
                    SharedString::from("space-projects"),
                    Some(space.project_ids.clone()),
                )]
            };
            let shared = crate::motion::keyed(
                ss!("space-projects-{space_id}"),
                shared,
                window,
                cx,
                |_, project_ids, window, cx| match project_ids {
                    None => div()
                        .pb_2()
                        .text_secondary(compact, cx)
                        .child(t!("projects.empty"))
                        .into_any_element(),
                    Some(project_ids) => {
                        let chips = project_ids.iter().map(|project_id| {
                            (SharedString::from(project_id.clone()), project_id.clone())
                        });
                        crate::motion::keyed_across(
                            ss!("space-project-chips-{space_id}"),
                            chips,
                            window,
                            cx,
                            |_, project_id, _, cx| chip(project_id, cx),
                        )
                        .render(h_flex().w_full().flex_wrap())
                    }
                },
            );
            let options: Vec<(String, bool, ToggleShare)> = projects
                .unwrap_or_default()
                .iter()
                .map(|project| {
                    (
                        project.name.clone(),
                        space.project_ids.contains(&project.id),
                        ToggleShare {
                            space_id: space_id.clone(),
                            project_id: project.id.clone(),
                        },
                    )
                })
                .collect();
            let add = checked_menu(
                outlined_action(
                    Button::new(ss!("space-add-project-{space_id}")),
                    compact,
                    cx,
                )
                .icon(IconName::Plus)
                .label(t!("projects.add"))
                .disabled(options.is_empty()),
                options,
            );
            let (spaces, hidden_id, hidden) = (
                self.spaces.clone(),
                space.id.clone(),
                space.hidden_from_threads,
            );
            kids!(
                v_flex().w_full(),
                kids!(
                    flat_row(v_flex(), compact, cx),
                    kids!(
                        h_flex().w_full().items_center(),
                        flat_labels(t!("projects.title"), None, compact, cx),
                        add
                    ),
                    shared.render(v_flex().w_full().mb(gpui::rems(-0.5)))
                ),
                ToggleRow::new(
                    ss!("space-hidden-from-threads-{space_id}"),
                    t!("projects.hide_from_threads"),
                    hidden,
                    compact,
                    move |hidden: &bool, window, cx| {
                        dispatch_space(
                            &spaces,
                            SpaceAction::SetHiddenFromThreads {
                                id: hidden_id.clone(),
                                hidden: *hidden,
                            },
                            window,
                            cx,
                        )
                    },
                )
                .flat()
            )
            .into_any_element()
        }

        fn members_section(
            &self,
            space: &SpaceInfo,
            others: &[(String, String)],
            compact: bool,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> AnyElement {
            let members = if space.members.is_empty() {
                vec![(SharedString::from("space-members-empty"), None)]
            } else {
                space
                    .members
                    .iter()
                    .map(|member| (ss!("member-{}", member.id), Some(member.clone())))
                    .collect()
            };
            let reflow = crate::motion::reflow(ss!("space-members-{}", space.id), window, cx);
            let rows = crate::motion::keyed(
                ss!("space-members-{}", space.id),
                members,
                window,
                cx,
                |_, member, window, cx| {
                    let Some(member) = member else {
                        return div()
                            .text_secondary(compact, cx)
                            .child(t!("members.empty"))
                            .into_any_element();
                    };
                    let status_color = crate::motion::step(
                        (ss!("member-status-{}", member.id), "color"),
                        match &member.path {
                            Some(_) => cx.theme().success_foreground,
                            None => cx.theme().muted_foreground,
                        },
                        window,
                        cx,
                    );
                    let path = crate::motion::cross_fade(
                        ss!("member-path-{}", member.id),
                        super::super::path_label(member.path.as_ref()),
                        window,
                        cx,
                        move |label, _, cx| {
                            div()
                                .text_secondary(compact, cx)
                                .text_color(status_color)
                                .child(fade_text(label.clone()))
                                .into_any_element()
                        },
                    );
                    let move_to = (!others.is_empty()).then(|| {
                        let device_id = member.id.clone();
                        let others = others.to_vec();
                        quiet_action(Button::new(ss!("member-move-{}", member.id)), compact, cx)
                            .label(t!("members.move"))
                            .dropdown_menu(move |mut menu, _, _| {
                                for (space_id, name) in &others {
                                    menu = menu.menu(
                                        name.clone(),
                                        MoveMember {
                                            device_id: device_id.clone(),
                                            space_id: space_id.clone(),
                                        },
                                    );
                                }
                                menu
                            })
                    });
                    let space_name = space.name.clone();
                    let (member_id, member_name) = (member.id.clone(), member.name.clone());
                    let controls = kids!(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .when(compact, |controls| controls.w_full()),
                        div()
                            .flex_none()
                            .when(compact, |status| status.flex_1())
                            .child(path),
                        ..move_to,
                        quiet_action(
                            Button::new_dbg(ss!("member-remove-{}", member.id))
                                .label(t!("members.remove")),
                            compact,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |dialog, _, window, cx| {
                                open_remove_member(
                                    dialog.spaces.clone(),
                                    space_name.clone(),
                                    member_id.clone(),
                                    member_name.clone(),
                                    window,
                                    cx,
                                );
                            }
                        ))
                    );
                    let name = div()
                        .grow_min()
                        .text_body(compact, cx)
                        .overflow_hidden()
                        .child(fade_text(super::super::device_label(
                            &member.name,
                            member.platform.as_deref(),
                        )));
                    kids!(
                        if compact {
                            v_flex().w_full().items_start()
                        } else {
                            h_flex().w_full().items_center()
                        }
                        .gap(px(10.)),
                        name,
                        reflow.part(format!("controls-{}", member.id), controls)
                    )
                    .into_any_element()
                },
            )
            .render(v_flex().w_full());
            kids!(
                flat_row(v_flex(), compact, cx),
                flat_labels(t!("members.title"), None, compact, cx),
                reflow.render(rows)
            )
            .into_any_element()
        }
    }

    impl gpui::Render for SpaceDetail {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let compact = crate::window_seam::window_is_compact(window, cx);
            let model = self.spaces.read(cx);
            let Some(space) = model.space(&self.space_id).cloned() else {
                return crate::typography::secondary(t!("missing"), compact, cx).into_any_element();
            };
            let machine = model.machine_name(cx);
            let projects = model.projects(cx);
            let others: Vec<(String, String)> = model
                .spaces()
                .iter()
                .filter(|other| other.id != space.id)
                .map(|other| (other.id.clone(), other.name.clone()))
                .collect();
            on_actions!(
                v_flex().w_full(), cx =>
                Self::on_toggle_share, Self::on_move_member
            )
            .child(self.link_section(&space, compact, window, cx))
            .child(self.projects_section(
                &space,
                projects.as_deref(),
                &machine,
                compact,
                window,
                cx,
            ))
            .child(self.members_section(&space, &others, compact, window, cx))
            .child(self.permissions_row(&space, compact, cx))
            .child(self.space_actions(&space, compact, cx))
            .dbg("space-detail")
            .into_any_element()
        }
    }

    impl SpaceDetail {
        fn permissions_row(&self, space: &SpaceInfo, compact: bool, cx: &App) -> AnyElement {
            use tcode_protocol::{AgentScope, SpaceApproval};
            let agents = match &space.policy.agents {
                AgentScope::Every => tr_s!("space_policy.agents.all"),
                AgentScope::Only(grants) => {
                    tr_s!("space_policy.agents.some", count = grants.len())
                }
            };
            let approval = match space.policy.approval {
                SpaceApproval::Any => tr_s!("space_policy.approval.any"),
                SpaceApproval::NoUnrestricted => tr_s!("space_policy.approval.no_unrestricted"),
                SpaceApproval::ReviewedOnly => tr_s!("space_policy.approval.reviewed_only"),
            };
            let title = tr_s!("space_policy.row");
            let (spaces, opened) = (self.spaces.clone(), space.clone());
            kids!(
                crate::material::accessible_clickable(
                    flat_row(h_flex().items_center(), compact, cx),
                    ss!("space-permissions-{}", space.id),
                    gpui::Role::Button,
                    SharedString::from(title.clone()),
                    cx,
                )
                .dbg(ss!("space-permissions-{}", space.id))
                .cursor_pointer()
                .on_click(move |_, window, cx| open_permissions(
                    spaces.clone(),
                    &opened,
                    window,
                    cx
                )),
                flat_labels(
                    title,
                    Some(format!("{agents} · {approval}").into()),
                    compact,
                    cx
                ),
                Icon::new(IconName::ChevronRight).muted_fg(cx)
            )
            .into_any_element()
        }

        fn space_actions(&self, space: &SpaceInfo, compact: bool, cx: &App) -> AnyElement {
            let (spaces, renamed) = (self.spaces.clone(), space.clone());
            let rename = quiet_action(
                Button::new_dbg(ss!("space-rename-{}", space.id)).label(t!("rename")),
                compact,
                cx,
            )
            .on_click(move |_, window, cx| open_rename(spaces.clone(), &renamed, window, cx));
            let (spaces, deleted) = (self.spaces.clone(), space.clone());
            let delete = outlined_action(
                Button::new_dbg(ss!("space-delete-{}", space.id)),
                compact,
                cx,
            )
            .text_color(cx.theme().danger_foreground)
            .label(t!("delete"))
            .on_click(move |_, window, cx| confirm_delete(spaces.clone(), &deleted, window, cx));
            kids!(
                flat_row(h_flex().items_center().justify_end(), compact, cx),
                rename,
                delete
            )
            .into_any_element()
        }
    }

    fn open_rename(spaces: Entity<Spaces>, space: &SpaceInfo, window: &mut Window, cx: &mut App) {
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("create.placeholder"))
                .default_value(space.name.clone())
        });
        let id = space.id.clone();
        open_input_dialog(
            (
                "spaces-rename",
                ts!("rename_title"),
                t!("rename_action").into(),
            ),
            name,
            None,
            move |typed, window, cx| {
                if typed.is_empty() {
                    return false;
                }
                dispatch_space(
                    &spaces,
                    SpaceAction::Rename {
                        id: id.clone(),
                        name: typed,
                    },
                    window,
                    cx,
                );
                true
            },
            window,
            cx,
        );
    }

    fn confirm_delete(
        spaces: Entity<Spaces>,
        space: &SpaceInfo,
        window: &mut Window,
        cx: &mut App,
    ) {
        let id = space.id.clone();
        let name = space.name.clone();
        let description = if space.members.is_empty() {
            t!("delete_description_empty")
        } else {
            t!(
                "delete_description",
                machine = spaces.read(cx).machine_name(cx)
            )
        };
        super::super::confirm_destructive(
            quoted("spaces.delete_title", &name),
            description.into_owned(),
            ts!("delete_action"),
            move |window, cx| {
                dispatch_space(&spaces, SpaceAction::Delete { id: id.clone() }, window, cx);
            },
            window,
            cx,
        );
    }

    pub(crate) fn open_remove_member(
        spaces: Entity<Spaces>,
        space_name: String,
        device_id: String,
        device_name: String,
        window: &mut Window,
        cx: &mut App,
    ) {
        let regenerate = Rc::new(std::cell::Cell::new(true));
        let description = ts!(
            "members.remove_description",
            machine = spaces.read(cx).machine_name(cx)
        );
        window.open_dialog(cx, move |dialog, _, _| {
            let checked = regenerate.get();
            let toggle = regenerate.clone();
            let confirm = regenerate.clone();
            let spaces = spaces.clone();
            let device_id = device_id.clone();
            let description = description.clone();
            dialog
                .close_button(false)
                .title(ts!(
                    "members.remove_title",
                    name = device_name.clone(),
                    space = space_name.clone()
                ))
                .content(move |content, window, cx| {
                    let compact = crate::window_seam::window_is_compact(window, cx);
                    content.child(kids!(
                        v_flex().gap_3().dbg("spaces-remove-member"),
                        crate::typography::secondary(description.clone(), compact, cx,),
                        Checkbox::new("spaces-remove-regenerate")
                            .label(t!("members.regenerate"))
                            .checked(checked)
                            .on_click(clone_move!(toggle => move |checked: &bool, window, _| {
                                toggle.set(*checked);
                                window.refresh();
                            }))
                    ))
                })
                .footer(DialogActions::cancel_primary(
                    "spaces-remove-cancel",
                    t!("cancel"),
                    Button::new_dbg("spaces-remove-ok")
                        .danger()
                        .label(t!("members.remove"))
                        .on_click(move |_, window, cx| {
                            let task = spaces.update(cx, |spaces, cx| {
                                spaces.remove_member(device_id.clone(), confirm.get(), cx)
                            });
                            report("spaces.failed", task, window, cx);
                            window.close_dialog(cx);
                        }),
                ))
        });
    }
}

#[cfg(feature = "remote-hosting")]
mod machines {
    use super::*;
    use crate::icon::IconName;

    pub(in crate::remote) fn machine_links<V: 'static>(
        spaces: &Entity<Spaces>,
        motion: &crate::motion::owned::Owned,
        open_qr: Option<&str>,
        toggle_qr: fn(&mut V, String, &mut Context<V>),
        compact: bool,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Option<AnyElement> {
        let model = spaces.read(cx);
        let list = model.spaces().to_vec();
        if list.is_empty() {
            return None;
        }
        let mut rows = Vec::new();
        for space in list {
            let id = space.id.clone();
            let open = open_qr == Some(id.as_str()) && space.link.is_some();
            let (status, color) = match link_unavailable(&space) {
                None => (summary(&space).into(), cx.theme().muted_foreground),
                Some(reason) if space.link_dead => (reason, cx.theme().danger_foreground),
                Some(reason) => (reason, cx.theme().muted_foreground),
            };
            let status = crate::motion::cross_fade(
                ss!("machine-space-status-{id}"),
                (status, color),
                window,
                cx,
                move |(status, color), _, cx| {
                    div()
                        .text_secondary(compact, cx)
                        .text_color(*color)
                        .child(status.clone())
                        .into_any_element()
                },
            );
            #[derive(Clone)]
            enum Control {
                Qr,
                Copy(String),
                Fix(bool),
            }
            let mut items: Vec<(SharedString, Control)> = Vec::new();
            if let Some(link) = space.link.clone() {
                items.push(("qr".into(), Control::Qr));
                items.push(("copy".into(), Control::Copy(link)));
            } else if space.link_dead || !space.link_enabled {
                items.push(("fix".into(), Control::Fix(space.link_dead)));
            }
            let controls = crate::motion::keyed_across(
                ss!("machine-space-controls-{id}"),
                items,
                window,
                cx,
                |_, control, _, cx| {
                    let button = match control {
                        Control::Qr => {
                            let toggle_id = id.clone();
                            Button::new(ss!("machine-space-qr-{id}"))
                                .ghost_outline_compact()
                                .label(t_if!(open, "machines.hide_qr", "machines.show_qr"))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    toggle_qr(view, toggle_id.clone(), cx)
                                }))
                        }
                        Control::Copy(link) => {
                            let link = link.clone();
                            Button::new(ss!("machine-space-copy-{id}"))
                                .ghost_outline_compact()
                                .icon(IconName::Copy)
                                .aria_tooltip(t!("link.copy"))
                                .on_click(move |_, window, cx| copy_link(link.clone(), window, cx))
                        }
                        Control::Fix(dead) => {
                            let action = if *dead {
                                SpaceAction::RegenerateLink { id: id.clone() }
                            } else {
                                SpaceAction::SetLinkEnabled {
                                    id: id.clone(),
                                    enabled: true,
                                }
                            };
                            let spaces = spaces.clone();
                            Button::new(ss!("machine-space-fix-{id}"))
                                .ghost_outline_compact()
                                .label(t_if!(*dead, "link.regenerate", "machines.resume"))
                                .on_click(move |_, window, cx| {
                                    dispatch_space(&spaces, action.clone(), window, cx);
                                })
                        }
                    };
                    div().flex_none().pl_2().child(button).into_any_element()
                },
            )
            .render(h_flex().flex_none().items_center());
            let line = kids!(
                crate::material::group_row(cx).dbg(format!("machine-space-{id}")),
                kids!(
                    v_flex().grow_min().gap_xxs(cx),
                    div()
                        .text_title(cx)
                        .overflow_hidden()
                        .child(fade_text(space.name.clone())),
                    status
                ),
                controls
            );
            let qr = crate::motion::shown_if(ss!("machine-space-qr-{id}"), open, window, cx).map(
                |shown| {
                    shown.fold(
                        div()
                            .px(px(crate::material::CARD_INSET))
                            .pb(px(crate::material::CARD_INSET))
                            .child(link_block(
                                &space,
                                None,
                                false,
                                None,
                                motion.reflow_in(
                                    format!("machine-space-link-{id}"),
                                    u64::from(compact),
                                    window,
                                    cx,
                                ),
                                compact,
                                window,
                                cx,
                            )),
                    )
                },
            );
            rows.push(kids!(v_flex().w_full(), line, ..qr).into_any_element());
        }
        Some(
            crate::settings_rows::settings_group(t!("machines.section"), rows, cx)
                .dbg("hosts-spaces")
                .into_any_element(),
        )
    }
}

#[cfg(all(test, feature = "remote-hosting"))]
mod tests {
    use super::*;
    use gpui::{BorrowAppContext as _, Render, TestAppContext, VisualTestContext, px};
    use tcode_traverse::DeviceIdentity;

    struct Probe(Entity<SpacesSection>);

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            v_flex().size_full().child(self.0.clone())
        }
    }

    fn draw(cx: &mut VisualTestContext) {
        crate::test_frames::draw_settled(cx);
    }

    fn click(selector: String, cx: &mut VisualTestContext) {
        crate::test_frames::click_draw(cx, selector.leak());
        draw(cx);
    }

    #[gpui::test]
    fn a_late_hosting_event_leaves_a_change_made_since(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        cx.executor().allow_parking();
        let root = crate::store::tests::scratch_root("spaces-late-event");
        let (controller, _mux, _link, _rx, _tx) =
            crate::test_client::remote_controller(&root, Some("Studio"));
        let spaces = cx.update(|cx| {
            cx.set_global(controller);
            local(cx).expect("hosting")
        });
        let events = cx.update(|cx| {
            cx.global::<crate::remote::RemoteController>()
                .hosting_events()
                .unwrap()
        });
        let act = |action, cx: &mut TestAppContext| {
            cx.update(|cx| {
                cx.global::<crate::remote::RemoteController>()
                    .hosting(HostingAction::Spaces(action))
                    .unwrap()
            })
        };
        act(
            SpaceAction::Create {
                name: "Design".into(),
            },
            cx,
        );
        let late = smol::block_on(events.recv()).unwrap();
        let id = late.spaces[0].id.clone();
        act(SpaceAction::Delete { id }, cx);

        cx.run_until_parked();
        assert!(spaces.read_with(cx, |spaces, _| spaces.spaces().is_empty()));
        cx.update(|cx| {
            cx.update_global::<crate::remote::RemoteController, _>(|controller, _| {
                controller.stop_hosting()
            })
        });
        let _ = std::fs::remove_dir_all(root);
    }

    #[gpui::test]
    fn removing_a_member_regenerates_the_link_by_default(cx: &mut TestAppContext) {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        crate::settings::apply_locale(Some(crate::LANGUAGE_ENGLISH));
        cx.update(crate::test_client::init);
        cx.executor().allow_parking();
        let root = crate::store::tests::scratch_root("spaces-remove");
        let member_dir = root.join("member");
        std::fs::create_dir_all(&member_dir).unwrap();
        let (controller, _mux, link, _rx, _tx) =
            crate::test_client::remote_controller(&root, Some("Studio"));
        let created = controller
            .hosting(HostingAction::Spaces(SpaceAction::Create {
                name: "Design".into(),
            }))
            .unwrap();
        let space_id = created.created_space_id.unwrap();
        let joined_by = created
            .spaces
            .into_iter()
            .find(|space| space.id == space_id)
            .and_then(|space| space.link)
            .unwrap();
        let invite = tcode_client::pairing::parse_pair_url(&joined_by).unwrap();
        let device = DeviceIdentity::load_or_create(&member_dir).unwrap();
        device.set_details("Phone".into(), None);
        tcode_traverse::pair_blocking(&invite, Some(std::net::Ipv4Addr::LOCALHOST.into()), &device)
            .unwrap();
        let member_id = device.endpoint_id().to_string();
        cx.update(|cx| cx.set_global(controller));
        let (_, cx) = cx.add_window_view(|window, cx| {
            let store = cx.new(|cx| {
                WorkspaceStore::new_attached(
                    link,
                    crate::store::WorkspaceAttachment::Local,
                    None,
                    None,
                    cx,
                )
            });
            let section = cx.new(|_| SpacesSection::new(store, for_store));
            let probe = cx.new(|_| Probe(section));
            gpui_base::Root::new(probe, window, cx)
        });
        cx.simulate_resize(gpui::size(px(900.), px(1400.)));
        draw(cx);

        click(format!("space-row-{space_id}"), cx);
        click(format!("member-remove-{member_id}"), cx);
        click("spaces-remove-ok".into(), cx);

        let (devices, link) = cx.read(|cx| {
            let controller = cx.global::<crate::remote::RemoteController>();
            (
                controller.devices(),
                controller.hosting(HostingAction::State).unwrap(),
            )
        });
        assert!(
            devices.iter().all(|device| device.id != member_id),
            "the member is unpaired"
        );
        let link = link.spaces[0]
            .link
            .clone()
            .expect("the space still has a link");
        assert_ne!(
            tcode_client::pairing::parse_pair_url(&link).unwrap().secret,
            invite.secret,
            "the link the member joined by is retired"
        );
        assert_eq!(
            tcode_traverse::pair_blocking(
                &invite,
                Some(std::net::Ipv4Addr::LOCALHOST.into()),
                &device
            ),
            Err(tcode_traverse::PairError::Invalid)
        );
        cx.update(|_, cx| {
            cx.update_global::<crate::remote::RemoteController, _>(|controller, _| {
                controller.stop_hosting()
            });
        });
        let _ = std::fs::remove_dir_all(root);
    }
}
