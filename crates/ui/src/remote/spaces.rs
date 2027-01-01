use crate::motion::Instant;
use crate::ui_prelude::*;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::session::{ModelId, Subscription, Task, WeakModel};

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
    Remote(WeakModel<WorkspaceStore>),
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
    projects_from: Option<(ModelId, Subscription)>,
    #[cfg(feature = "remote-hosting")]
    local_store: Option<WeakModel<WorkspaceStore>>,
    #[cfg(feature = "remote-hosting")]
    _events: Option<smol::Task<()>>,
    _follow: Option<Subscription>,
}

impl Spaces {
    fn new(host: SpacesHost, cx: &mut ModelCx<Self>) -> Self {
        #[cfg(feature = "remote-hosting")]
        let mut local_events = None;
        let (follow, state) = match &host {
            #[cfg(feature = "remote-hosting")]
            SpacesHost::Local => {
                local_events = cx
                    .try_global::<RemoteController>()
                    .and_then(RemoteController::hosting_events)
                    .map(|events| {
                        cx.spawn(async move |this, cx| {
                            while events.recv().await.is_ok() {
                                if this.update(cx, |spaces, cx| spaces.refresh(cx)).is_err() {
                                    return;
                                }
                            }
                            let _ = this.update(cx, |spaces, cx| {
                                spaces.set_state(None, cx);
                                let this = cx.owner_id();
                                let registry = cx.default_global::<Registry>();
                                if registry
                                    .local
                                    .as_ref()
                                    .is_some_and(|local| local.id() == this)
                                {
                                    registry.local = None;
                                }
                            });
                        })
                    });
                (None, local_hosting(HostingAction::State, cx).ok())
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
            read_at: cx.clock().now(),
            generation: 0,
            refreshing: false,
            #[cfg(feature = "remote-hosting")]
            local_projects: None,
            #[cfg(feature = "remote-hosting")]
            projects_from: None,
            #[cfg(feature = "remote-hosting")]
            local_store: None,
            #[cfg(feature = "remote-hosting")]
            _events: local_events,
            _follow: follow,
        }
    }

    pub(crate) fn machine_name(&self, cx: &ClientUi) -> String {
        let name = match &self.host {
            #[cfg(feature = "remote-hosting")]
            SpacesHost::Local => super::local_machine_name(cx),
            SpacesHost::Remote(store) => store.upgrade().and_then(|store| {
                let store = store.read(cx);
                match store.remote_host_name() {
                    Some(name) => Some(name.to_owned()),
                    None => super::local_machine_name(cx),
                }
            }),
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

    pub(crate) fn in_group(&self, id: &str) -> Option<&GroupInfo> {
        self.groups().iter().find(|group| group.id == id)
    }

    pub(crate) fn admits_group(&self, id: &str) -> bool {
        let Some(group) = self.groups().iter().find(|group| group.id == id) else {
            return false;
        };
        self.roles()
            .is_some_and(|roles| !roles.towards(group.access.unwrap_or_default()).invisible)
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

    fn still_live(&self, expires_in_secs: u64, cx: &ClientUi) -> Option<u64> {
        let read_for = cx.clock().now().saturating_duration_since(self.read_at);
        let remaining = expires_in_secs.saturating_sub(read_for.as_secs());
        (remaining > 0).then_some(remaining)
    }

    pub(crate) fn invitation(&self, cx: &ClientUi) -> Option<(String, u64)> {
        let state = self.state.as_ref()?;
        let link = state.invite.clone()?;
        Some((link, self.still_live(state.expires_in_secs, cx)?))
    }

    pub(crate) fn group_invitation(
        &self,
        group: &str,
        cx: &ClientUi,
    ) -> Option<(GroupInvitation, u64)> {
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

    pub(crate) fn projects(&self, cx: &ClientUi) -> Option<Vec<Project>> {
        match &self.host {
            #[cfg(feature = "remote-hosting")]
            SpacesHost::Local => self.local_projects.clone(),
            SpacesHost::Remote(store) => Some(store.upgrade()?.read(cx).projects()),
        }
    }

    pub(crate) fn agent_choices(&self, cx: &ClientUi) -> Vec<AgentChoice> {
        let store = match &self.host {
            #[cfg(feature = "remote-hosting")]
            SpacesHost::Local => self.local_store.as_ref().and_then(WeakModel::upgrade),
            SpacesHost::Remote(store) => store.upgrade(),
        };
        let Some(store) = store else {
            return Vec::new();
        };
        store.read(cx).agent_choices()
    }

    #[cfg(feature = "remote-hosting")]
    fn follow_projects(&mut self, store: &Model<WorkspaceStore>, cx: &mut ModelCx<Self>) {
        if self
            .projects_from
            .as_ref()
            .is_some_and(|(id, _)| *id == store.id())
        {
            return;
        }
        self.local_projects = Some(store.read(cx).projects());
        let subscription = cx.observe(store, |spaces, store, cx| {
            let projects = store.read(cx).projects();
            if spaces.local_projects.as_ref() != Some(&projects) {
                spaces.local_projects = Some(projects);
                cx.changed();
            }
        });
        self.projects_from = Some((store.id(), subscription));
        self.local_store = Some(store.downgrade());
    }

    fn refresh(&mut self, cx: &mut ModelCx<Self>) {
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

    fn set_state(&mut self, state: Option<HostingState>, cx: &mut ModelCx<Self>) {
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
        self.read_at = cx.clock().now();
        if changed {
            cx.changed();
        }
    }

    pub(crate) fn act(
        &mut self,
        actions: Vec<SpaceAction>,
        cx: &mut ModelCx<Self>,
    ) -> Task<Result<HostingState, String>> {
        self.run(actions.into_iter().map(HostingAction::Spaces).collect(), cx)
    }

    pub(crate) fn act_group(
        &mut self,
        action: GroupAction,
        cx: &mut ModelCx<Self>,
    ) -> Task<Result<HostingState, String>> {
        self.act_hosting(HostingAction::Group(action), cx)
    }

    pub(crate) fn act_in_groups(
        &mut self,
        groups: &[String],
        action: GroupAction,
        cx: &mut ModelCx<Self>,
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
        cx: &mut ModelCx<Self>,
    ) -> Task<Result<HostingState, String>> {
        self.run(vec![action], cx)
    }

    pub(super) fn run(
        &mut self,
        actions: Vec<HostingAction>,
        cx: &mut ModelCx<Self>,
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
                    return crate::session::completed(Err(ts!("not_hosting")));
                };
                let run = crate::session::background(async move {
                    let mut result = Err(String::new());
                    for action in actions {
                        result = handle
                            .hosting(action)
                            .map_err(super::hosting::hosting_failure);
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
                crate::session::completed(result)
            }
            SpacesHost::Remote(store) => {
                if !store
                    .upgrade()
                    .is_some_and(|store| store.read(cx).can_manage_host())
                {
                    return crate::session::completed(Err(ts!("detached")));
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
        cx: &mut ModelCx<Self>,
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
        cx: &mut ModelCx<Self>,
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
        cx: &mut ModelCx<Self>,
    ) -> Task<Result<HostingState, String>> {
        let Some(space) = self.space(space_id) else {
            return crate::session::completed(Err(ts!("missing")));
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
        cx: &mut ModelCx<Self>,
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
        HostingAction::Group(GroupAction::Join { .. } | GroupAction::Leave)
            | HostingAction::InGroup {
                action: GroupAction::Leave,
                ..
            }
            | HostingAction::Link { .. }
    )
}

#[cfg(feature = "remote-hosting")]
fn local_hosting(action: HostingAction, cx: &ClientUi) -> Result<HostingState, String> {
    cx.try_global::<RemoteController>()
        .ok_or_else(|| ts!("not_hosting"))?
        .hosting(action)
}

#[derive(Default)]
struct Registry {
    #[cfg(feature = "remote-hosting")]
    local: Option<Model<Spaces>>,
    remote: HashMap<ModelId, (Model<Spaces>, Subscription)>,
}

#[cfg(feature = "remote-hosting")]
pub(crate) fn local(cx: &mut ClientUi) -> Option<Model<Spaces>> {
    if !cx.has_global::<RemoteController>() {
        return None;
    }
    if let Some(spaces) = cx.default_global::<Registry>().local.clone() {
        return Some(spaces);
    }
    let spaces = cx.model(|cx| Spaces::new(SpacesHost::Local, cx));
    cx.default_global::<Registry>().local = Some(spaces.clone());
    Some(spaces)
}

pub(crate) fn for_store(store: &Model<WorkspaceStore>, cx: &mut ClientUi) -> Option<Model<Spaces>> {
    #[cfg(feature = "remote-hosting")]
    if store.read(cx).is_own()
        && let Some(spaces) = local(cx)
    {
        spaces.update(cx, |spaces, cx| spaces.follow_projects(store, cx));
        return Some(spaces);
    }
    if !store.read(cx).is_remote() {
        return None;
    }
    if !store.read(cx).can_manage_host() {
        return None;
    }
    let id = store.id();
    if let Some((spaces, _)) = cx.default_global::<Registry>().remote.get(&id) {
        return Some(spaces.clone());
    }
    let weak = store.downgrade();
    let spaces = cx.model(|cx| Spaces::new(SpacesHost::Remote(weak), cx));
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

pub(super) fn unavailable(store: &Model<WorkspaceStore>, cx: &ClientUi) -> Widget {
    crate::material::flat_note(unavailable_line(store, cx), false, cx).widget()
}

pub(super) fn unavailable_line(store: &Model<WorkspaceStore>, cx: &ClientUi) -> SmolStr {
    let store = store.read(cx);
    if store.view_only() {
        tr!("machines.access.mark").into()
    } else {
        super::connection_detail(store, cx).into()
    }
}

#[derive(Default)]
pub(crate) struct SpacesObserver(Option<(Model<Spaces>, Subscription)>);

impl SpacesObserver {
    pub(crate) fn watch<V: 'static>(
        &mut self,
        spaces: Option<&Model<Spaces>>,
        cx: &mut ModelCx<V>,
    ) {
        match spaces {
            Some(spaces) if self.watched() == Some(spaces) => {}
            Some(spaces) => {
                self.0 = Some((spaces.clone(), cx.observe(spaces, |_, _, cx| cx.changed())))
            }
            None => self.0 = None,
        }
    }

    pub(crate) fn watched(&self) -> Option<&Model<Spaces>> {
        self.0.as_ref().map(|(spaces, _)| spaces)
    }
}

fn quoted(key: &str, name: &str) -> String {
    tr_s!(key, name = name)
}

#[derive(Clone)]
pub(crate) struct ShareTarget {
    pub spaces: Model<Spaces>,
    pub host: HostKey,
    pub project_id: String,
    pub project_name: String,
}

pub(crate) fn share_items(menu: PopupMenu, target: &ShareTarget, cx: &ClientUi) -> PopupMenu {
    let mut menu = menu.separator();
    if target.spaces.read(cx).state.is_none() {
        menu = menu.menu_with_enable(ts!("share.loading"), crate::scene::BlockKey, false);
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

fn dispatch_space(
    spaces: &Model<Spaces>,
    action: SpaceAction,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let task = spaces.update(cx, |spaces, cx| spaces.act(vec![action], cx));
    report("spaces.failed", task, window, cx);
}

pub(crate) fn toggle_share(
    spaces: &Model<Spaces>,
    action: &ToggleShare,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let task = spaces.update(cx, |spaces, cx| {
        spaces.toggle_project(&action.space_id, &action.project_id, cx)
    });
    report("spaces.failed", task, window, cx);
}

pub(crate) fn shared_badge(project_id: &str, names: &[String], cx: &ClientUi) -> impl IntoWidget {
    let tooltip = ts!("share.badge", names = crate::i18n::join_list(names));
    let selector = format!("project-shared-{project_id}");
    block()
        .id(SmolStr::from(selector.clone()))
        .dbg(selector)
        .fixed()
        .child(Icon::empty().path("icons/users.svg").muted_fg(cx))
        .with_text_tooltip(tooltip)
}

type Created = Rc<dyn Fn(&SpaceInfo, &mut Surface, &mut ClientUi)>;

pub(crate) fn open_create(
    spaces: Model<Spaces>,
    share: Option<String>,
    on_created: impl Fn(&SpaceInfo, &mut Surface, &mut ClientUi) + 'static,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let name = cx.model(|cx| InputState::new(window, cx).placeholder(t!("create.placeholder")));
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
                crate::typography::secondary(disclosure.clone(), compact, cx).widget()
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
                    let _ = cx.with_surface(|window, cx| match result {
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
    spaces: Model<Spaces>,
    project_id: String,
    project_name: String,
    window: &mut Surface,
    cx: &mut ClientUi,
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
    spaces: Model<Spaces>,
    space_id: String,
    project_name: String,
    window: &mut Surface,
    cx: &mut ClientUi,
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
                        .on_activate(|_, window, cx| window.close_dialog(cx)),
                ),
            )
    });
}

fn copy_link(link: String, window: &mut Surface, cx: &mut ClientUi) {
    cx.copy_text(link);
    window.notify_info(t!("link.copied"), cx);
}

fn link_unavailable(space: &SpaceInfo) -> Option<SmolStr> {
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

type Regenerate = Rc<dyn Fn(&mut Surface, &mut ClientUi)>;

#[allow(clippy::too_many_arguments)]
fn link_block(
    space: &SpaceInfo,
    description: Option<String>,
    copy: bool,
    regenerate: Option<Regenerate>,
    reflow: crate::motion::reflow::Reflow,
    compact: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let regenerate_button = |regenerate: Regenerate| {
        Button::new(ss!("space-regenerate-{}", space.id))
            .label(t!("link.regenerate"))
            .on_activate(move |_, window, cx| regenerate(window, cx))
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
            hstack().fill_width().gap(12.0).items_center().flex_wrap(),
            block()
                .grow()
                .min_width(160.)
                .text_secondary(compact, cx)
                .ink(color)
                .child(shown.value.clone()),
            ..fix
        ))
    });
    let qr = crate::motion::shown(id("qr"), space.link.clone(), window, cx).map(|shown| {
        let link = shown.value.clone();
        let has_actions = copy || regenerate.is_some();
        let actions = hstack()
            .gap(8.0)
            .flex_wrap()
            .child_if(copy, || {
                crate::material::outlined_action(
                    Button::new(ss!("space-copy-{}", space.id)),
                    compact,
                    cx,
                )
                .label(t!("link.copy"))
                .on_activate(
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
            vstack().fill_width().grow_min().gap(12.0),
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
    kids!(vstack().fill_width(), ..reason, ..qr).widget()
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

pub(crate) type Resolve = fn(&Model<WorkspaceStore>, &mut ClientUi) -> Option<Model<Spaces>>;

pub(crate) use section::SpacesSection;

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

    fn checked_menu<A: crate::scene::Action + Clone>(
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

    crate::actions!(tcode_spaces => struct MoveMember { device_id: String, space_id: String });

    pub(crate) struct SpacesSection {
        store: Model<WorkspaceStore>,
        resolve: Resolve,
        observer: SpacesObserver,
        opened: Option<Model<SpaceDetail>>,
    }

    impl SpacesSection {
        pub(crate) fn new(store: Model<WorkspaceStore>, resolve: Resolve) -> Self {
            Self {
                store,
                resolve,
                observer: SpacesObserver::default(),
                opened: None,
            }
        }

        fn opened(&self, space_id: &str, cx: &ClientUi) -> Option<Model<SpaceDetail>> {
            self.opened
                .clone()
                .filter(|detail| detail.read(cx).space_id == space_id)
        }

        fn toggle(&mut self, space_id: String, cx: &mut ModelCx<Self>) {
            if self.opened(&space_id, cx).is_some() {
                self.opened = None;
            } else {
                self.open(space_id, cx);
            }
            cx.changed();
        }

        fn open(&mut self, space_id: String, cx: &mut ModelCx<Self>) {
            self.opened = (self.resolve)(&self.store, cx).map(|spaces| {
                cx.model(|cx| SpaceDetail {
                    _observe: cx.observe(&spaces, |_, _, cx| cx.changed()),
                    spaces,
                    space_id,
                })
            });
            cx.changed();
        }

        fn create(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
            let Some(spaces) = (self.resolve)(&self.store, cx) else {
                return;
            };
            let section = cx.owner().downgrade();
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
            window: &mut Surface,
            cx: &mut ModelCx<Self>,
        ) -> Widget {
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
                status.map(|label| SmolStr::from(label.into_owned())),
                window,
                cx,
            )
            .map(|shown| shown.fade(crate::material::tag(shown.value.clone(), cx)));
            let title = kids!(
                hstack().fill_width().gap(4.0).items_center(),
                block().min_width(0.0).child(fade_text(space.name.clone())),
                ..status
            );
            let opened = self.opened(&id, cx);
            let row = kids!(
                crate::material::accessible_clickable(
                    flat_row(hstack().items_center(), compact, cx),
                    ss!("space-row-{id}"),
                    fuju::Role::Button,
                    space.name.clone(),
                    cx,
                )
                .dbg(ss!("space-row-{id}"))
                .aria_expanded(opened.is_some())
                .pointer()
                .on_activate(cx.handler(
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
            kids!(vstack().fill_width(), row, ..detail).widget()
        }
    }

    impl crate::scene::Component for SpacesSection {
        fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
            let compact = crate::window_seam::window_is_compact(window, cx);
            let spaces = (self.resolve)(&self.store, cx);
            self.observer.watch(spaces.as_ref(), cx);
            let Some(spaces) = spaces else {
                return block()
                    .fill_width()
                    .dbg("spaces-section")
                    .child(unavailable(&self.store, cx))
                    .widget();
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
                .chain((!spaces.loaded()).then(|| (SmolStr::from("spaces-loading"), Row::Loading)))
                .collect::<Vec<_>>();
            let rows = crate::motion::keyed(
                "spaces-rows",
                list,
                window,
                cx,
                |_, row, window, cx| match row {
                    Row::Space(space) => self.space_row(space, compact, window, cx),
                    Row::Loading => flat_note(t!("share.loading"), compact, cx).widget(),
                },
            )
            .render(vstack().fill_width());
            let new = outlined_action(Button::new_dbg("spaces-new"), compact, cx)
                .label(t!("new"))
                .on_activate(cx.handler(|section, _, window, cx| section.create(window, cx)));
            flat_section(
                tr!("hosts.shared_section"),
                vec![new.widget()],
                vec![rows],
                cx,
            )
            .dbg("spaces-section")
            .widget()
        }
    }

    pub(crate) struct SpacePermissions {
        spaces: Model<Spaces>,
        space_id: String,
        _observe: Subscription,
    }

    pub(crate) struct SpaceDetail {
        spaces: Model<Spaces>,
        space_id: String,
        _observe: Subscription,
    }

    impl SpacePermissions {
        fn on_set_policy(
            &mut self,
            action: &SetSpacePolicy,
            window: &mut Surface,
            cx: &mut ModelCx<Self>,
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
            cx: &mut ModelCx<Self>,
        ) -> Widget {
            use tcode_protocol::{AgentGrant, AgentScope, ModelGrant, SpaceApproval, SpacePolicy};
            let space_id = space.id.clone();
            let policy = space.policy.clone();
            let set = clone_move!(space_id => move |policy: SpacePolicy| SetSpacePolicy {
                space_id: space_id.clone(),
                policy,
            });
            let mut agent_rows: Vec<Widget> = Vec::new();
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
                            block()
                                .grow_min()
                                .text_secondary(compact, cx)
                                .child(tr!("space_policy.agents.every")),
                            outlined_action(
                                Button::new(ss!("space-agents-choose-{space_id}")),
                                compact,
                                cx
                            )
                            .label(tr!("space_policy.agents.choose"))
                            .on_activate(move |_, window, cx| {
                                window.dispatch_action(Box::new(action.clone()), cx)
                            })
                        )
                        .widget(),
                    );
                }
                AgentScope::Only(grants) => {
                    if agents.is_empty() {
                        agent_rows.push(
                            stacking_row(compact, cx)
                                .text_secondary(compact, cx)
                                .child(tr!("space_policy.agents.none_available", machine = machine))
                                .widget(),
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
                            .widget()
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
                            .widget(),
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
                    .fixed()
                    .aria_label(tr!("space_policy.approval.title"))
                    .choices(choices)
            )
            .widget();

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
                    .widget()
                })
                .collect();

            kids!(
                vstack().fill_width().gap(crate::material::section_gap(cx)),
                flat_section(tr!("space_policy.agents.title"), Vec::new(), agent_rows, cx),
                flat_section(
                    tr!("space_policy.approval.section"),
                    Vec::new(),
                    vec![approval_row],
                    cx
                ),
                flat_section(tr!("space_policy.reach.title"), Vec::new(), switch_rows, cx)
            )
            .widget()
        }
    }

    impl crate::scene::Component for SpacePermissions {
        fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
            let compact = crate::window_seam::window_is_compact(window, cx);
            let model = self.spaces.read(cx);
            let Some(space) = model.space(&self.space_id).cloned() else {
                return crate::typography::secondary(t!("missing"), compact, cx).widget();
            };
            let machine = model.machine_name(cx);
            let agents = model.agent_choices(cx);
            on_actions!(
                block()
                    .id("space-permissions")
                    .fill()
                    .overflow_y_scroll_area(),
                cx => Self::on_set_policy
            )
            .child(self.permissions_section(&space, &agents, &machine, compact, cx))
            .widget()
        }
    }

    fn open_permissions(
        spaces: Model<Spaces>,
        space: &SpaceInfo,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) {
        let title = tr_s!("space_policy.of", name = space.name.as_str());
        let body = cx.model(|cx| SpacePermissions {
            _observe: cx.observe(&spaces, |_, _, cx| cx.changed()),
            spaces,
            space_id: space.id.clone(),
        });
        window.open_entity_dialog(cx, body, move |dialog, _, _, _| {
            dialog.title(title.clone()).wide().sheet()
        });
    }

    impl SpaceDetail {
        fn act(&self, action: SpaceAction, window: &mut Surface, cx: &mut ClientUi) {
            dispatch_space(&self.spaces, action, window, cx);
        }

        fn on_toggle_share(
            &mut self,
            action: &ToggleShare,
            window: &mut Surface,
            cx: &mut ModelCx<Self>,
        ) {
            toggle_share(&self.spaces, action, window, cx);
        }

        fn on_move_member(
            &mut self,
            action: &MoveMember,
            window: &mut Surface,
            cx: &mut ModelCx<Self>,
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
            window: &mut Surface,
            cx: &mut ModelCx<Self>,
        ) -> Widget {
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
                vstack().fill_width(),
                flat_row(vstack(), compact, cx).child(link),
                ToggleRow::new(
                    ss!("space-link-enabled-{id}"),
                    t!("link.enabled"),
                    space.link_enabled,
                    compact,
                    cx.handler(move |dialog, enabled: &bool, window, cx| {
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
            .widget()
        }

        fn projects_section(
            &self,
            space: &SpaceInfo,
            projects: Option<&[Project]>,
            machine: &str,
            compact: bool,
            window: &mut Surface,
            cx: &mut ModelCx<Self>,
        ) -> Widget {
            let space_id = space.id.clone();
            let chip = |project_id: &String, cx: &mut ModelCx<Self>| {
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
                block()
                    .pad_right(8.0)
                    .pad_bottom(8.0)
                    .child(
                        crate::material::semantic_chip(
                            label.clone(),
                            cx.theme().secondary,
                            foreground,
                            cx,
                        )
                        .horizontal()
                        .items_center()
                        .gap_xs(cx)
                        .when(removed, |chip| chip.italic())
                        .child(
                            Button::new(ss!("space-unshare-{space_id}-{project_id}"))
                                .ghost_xs()
                                .icon(IconName::Close)
                                .aria_label(t!("projects.remove", name = label))
                                .on_activate(cx.handler(move |dialog, _, window, cx| {
                                    dialog.on_toggle_share(&action, window, cx);
                                })),
                        ),
                    )
                    .widget()
            };
            let shared = if space.project_ids.is_empty() {
                vec![(SmolStr::from("space-projects-empty"), None)]
            } else {
                vec![(
                    SmolStr::from("space-projects"),
                    Some(space.project_ids.clone()),
                )]
            };
            let shared = crate::motion::keyed(
                ss!("space-projects-{space_id}"),
                shared,
                window,
                cx,
                |_, project_ids, window, cx| match project_ids {
                    None => block()
                        .pad_bottom(8.0)
                        .text_secondary(compact, cx)
                        .child(t!("projects.empty"))
                        .widget(),
                    Some(project_ids) => {
                        let chips = project_ids.iter().map(|project_id| {
                            (SmolStr::from(project_id.clone()), project_id.clone())
                        });
                        crate::motion::keyed_across(
                            ss!("space-project-chips-{space_id}"),
                            chips,
                            window,
                            cx,
                            |_, project_id, _, cx| chip(project_id, cx),
                        )
                        .render(hstack().fill_width().flex_wrap())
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
                vstack().fill_width(),
                kids!(
                    flat_row(vstack(), compact, cx),
                    kids!(
                        hstack().fill_width().items_center(),
                        flat_labels(t!("projects.title"), None, compact, cx),
                        add
                    ),
                    shared.render(vstack().fill_width().margin_bottom(crate::scene::em(-0.5)))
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
            .widget()
        }

        fn members_section(
            &self,
            space: &SpaceInfo,
            others: &[(String, String)],
            compact: bool,
            window: &mut Surface,
            cx: &mut ModelCx<Self>,
        ) -> Widget {
            let members = if space.members.is_empty() {
                vec![(SmolStr::from("space-members-empty"), None)]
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
                        return block()
                            .text_secondary(compact, cx)
                            .child(t!("members.empty"))
                            .widget();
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
                            block()
                                .text_secondary(compact, cx)
                                .ink(status_color)
                                .child(fade_text(label.clone()))
                                .widget()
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
                        hstack()
                            .gap(8.0)
                            .items_center()
                            .when(compact, |controls| controls.fill_width()),
                        block()
                            .fixed()
                            .when(compact, |status| status.grow())
                            .child(path),
                        ..move_to,
                        quiet_action(
                            Button::new_dbg(ss!("member-remove-{}", member.id))
                                .label(t!("members.remove")),
                            compact,
                            cx,
                        )
                        .on_activate(cx.handler(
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
                    let name = block()
                        .grow_min()
                        .text_body(compact, cx)
                        .clip()
                        .child(fade_text(super::super::device_label(
                            &member.name,
                            member.platform.as_deref(),
                        )));
                    kids!(
                        if compact {
                            vstack().fill_width().items_start()
                        } else {
                            hstack().fill_width().items_center()
                        }
                        .gap(10.),
                        name,
                        reflow.part(format!("controls-{}", member.id), controls)
                    )
                    .widget()
                },
            )
            .render(vstack().fill_width());
            kids!(
                flat_row(vstack(), compact, cx),
                flat_labels(t!("members.title"), None, compact, cx),
                reflow.render(rows)
            )
            .widget()
        }
    }

    impl crate::scene::Component for SpaceDetail {
        fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
            let compact = crate::window_seam::window_is_compact(window, cx);
            let model = self.spaces.read(cx);
            let Some(space) = model.space(&self.space_id).cloned() else {
                return crate::typography::secondary(t!("missing"), compact, cx).widget();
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
                vstack().fill_width(), cx =>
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
            .widget()
        }
    }

    impl SpaceDetail {
        fn permissions_row(&self, space: &SpaceInfo, compact: bool, cx: &ClientUi) -> Widget {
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
                    flat_row(hstack().items_center(), compact, cx),
                    ss!("space-permissions-{}", space.id),
                    fuju::Role::Button,
                    SmolStr::from(title.clone()),
                    cx,
                )
                .dbg(ss!("space-permissions-{}", space.id))
                .pointer()
                .on_activate(move |_, window, cx| open_permissions(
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
            .widget()
        }

        fn space_actions(&self, space: &SpaceInfo, compact: bool, cx: &ClientUi) -> Widget {
            let (spaces, renamed) = (self.spaces.clone(), space.clone());
            let rename = quiet_action(
                Button::new_dbg(ss!("space-rename-{}", space.id)).label(t!("rename")),
                compact,
                cx,
            )
            .on_activate(move |_, window, cx| open_rename(spaces.clone(), &renamed, window, cx));
            let (spaces, deleted) = (self.spaces.clone(), space.clone());
            let delete = outlined_action(
                Button::new_dbg(ss!("space-delete-{}", space.id)),
                compact,
                cx,
            )
            .ink(cx.theme().danger_foreground)
            .label(t!("delete"))
            .on_activate(move |_, window, cx| confirm_delete(spaces.clone(), &deleted, window, cx));
            kids!(
                flat_row(hstack().items_center().justify_end(), compact, cx),
                rename,
                delete
            )
            .widget()
        }
    }

    fn open_rename(
        spaces: Model<Spaces>,
        space: &SpaceInfo,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) {
        let name = cx.model(|cx| {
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
        spaces: Model<Spaces>,
        space: &SpaceInfo,
        window: &mut Surface,
        cx: &mut ClientUi,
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
        spaces: Model<Spaces>,
        space_name: String,
        device_id: String,
        device_name: String,
        window: &mut Surface,
        cx: &mut ClientUi,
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
                        vstack().gap(12.0).dbg("spaces-remove-member"),
                        crate::typography::secondary(description.clone(), compact, cx,),
                        Checkbox::new("spaces-remove-regenerate")
                            .label(t!("members.regenerate"))
                            .checked(checked)
                            .on_activate(clone_move!(toggle => move |checked: &bool, window, _| {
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
                        .on_activate(move |_, window, cx| {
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

#[cfg(all(test, feature = "remote-hosting"))]
mod tests {
    use super::*;
    use crate::scene::Component;
    use crate::test_frames::Driver;
    use tcode_traverse::DeviceIdentity;

    struct Probe(Model<SpacesSection>);

    impl Component for Probe {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            vstack().fill().child(self.0.clone())
        }
    }

    fn draw(cx: &mut Driver) {
        crate::test_frames::draw_settled(cx);
    }

    fn click(selector: String, cx: &mut Driver) {
        crate::test_frames::click_draw(cx, selector.leak());
        draw(cx);
    }

    #[test]
    fn a_late_hosting_event_leaves_a_change_made_since() {
        let cx = &mut crate::test_frames::Driver::new();
        cx.with_client(crate::test_client::init);

        let root = crate::store::tests::scratch_root("spaces-late-event");
        let (controller, _mux, _link, _rx, _tx) =
            crate::test_client::remote_controller(&root, Some("Studio"));
        let spaces = cx.with_client(|cx| {
            cx.set_global(controller);
            local(cx).expect("hosting")
        });
        let events = cx.with_client(|cx| {
            cx.global::<crate::remote::RemoteController>()
                .hosting_events()
                .unwrap()
        });
        let set_open = |open: bool, cx: &mut Driver| {
            cx.with_client(|cx| {
                cx.global::<crate::remote::RemoteController>()
                    .hosting(HostingAction::SetAccess(tcode_protocol::MachineRoles {
                        invisible: !open,
                        ..tcode_protocol::MachineRoles::fresh()
                    }))
                    .unwrap();
            })
        };
        let open = |state: &HostingState| state.roles.is_some_and(|roles| !roles.invisible);
        set_open(true, cx);
        while !open(&smol::block_on(events.recv()).unwrap()) {}
        set_open(false, cx);

        cx.flush();
        let roles = spaces.read_with(cx, |spaces, _| spaces.roles());
        assert!(roles.is_some_and(|roles| roles.invisible));
        cx.with_client(|cx| {
            cx.update_global::<crate::remote::RemoteController, _>(|controller, _| {
                controller.stop_hosting()
            })
        });
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn removing_a_member_regenerates_the_link_by_default() {
        let cx = &mut crate::test_frames::Driver::new();
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        crate::settings::apply_locale(Some(crate::LANGUAGE_ENGLISH));
        cx.with_client(crate::test_client::init);

        let root = crate::store::tests::scratch_root("spaces-remove");
        let member_dir = root.join("member");
        std::fs::create_dir_all(&member_dir).unwrap();
        let (controller, _mux, link, _rx, _tx) =
            crate::test_client::remote_controller(&root, Some("Studio"));
        controller
            .hosting(HostingAction::SetAccess(
                tcode_protocol::MachineRoles::fresh(),
            ))
            .unwrap();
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
        cx.with_client(|cx| cx.set_global(controller));
        let (_, cx) = cx.mount(|window, cx| {
            let store = cx.model(|cx| {
                WorkspaceStore::new_attached(
                    link,
                    crate::store::WorkspaceAttachment::Local,
                    None,
                    None,
                    cx,
                )
            });
            let section = cx.model(|_| SpacesSection::new(store, for_store));
            let probe = cx.model(|_| Probe(section));
            crate::overlay::Root::new(probe, window, cx)
        });
        cx.resize(fuju::Size::new(900., 1400.));
        draw(cx);

        click(format!("space-row-{space_id}"), cx);
        click(format!("member-remove-{member_id}"), cx);
        click("spaces-remove-ok".into(), cx);

        let (devices, link) = cx.with_client(|cx| {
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
