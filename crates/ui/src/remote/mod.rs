use crate::ui_prelude::*;
use std::collections::HashMap;
use std::rc::Rc;

use crate::scene::Interactive as _;
use crate::scene::{PointerButton, Scroller};
use crate::session::Subscription;
use tcode_client::host::{ClientHost, WorkspaceScope};
use tcode_client::pairing::PairedHost;

use crate::material::flat::{
    flat_body, flat_caption, flat_entry, flat_heading, flat_hover, flat_row, square_size,
};
use crate::material::{MachineFace, machine_square, outlined_action, quiet_action, tag};
use crate::overlay::DialogActions;
use crate::overlay::Notification;
use crate::pairing::PairForm;
use crate::settings_page::about::Updater;
use crate::store::{HostKey, WorkspaceStore};
use crate::widgets::input::{Input, InputEvent, InputState};
use crate::widgets::menu::DropdownMenu as _;
use crate::window_state::{Destination, WindowState};

#[cfg(feature = "remote-hosting")]
mod hosting;
#[cfg(feature = "remote-hosting")]
mod traverse;

mod access;
mod add;
mod connection;
mod group;
mod invite;
mod membership;
mod qr;
pub(crate) mod spaces;
mod updates;

pub(crate) use connection::ConnectionSection;
pub(crate) use group::GroupSection;
#[cfg(feature = "remote-hosting")]
pub use hosting::{RemoteController, machine_name};
pub(crate) use spaces::SpacesSection;
#[cfg(feature = "remote-hosting")]
pub use traverse::TraversePanel;

use crate::scope::{Group, Grouping};
use updates::{Offer, offer};

crate::tr_scope!("hosts.");

pub use crate::attachment::{AttachmentTarget, ClientAttachment, HostRequest, RequestHost};

crate::actions!(tcode_hosts =>
    struct OpenMachine { host_id: String, group: Option<String> }
    struct MachineSettings(String);
    struct HideMachine { host_id: String, hidden: bool }
    struct SetHostLabel { host_id: String, group: String }
    struct RemoveFromGroup { host_id: String, group: String }
    struct Unlink { host_id: String, group: String }
    struct ForgetHost(String);
);

pub(crate) fn local_machine_name(cx: &ClientUi) -> Option<String> {
    #[cfg(feature = "remote-hosting")]
    if let Some(controller) = cx.try_global::<RemoteController>() {
        return Some(controller.machine_name());
    }
    cx.try_global::<ClientAttachment>()?
        .host()
        .local_machine_name()
}

pub(crate) fn open_in_editor(path: &std::path::Path, cx: &ClientUi) -> Option<Result<(), String>> {
    cx.global::<ClientAttachment>().host().open_in_editor(path)
}

pub(crate) struct ZedEntry {
    pub(crate) host: HostKey,
    pub(crate) label: &'static str,
}

impl ZedEntry {
    pub(crate) fn of(store: &WorkspaceStore, cx: &ClientUi) -> Option<Self> {
        if !store.space_allows(|policy| policy.editor) {
            return None;
        }
        let label = if !store.is_remote() {
            "chat.open_zed"
        } else if cx
            .global::<ClientAttachment>()
            .host()
            .machine_editor()
            .is_some()
        {
            "chat.open_zed_remote"
        } else {
            return None;
        };
        Some(Self {
            host: store.host_key(),
            label,
        })
    }

    pub(crate) fn current(cx: &ClientUi) -> Option<Self> {
        match crate::shell::current_store(cx) {
            Some(store) => Self::of(store.read(cx), cx),
            None => Some(Self {
                host: HostKey::Local,
                label: "chat.open_zed",
            }),
        }
    }
}

pub(crate) fn open_path_in_zed(
    host: Option<&HostKey>,
    path: &std::path::Path,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let store = match host {
        Some(host) => crate::shell::store_of_host(host, cx),
        None => crate::shell::current_store(cx),
    };
    match store {
        Some(store) => open_host_path_in_zed(&store, path, window, cx),
        None if matches!(host, None | Some(HostKey::Local)) => {
            crate::widgets::menu::open_in_zed(path, window, cx)
        }
        None => {}
    }
}

pub(crate) fn open_host_path_in_zed(
    store: &Model<WorkspaceStore>,
    path: &std::path::Path,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    if ZedEntry::of(store.read(cx), cx).is_none() {
        return;
    }
    if !store.read(cx).is_remote() {
        crate::widgets::menu::open_in_zed(path, window, cx);
        return;
    }
    let Some(editor) = cx.global::<ClientAttachment>().host().machine_editor() else {
        return;
    };
    let Some((machine, tunnels)) = store.read(cx).machine_tunnels() else {
        window.notify_error(
            tr!(
                "editor.zed.pipe_not_connected",
                machine = store.read(cx).host_title()
            ),
            cx,
        );
        return;
    };
    let path = path.to_string_lossy().into_owned();
    let path = if windows_drive_path(&path) {
        let home = store
            .read(cx)
            .host_home()
            .map(|home| home.to_string_lossy());
        match home.and_then(|home| home_relative(&path, &home)) {
            Some(path) => path,
            None => {
                window.notify_error(
                    tr!(
                        "editor.zed.open_failed",
                        error = tr!("editor.zed.windows_outside_home")
                    ),
                    cx,
                );
                return;
            }
        }
    } else {
        path
    };
    let target = tcode_client::host::MachinePath {
        host_id: machine.host_id.clone(),
        path,
        tunnels,
    };
    confirm_and_open(editor, target, machine.title().to_owned(), window, cx);
}

pub(crate) fn windows_drive_path(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
}

fn home_relative(path: &str, home: &str) -> Option<String> {
    let normal = |path: &str| path.replace('/', "\\").trim_end_matches('\\').to_owned();
    let (path, home) = (normal(path), normal(home));
    let rest = path
        .get(..home.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(&home))?;
    let rest = &path[rest.len()..];
    match rest.strip_prefix('\\') {
        Some(rest) => Some(format!("~/{}", rest.replace('\\', "/"))),
        None if rest.is_empty() => Some("~".to_owned()),
        None => None,
    }
}

fn confirm_and_open(
    editor: Rc<dyn tcode_client::host::MachineEditor>,
    target: tcode_client::host::MachinePath,
    machine_name: String,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    if crate::device::DevicePreferences::remote_zed_note_dismissed(cx) {
        open_on_machine(editor.as_ref(), target, window, cx);
        return;
    }
    let settings_file = editor
        .settings_file()
        .map(|path| path.display().to_string());
    let dismiss = Rc::new(std::cell::Cell::new(false));
    window.open_dialog(cx, move |dialog, _, _| {
        let checked = dismiss.get();
        let toggle = dismiss.clone();
        let confirm = dismiss.clone();
        let editor = editor.clone();
        let target = target.clone();
        let machine_name = machine_name.clone();
        let settings_file = settings_file.clone();
        dialog
            .close_button(false)
            .title(tr_s!("editor.zed.remote_title"))
            .content(move |content, window, cx| {
                let compact = crate::window_seam::window_is_compact(window, cx);
                let line =
                    |text: smol_str::SmolStr| crate::typography::secondary(text, compact, cx);
                content.child(
                    kids!(vstack()
                        .gap(12.0)
                        .dbg("remote-zed-note"), line(
                            tr_s!("editor.zed.remote_channel", machine = machine_name.clone())
                                .into(),
                        ), line(
                            tr_s!("editor.zed.remote_server", machine = machine_name.clone())
                                .into(),
                        ), line(tr!("editor.zed.remote_only_zed").into()), ..settings_file.clone().map(|file| {
                            line(tr_s!("editor.zed.remote_settings", file = file).into())
                        }), crate::widgets::checkbox::Checkbox::new("remote-zed-note-dismiss")
                                .label(tr!("editor.zed.remote_dont_show"))
                                .checked(checked)
                                .on_activate(clone_move!(toggle => move |checked: &bool, window, _| {
                                        toggle.set(*checked);
                                        window.refresh();
                                    }))),
                )
            })
            .footer(DialogActions::cancel_primary(
                "remote-zed-note-cancel",
                tr!("settings.cancel"),
                Button::new_dbg("remote-zed-note-open")
                    .primary()
                    .label(tr!("editor.zed.remote_open"))
                    .on_activate(move |_, window, cx| {
                        if confirm.get() {
                            crate::device::DevicePreferences::dismiss_remote_zed_note(cx);
                        }
                        window.close_dialog(cx);
                        open_on_machine(editor.as_ref(), target.clone(), window, cx);
                    }),
            ))
    });
}

fn open_on_machine(
    editor: &dyn tcode_client::host::MachineEditor,
    target: tcode_client::host::MachinePath,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let open = editor.open(target);
    let opening = cx.spawn(async move |_| open.await);
    report("editor.zed.open_failed", opening, window, cx);
}

fn report<T: 'static>(
    failed: &'static str,
    task: crate::session::Task<Result<T, String>>,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    window.report_err(task, move |error| tr!(failed, error = error).into(), cx);
}

fn sync_countdown<V: 'static>(
    ticker: &mut Option<crate::session::Task<()>>,
    live: bool,
    cx: &mut ModelCx<V>,
) {
    match (live, ticker.is_some()) {
        (true, false) => {
            *ticker = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.clock().sleep(std::time::Duration::from_secs(1)).await;
                    if this.update(cx, |_, cx| cx.changed()).is_err() {
                        return;
                    }
                }
            }));
        }
        (false, true) => *ticker = None,
        _ => {}
    }
}

fn confirm_destructive(
    title: String,
    description: String,
    action: String,
    on_ok: impl Fn(&mut Surface, &mut ClientUi) + 'static,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    window.confirm_destructive(
        cx,
        title,
        description,
        action,
        Some(tr!("spaces.cancel").into()),
        on_ok,
    );
}

type Submit = Rc<dyn Fn(&mut Surface, &mut ClientUi) -> bool>;

#[allow(clippy::type_complexity)]
fn open_input_dialog(
    info: (&'static str, String, SmolStr),
    field: Model<InputState>,
    body: Option<(Option<&'static str>, Rc<dyn Fn(bool, &ClientUi) -> Widget>)>,
    submit: impl Fn(String, &mut Surface, &mut ClientUi) -> bool + 'static,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let (id, title, confirm) = info;
    let action: Submit = Rc::new(
        clone_move!(field => move |window, cx| submit(field.read(cx).value().trim().to_owned(), window, cx)),
    );
    let input = field.clone();
    window.open_dialog(cx, move |dialog, _, _| {
        let input = input.clone();
        let body = body.clone();
        submit_actions(
            dialog
                .title(title.clone())
                .content(move |content, window, cx| {
                    let compact = crate::window_seam::window_is_compact(window, cx);
                    content.child(match &body {
                        Some((selector, extra)) => kids!(
                            vstack().gap(12.0).when_some(*selector, |col, s| col.dbg(s)),
                            Input::new(&input),
                            extra(compact, cx)
                        )
                        .widget(),
                        None => Input::new(&input).widget(),
                    })
                }),
            id,
            confirm.clone(),
            action.clone(),
        )
    });
    field.update(cx, |field, cx| field.focus(window, cx));
}

fn secondary_line(text: impl Into<SmolStr>, compact: bool, cx: &ClientUi) -> Widget {
    block()
        .text_secondary(compact, cx)
        .clip()
        .child(fade_text(text.into()))
        .widget()
}

fn fact_lines(mut facts: Vec<String>, standing: Option<String>, compact: bool) -> Vec<String> {
    let own_line = if compact {
        standing
    } else {
        facts.extend(standing);
        None
    };
    (!facts.is_empty())
        .then(|| facts.join(" · "))
        .into_iter()
        .chain(own_line)
        .collect()
}

fn submit_actions(
    dialog: crate::overlay::Dialog,
    id: &'static str,
    confirm: SmolStr,
    submit: Submit,
) -> crate::overlay::Dialog {
    let ok = submit.clone();
    dialog
        .on_ok(move |_, window, cx| ok(window, cx))
        .footer(DialogActions::cancel_primary(
            ss!("{id}-cancel"),
            tr!("spaces.cancel"),
            Button::new(ss!("{id}-ok"))
                .dbg(format!("{id}-ok"))
                .primary()
                .label(confirm)
                .on_activate(move |_, window, cx| {
                    if submit(window, cx) {
                        window.close_dialog(cx);
                    }
                }),
        ))
}

fn own_machine(cx: &ClientUi) -> bool {
    cx.global::<ClientAttachment>().can_attach_local()
}

fn roles_line(roles: tcode_protocol::MachineRoles) -> String {
    if roles.invisible {
        return ts!("access.closed");
    }
    let mut parts = vec![
        if roles.view_only {
            ts!("access.view")
        } else {
            ts!("access.operate")
        },
        match roles.inbound {
            tcode_protocol::Inbound::Off => ts!("access.threads_off"),
            tcode_protocol::Inbound::ReadOnly => ts!("access.threads_read_only"),
            tcode_protocol::Inbound::Dispatch => ts!("access.threads_dispatch"),
            tcode_protocol::Inbound::All => ts!("access.threads_all"),
        },
    ];
    if roles.accept_projects {
        parts.push(ts!("access.projects"));
    }
    parts.join(" · ")
}

fn open_group_page(
    window_state: &Model<WindowState>,
    host: HostKey,
    group: String,
    cx: &mut ClientUi,
) {
    window_state.update(cx, |state, cx| {
        state.pending_settings_section = Some("group".into());
        state.pending_settings_group = Some(group);
        state.open_settings_on(host, cx);
    });
}

fn controls() -> crate::scene::Block {
    hstack()
        .fixed()
        .gap(4.0)
        .items_center()
        .on_press(PointerButton::Primary, |_, _, cx| cx.stop_propagation())
}

fn section(caption: impl Into<SmolStr>, rows: Widget, cx: &ClientUi) -> crate::scene::Block {
    kids!(
        vstack().fill_width(),
        flat_heading(cx).child(flat_caption(caption, cx)),
        rows
    )
}

#[derive(Clone)]
enum Removal {
    FromGroup(String),
    Link(String),
    Record,
}

struct OwnMachine {
    title: SmolStr,
    icon: Option<String>,
    roles: Option<tcode_protocol::MachineRoles>,
    groups: Vec<tcode_protocol::GroupInfo>,
}

pub struct RemotePanel {
    stores: Vec<Model<WorkspaceStore>>,
    local_failure: Option<String>,
    window_state: Model<WindowState>,
    form: PairForm,
    pairing: bool,
    focus_invitation: bool,
    hosts_scroll: Scroller,
    pair_scroll: Scroller,
    own_observer: spaces::SpacesObserver,
    followed: HashMap<crate::session::ModelId, (Model<spaces::Spaces>, Subscription)>,
    considered: std::collections::HashSet<String>,
    motion: crate::motion::owned::Owned,
    updates: Model<updates::MachineUpdates>,
    _stores: Vec<Subscription>,
    _subscriptions: Vec<Subscription>,
    _device_update_changes: Option<crate::session::Task<()>>,
}

impl RemotePanel {
    pub fn new(
        window_state: Model<WindowState>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let form = PairForm::new(window, cx);
        let updates = updates::MachineUpdates::shared(cx);
        let device_update = cx.global::<ClientAttachment>().host().app_update();
        let device_update_changes = device_update.map(|update| {
            use crate::ContextSpawnExt as _;
            cx.spawn_recv(update.changes(), |_, (), cx| cx.changed())
        });
        let subscriptions = vec![
            cx.observe(&updates, |_, _, cx| cx.changed()),
            cx.observe_in(
                &window_state,
                window,
                |this: &mut Self, state, window, cx| {
                    let pairing = state.read(cx).destination() == Destination::Pair;
                    match (std::mem::replace(&mut this.pairing, pairing), pairing) {
                        (true, false) => {
                            this.focus_invitation = false;
                            this.form.leave(window, cx);
                        }
                        (false, true) => {
                            this.form.restart();
                            this.form.clear(window, cx);
                            this.focus_invitation = true;
                        }
                        _ => {}
                    }
                },
            ),
            cx.subscribe_in(
                &form.invitation,
                window,
                |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        this.form.error = None;
                        cx.changed();
                    }
                    InputEvent::PressEnter {
                        shift: false,
                        secondary: false,
                    } => this.submit(window, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &form.address,
                window,
                |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => cx.changed(),
                    InputEvent::PressEnter {
                        shift: false,
                        secondary: false,
                    } => this.submit(window, cx),
                    _ => {}
                },
            ),
        ];
        Self {
            stores: Vec::new(),
            local_failure: None,
            window_state,
            form,
            pairing: false,
            focus_invitation: false,
            hosts_scroll: Scroller::new(),
            pair_scroll: Scroller::new(),
            own_observer: spaces::SpacesObserver::default(),
            followed: HashMap::new(),
            considered: Default::default(),
            motion: Default::default(),
            updates,
            _stores: Vec::new(),
            _subscriptions: subscriptions,
            _device_update_changes: device_update_changes,
        }
    }

    pub fn set_stores(&mut self, stores: Vec<Model<WorkspaceStore>>, cx: &mut ModelCx<Self>) {
        self.followed
            .retain(|id, _| stores.iter().any(|store| store.id() == *id));
        self._stores = stores
            .iter()
            .map(|store| cx.observe(store, |panel, store, cx| panel.follow(&store, cx)))
            .collect();
        for store in &stores {
            self.follow(store, cx);
        }
        self.stores = stores;
        cx.changed();
    }

    fn follow(&mut self, store: &Model<WorkspaceStore>, cx: &mut ModelCx<Self>) {
        if store.read(cx).is_own() {
            return;
        }
        let Some(spaces) = spaces::for_store(store, cx) else {
            self.followed.remove(&store.id());
            return;
        };
        if self
            .followed
            .get(&store.id())
            .is_some_and(|(known, _)| *known == spaces)
        {
            return;
        }
        let subscription = cx.observe(&spaces, |panel, _, cx| panel.on_group_state(cx));
        self.followed.insert(store.id(), (spaces, subscription));
        self.on_group_state(cx);
    }

    fn on_group_state(&mut self, cx: &mut ModelCx<Self>) {
        if own_machine(cx) {
            self.complete_memberships(cx);
        }
        cx.changed();
    }

    pub(crate) fn set_local_failure(&mut self, reason: Option<String>, cx: &mut ModelCx<Self>) {
        self.local_failure = reason;
        cx.changed();
    }

    pub(crate) fn set_pairing_error(&mut self, error: Option<String>) {
        self.form.error = error;
    }

    fn client(&self, cx: &ClientUi) -> Rc<dyn ClientHost> {
        cx.global::<ClientAttachment>().host()
    }

    fn select(
        &self,
        scope: WorkspaceScope,
        machine: Option<HostKey>,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) {
        let request = cx.global::<ClientAttachment>().requester();
        request(HostRequest::Scope(scope), window, cx);
        if let Some(machine) = machine {
            request(HostRequest::Machine(Some(machine)), window, cx);
        }
        self.window_state
            .update(cx, |state, cx| state.leave_hosts(cx));
    }

    fn select_machine(
        &self,
        host_id: &str,
        group: Option<&str>,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) {
        let scope = match group {
            Some(id) => WorkspaceScope::Group {
                group_id: id.to_owned(),
            },
            None => WorkspaceScope::Host {
                host_id: host_id.to_owned(),
            },
        };
        self.select(scope, Some(HostKey::Remote(host_id.to_owned())), window, cx);
    }

    fn own_spaces(&self, cx: &mut ClientUi) -> Option<Model<spaces::Spaces>> {
        #[cfg(feature = "remote-hosting")]
        if let Some(spaces) = spaces::local(cx) {
            return Some(spaces);
        }
        spaces::for_store(self.store_of(&HostKey::Local, cx)?, cx)
    }

    fn own_unavailable(&self, cx: &ClientUi) -> String {
        match self.store_of(&HostKey::Local, cx) {
            Some(store) if store.read(cx).is_remote() => tr_s!("spaces.detached"),
            _ => tr_s!("spaces.not_hosting"),
        }
    }

    fn group_spaces(
        &self,
        hosts: &[PairedHost],
        group: &str,
        cx: &mut ClientUi,
    ) -> Vec<Model<spaces::Spaces>> {
        let own = self
            .own_spaces(cx)
            .filter(|own| own.read(cx).in_group(group).is_some());
        let members: Vec<_> = self
            .stores
            .iter()
            .filter(|store| {
                store.read(cx).remote_host_id().is_some_and(|id| {
                    hosts.iter().any(|host| {
                        host.host_id == id && host.space_id.is_none() && host.group(group).is_some()
                    })
                })
            })
            .cloned()
            .collect();
        own.into_iter()
            .chain(
                members
                    .iter()
                    .filter_map(|store| spaces::for_store(store, cx)),
            )
            .collect()
    }

    fn known_group(
        &self,
        hosts: &[PairedHost],
        group: &str,
        cx: &mut ClientUi,
    ) -> Option<(Model<spaces::Spaces>, tcode_protocol::GroupInfo)> {
        self.group_spaces(hosts, group, cx)
            .into_iter()
            .find_map(|spaces| {
                let info = spaces.read(cx).in_group(group)?.clone();
                Some((spaces, info))
            })
    }

    fn latest_tcode(&self, cx: &ClientUi) -> Option<String> {
        let device = self
            .client(cx)
            .app_update()
            .and_then(|update| update.status().latest);
        self.stores
            .iter()
            .filter_map(|store| store.read(cx).tcode_update_status().latest)
            .chain(device)
            .reduce(|newest, version| {
                if tcode_protocol::is_newer(&version, &newest) {
                    version
                } else {
                    newest
                }
            })
    }

    fn update_offer(
        &self,
        host: &PairedHost,
        latest: Option<&str>,
        cx: &ClientUi,
    ) -> Option<Offer> {
        if host.space_id.is_some() || self.closed(host, None, cx) {
            return None;
        }
        let latest = latest?;
        match &host.version {
            Some(version) => offer(version, true, latest),
            None => Some(Offer::Update(latest.to_owned())),
        }
    }

    fn update_host(&self, host: PairedHost, version: String, now: bool, cx: &mut ModelCx<Self>) {
        let client = self.client(cx);
        let id = host.host_id.clone();
        let ask: updates::Ask = Rc::new(move |request, _| {
            let asked = client.request_update(&host, request);
            let host = host.clone();
            Box::pin(async move {
                asked
                    .await
                    .map_err(|reason| failure_description(&reason, Some(&host), false))
            })
        });
        self.updates
            .update(cx, |updates, cx| updates.start(id, version, now, ask, cx));
    }

    fn updates_group(
        &self,
        hosts: &[PairedHost],
        latest: Option<&str>,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let offered: Vec<PairedHost> = hosts
            .iter()
            .filter(|host| {
                matches!(self.update_offer(host, latest, cx), Some(Offer::Update(_)))
                    && !self.updates.read(cx).underway(&host.host_id)
            })
            .cloned()
            .collect();
        let release = Updater::own(&self.stores, cx).filter(|_| offered.is_empty());
        let release = crate::motion::shown_if("hosts-release", release.is_some(), window, cx)
            .and_then(|shown| Some(shown.fold(self.release_row(latest, compact, cx)?)));
        let offered = crate::motion::shown(
            "hosts-updates",
            latest
                .filter(|_| !offered.is_empty())
                .map(|version| (version.to_owned(), offered)),
            window,
            cx,
        )
        .map(|shown| {
            let (version, offered) = shown.value.clone();
            shown.fold(self.offered_row(version, offered, compact, cx))
        });
        (release.is_some() || offered.is_some())
            .then(|| kids!(vstack().fill_width(), ..release, ..offered).widget())
    }

    fn offered_row(
        &self,
        version: String,
        offered: Vec<PairedHost>,
        compact: bool,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        kids!(
            flat_row(compact, cx).dbg("hosts-updates"),
            block()
                .grow_min()
                .text_body(compact, cx)
                .child(updates::title(offered.len(), &version)),
            outlined_action(Button::new_dbg("hosts-update-all"), compact, cx)
                .label(t!("updates.all"))
                .on_activate(cx.handler(move |panel, _, _, cx| {
                    for host in &offered {
                        panel.update_host(host.clone(), version.clone(), false, cx);
                    }
                }))
        )
    }

    fn release_row(
        &self,
        latest: Option<&str>,
        compact: bool,
        cx: &mut ModelCx<Self>,
    ) -> Option<crate::scene::Block> {
        let updater = Updater::own(&self.stores, cx)?;
        let status = updater.status(cx);
        let title = match latest {
            Some(version) => ts!("updates.latest", version = version),
            None => tr_s!("settings.about.unchecked"),
        };
        let line = if status.checking {
            Some(tr_s!("settings.about.checking"))
        } else if let Some(error) = &status.check_error {
            Some(tr_s!("settings.about.check_failed", error = error))
        } else {
            updater
                .checked_ago(cx)
                .map(|ago| ts!("updates.checked", ago = ago))
        };
        Some(kids!(
            flat_row(compact, cx).dbg("hosts-release"),
            vstack()
                .grow_min()
                .child(block().text_body(compact, cx).child(title))
                .children(line.map(|line| crate::typography::secondary(line, compact, cx))),
            outlined_action(Button::new_dbg("hosts-check-updates"), compact, cx)
                .loading(status.checking)
                .label(tr!("settings.about.check"))
                .on_activate(move |_, _, cx| updater.check(cx))
        ))
    }

    fn store_of(&self, host: &HostKey, cx: &ClientUi) -> Option<&Model<WorkspaceStore>> {
        self.stores
            .iter()
            .find(|store| store.read(cx).host_key() == *host)
    }

    fn remote_store(&self, host_id: &str, cx: &ClientUi) -> Option<&Model<WorkspaceStore>> {
        self.store_of(&HostKey::Remote(host_id.to_owned()), cx)
    }

    fn closed(&self, host: &PairedHost, group: Option<&str>, cx: &ClientUi) -> bool {
        let claimed = match group {
            Some(id) => host.group(id).is_some_and(crate::workspace::closed_towards),
            None => crate::workspace::closed(host),
        };
        claimed
            || crate::machines::invisible(&host.host_id, cx)
            || self
                .remote_store(&host.host_id, cx)
                .is_some_and(|store| store.read(cx).closed_to_devices())
    }

    fn own(&mut self, cx: &mut ModelCx<Self>) -> OwnMachine {
        let spaces = self.own_spaces(cx);
        self.own_observer.watch(spaces.as_ref(), cx);
        let (roles, groups) = spaces
            .map(|spaces| {
                let spaces = spaces.read(cx);
                (spaces.roles(), spaces.groups().to_vec())
            })
            .unwrap_or_default();
        let row = groups
            .iter()
            .flat_map(|group| &group.machines)
            .find(|machine| machine.this_machine);
        OwnMachine {
            title: row
                .map(|machine| machine.title().to_owned())
                .or_else(|| local_machine_name(cx))
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| ts!("this_computer"))
                .into(),
            icon: row.and_then(|machine| machine.icon.clone()),
            roles,
            groups,
        }
    }

    fn own_square(own: &OwnMachine, compact: bool, cx: &ClientUi) -> crate::scene::Block {
        let face = match &own.icon {
            Some(icon) => MachineFace::named(&own.title, Some(icon)),
            None => MachineFace::Glyph(IconName::Laptop),
        };
        machine_square(&face, square_size(compact), cx)
    }

    fn local_row(
        &self,
        own: &OwnMachine,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let failure = self.local_failure.clone();
        let failed = failure.is_some();
        let failure =
            crate::motion::shown("hosts-local-failure", failure, window, cx).map(|shown| {
                shown.fold(
                    block()
                        .dbg("hosts-local-failure")
                        .text_secondary(compact, cx)
                        .ink(cx.theme().danger_foreground)
                        .child(t!("local.unavailable", reason = shown.value.clone())),
                )
            });
        let actions =
            crate::motion::shown_if("hosts-local-actions", failed, window, cx).map(|shown| {
                shown.fade(kids!(
                    hstack().gap(8.0),
                    Button::new_dbg("hosts-local-retry")
                        .primary()
                        .compact()
                        .label(t!("local.retry"))
                        .on_activate(|_, window, cx| {
                            let request = cx.global::<ClientAttachment>().requester();
                            request(HostRequest::Open(AttachmentTarget::Local), window, cx);
                        }),
                    Button::new("hosts-local-quit")
                        .compact()
                        .label(tr!("quit.confirm"))
                        .on_activate(|_, window, cx| {
                            window.dispatch_action(Box::new(crate::shell::Quit), cx);
                        })
                ))
            });
        let version = tcode_protocol::app_version();
        let standing = self
            .latest_tcode(cx)
            .and_then(|latest| updates::standing(version, &latest));
        let lines = own
            .roles
            .map(roles_line)
            .into_iter()
            .chain(self.own_link_down(cx))
            .chain(fact_lines(
                vec![format!("Tcode {version}")],
                standing,
                compact,
            ))
            .map(|line| secondary_line(line, compact, cx))
            .chain(failure)
            .collect();
        let settings = (own_machine(cx) && !failed).then(|| self.local_controls(compact, cx));
        kids!(
            flat_entry("hosts-local".into(), own.title.clone(), compact, cx),
            if !failed => flat_hover(cx),
            Self::own_square(own, compact, cx),
            flat_body(own.title.clone(), false, Vec::new(), lines, compact, cx),
            ..settings,
            ..actions
        )
        .when(!failed, |row| {
            row.on_activate(cx.handler(|panel, _, window, cx| {
                panel.select(WorkspaceScope::Local, None, window, cx);
            }))
        })
        .widget()
    }

    fn own_link_down(&self, cx: &ClientUi) -> Option<String> {
        let store = self.store_of(&HostKey::Local, cx)?.read(cx);
        let down = matches!(
            store.connection_state(),
            tcode_client::ConnectionState::Reconnecting { .. }
                | tcode_client::ConnectionState::Offline { .. }
        );
        (store.is_remote() && down).then(|| connection_detail(store, cx))
    }

    fn local_controls(&self, compact: bool, cx: &mut ModelCx<Self>) -> crate::scene::Block {
        let invite = outlined_action(Button::new_dbg("hosts-invite"), compact, cx)
            .label(t!("invite.action"))
            .on_activate(cx.handler(|panel, _, window, cx| panel.invite_here(window, cx)));
        kids!(
            controls(),
            invite,
            quiet_action(Button::new_dbg("hosts-remote-settings"), compact, cx)
                .label(t!("settings"))
                .on_activate(cx.handler(|panel, _, _, cx| {
                    panel.window_state.update(cx, |state, cx| {
                        state.pending_settings_section = Some("remote".into());
                        state.open_settings_on(HostKey::Local, cx);
                    });
                }))
        )
    }

    fn group_header(&self, group: &Group<'_>, compact: bool, cx: &mut ModelCx<Self>) -> Widget {
        let id = group.id.to_owned();
        let opens = group.includes_local
            || group.machines.iter().any(|host| {
                !crate::machines::hidden(&host.host_id, cx)
                    && !self.closed(host, Some(group.id), cx)
            });
        let manager = if group.includes_local {
            Some(HostKey::Local)
        } else {
            group
                .machines
                .iter()
                .filter_map(|host| self.remote_store(&host.host_id, cx))
                .find(|store| store.read(cx).can_manage_host())
                .map(|store| store.read(cx).host_key())
        };
        let scope = id.clone();
        let (invite_id, invite_name) = (id.clone(), group.name.clone());
        let buttons = manager.map(|manager| {
            let managed = id.clone();
            kids!(
                controls(),
                quiet_action(Button::new_dbg(ss!("host-group-invite-{id}")), compact, cx)
                    .label(t!("group_invite"))
                    .on_activate(cx.handler(move |panel, _, window, cx| {
                        panel.invite_to_group(&invite_id, invite_name.clone(), window, cx)
                    })),
                quiet_action(Button::new_dbg(ss!("host-group-manage-{id}")), compact, cx)
                    .label(t!("manage"))
                    .on_activate(cx.handler(move |panel, _, _, cx| {
                        open_group_page(&panel.window_state, manager.clone(), managed.clone(), cx)
                    }))
            )
        });
        kids!(
            crate::material::accessible_clickable(
                flat_heading(cx),
                ss!("host-group-{id}"),
                fuju::Role::Button,
                group.name.clone(),
                cx,
            )
            .dbg(format!("host-group-{id}"))

            .when(compact, |heading| {
                heading.min_height(crate::material::TOUCH_TARGET)
            }),
            if opens => flat_hover(cx),
            flat_caption(group.name.clone(), cx),
            tag(t!("group_section"), cx),
            block().grow(),
            ..buttons
        )
        .when(opens, |header| {
            header.on_activate(cx.handler(move |panel, _, window, cx| {
                panel.select(
                    WorkspaceScope::Group {
                        group_id: scope.clone(),
                    },
                    None,
                    window,
                    cx,
                );
            }))
        })
        .widget()
    }

    fn group_section(
        &self,
        group: &Group<'_>,
        own: &OwnMachine,
        saved: &[PairedHost],
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let managed = self.known_group(saved, group.id, cx).is_some();
        let header = self.group_header(group, compact, cx);
        let rows = group
            .machines
            .iter()
            .map(|host| (ss!("host-{}", host.host_id), Some((*host).clone())))
            .chain(group.includes_local.then(|| ("host-local".into(), None)));
        let rows = crate::motion::keyed(
            ss!("hosts-group-{}", group.id),
            rows,
            window,
            cx,
            |_, host: &Option<PairedHost>, window, cx| match host {
                Some(host) => self.host_row(host, Some((group.id, managed)), compact, window, cx),
                None => self.member_row(group, own, compact, cx),
            },
        );
        kids!(
            vstack().fill_width(),
            header,
            rows.render(vstack().fill_width())
        )
        .widget()
    }

    fn member_row(
        &self,
        group: &Group<'_>,
        own: &OwnMachine,
        compact: bool,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let closed = own.roles.is_some_and(|roles| {
            let access = own
                .groups
                .iter()
                .find(|known| known.id == group.id)
                .and_then(|known| known.access)
                .unwrap_or_default();
            roles.towards(access).invisible
        });
        let tags = std::iter::once(t!("this_computer"))
            .chain(closed.then(|| t!("tag.closed")))
            .map(|label| tag(label, cx))
            .collect();
        let scope = group.id.to_owned();
        kids!(
            flat_entry(
                ss!("host-group-local-{}", group.id),
                own.title.clone(),
                compact,
                cx
            ),
            flat_hover(cx),
            Self::own_square(own, compact, cx),
            flat_body(own.title.clone(), false, tags, Vec::new(), compact, cx)
        )
        .on_activate(cx.handler(move |panel, _, window, cx| {
            panel.select(
                WorkspaceScope::Group {
                    group_id: scope.clone(),
                },
                Some(HostKey::Local),
                window,
                cx,
            );
        }))
        .widget()
    }

    fn host_row(
        &self,
        host: &PairedHost,
        group: Option<(&str, bool)>,
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let group_id = group.map(|(id, _)| id);
        let closed = self.closed(host, group_id, cx);
        let hidden = crate::machines::hidden(&host.host_id, cx);
        let store = self.remote_store(&host.host_id, cx);
        let reason = store
            .and_then(|store| connection_failure(store.read(cx).connection_state()))
            .filter(|reason| match reason {
                tcode_client::ConnectionFailure::AccessClosed => closed_as_older(host),
                reason => !closed || reason.is_terminal(),
            });
        let offline = store.is_some_and(|store| {
            matches!(
                store.read(cx).connection_state(),
                tcode_client::ConnectionState::Offline { .. }
            )
        });
        let path = store.and_then(|store| match store.read(cx).connection_state() {
            tcode_client::ConnectionState::Connected { path: Some(path) }
            | tcode_client::ConnectionState::Syncing { path: Some(path) } => {
                Some(path_label(Some(&path)))
            }
            tcode_client::ConnectionState::Connected { path: None }
            | tcode_client::ConnectionState::Syncing { path: None } => {
                Some(tr_s!("remote.state.connected"))
            }
            tcode_client::ConnectionState::Reconnecting { .. } => {
                (!closed).then(|| tr_s!("remote.state.reconnecting"))
            }
            tcode_client::ConnectionState::Offline { .. } => None,
        });
        let needs_pairing = reason == Some(tcode_client::ConnectionFailure::AuthenticationRejected);
        let (name, on) = match &host.space_name {
            Some(space) => (space.clone(), Some(host.title().to_owned())),
            None => (host.title().to_owned(), None),
        };
        let name = SmolStr::from(name);
        let part = |part: &str| match group_id {
            Some(group) => ss!("host-{part}-{}-{group}", host.host_id),
            None => ss!("host-{part}-{}", host.host_id),
        };
        let reason = crate::motion::shown(
            part("reason"),
            reason
                .as_ref()
                .map(|reason| failure_description(reason, Some(host), needs_pairing)),
            window,
            cx,
        )
        .map(|shown| {
            shown.fold(
                block()
                    .text_secondary(compact, cx)
                    .ink(cx.theme().danger_foreground)
                    .child(shown.value.clone()),
            )
        });
        let repair =
            crate::motion::shown_if(part("repair"), needs_pairing, window, cx).map(|shown| {
                shown.fade(
                    outlined_action(Button::new(ss!("repair-{}", host.host_id)), compact, cx)
                        .label(t!("pair_again"))
                        .on_activate(cx.handler(move |panel, _, _, cx| panel.add(cx))),
                )
            });
        let latest = self.latest_tcode(cx);
        let version = host.version.as_ref();
        let facts: Vec<String> = on
            .into_iter()
            .chain(path)
            .chain(
                version
                    .map(|version| version_label(&version.app_version, version.protocol_version)),
            )
            .collect();
        let standing = version
            .zip(latest.as_deref())
            .and_then(|(version, latest)| updates::standing(&version.app_version, latest));
        let mut lines: Vec<_> = fact_lines(facts, standing, compact)
            .into_iter()
            .map(|line| secondary_line(line, compact, cx))
            .collect();
        let offer = self.update_offer(host, latest.as_deref(), cx);
        let updates = self.updates.read(cx);
        let waiting = updates.waiting(&host.host_id);
        let underway = updates.underway(&host.host_id);
        let update = updates
            .line(&host.host_id)
            .or_else(|| match &offer {
                Some(Offer::LeftOut(reason)) => Some(updates::reason_line(reason)),
                _ => None,
            })
            .map(|line| block().text_secondary(compact, cx).child(line).widget());
        lines.extend(update);
        lines.extend(reason);
        let update = match offer {
            Some(Offer::Update(version)) if waiting || !underway => {
                let host = host.clone();
                let label = if waiting {
                    tr_s!("group.machines.update.now")
                } else {
                    tr_s!("group.machines.update.action", version = version.clone())
                };
                Some(
                    outlined_action(Button::new_dbg(part("update")), compact, cx)
                        .label(label)
                        .on_activate(cx.handler(move |panel, _, _, cx| {
                            panel.update_host(host.clone(), version.clone(), waiting, cx)
                        })),
                )
            }
            _ => None,
        };
        let row_id = match group_id {
            Some(group) => ss!("host-{}-in-{group}", host.host_id),
            None => ss!("host-{}", host.host_id),
        };
        let opens = !hidden && !needs_pairing && (!closed || host.paired);
        let (host_id, scope) = (host.host_id.clone(), group_id.map(str::to_owned));
        let muted = offline || hidden || closed;
        let tags = [
            offline.then(|| tr_s!("remote.path.offline")),
            hidden.then(|| ts!("tag.hidden")),
            closed.then(|| ts!("tag.closed")),
        ]
        .into_iter()
        .flatten()
        .map(|label| tag(label, cx))
        .collect();
        let face = MachineFace::named(&name, host.icon.as_deref());
        let menu = self.host_menu(host, group, opens, hidden, part("menu"), compact, cx);
        kids!(
            flat_entry(row_id, name.clone(), compact, cx),
            if opens => flat_hover(cx),
            machine_square(&face, square_size(compact), cx)
                .when(muted, |square| square.ink(cx.theme().muted_foreground)),
            flat_body(name.clone(), muted, tags, lines, compact, cx),
            controls().children(update).children(repair).child(menu)
        )
        .when(opens, |row| {
            row.on_activate(cx.handler(move |panel, _, window, cx| {
                panel.select_machine(&host_id, scope.as_deref(), window, cx);
            }))
        })
        .widget()
    }

    #[allow(clippy::too_many_arguments)]
    fn host_menu(
        &self,
        host: &PairedHost,
        group: Option<(&str, bool)>,
        opens: bool,
        hidden: bool,
        id: SmolStr,
        compact: bool,
        cx: &ClientUi,
    ) -> impl IntoWidget {
        let host_id = host.host_id.clone();
        let linked = self.remote_store(&host_id, cx).is_some();
        let removal = match group {
            Some((group, true)) => Some(Removal::FromGroup(group.to_owned())),
            Some((_, false)) => None,
            None => {
                let own = self.client(cx).local_machine_groups().unwrap_or_default();
                let direct = host
                    .groups
                    .iter()
                    .find(|group| group.direct && own.iter().any(|own| own.id == group.id));
                Some(match direct {
                    Some(group) => Removal::Link(group.id.clone()),
                    None => Removal::Record,
                })
            }
        };
        let label_in = group
            .filter(|(_, managed)| *managed)
            .map(|(group, _)| group.to_owned());
        let scope = group.map(|(group, _)| group.to_owned());
        quiet_action(Button::new_dbg(id), compact, cx)
            .icon(IconName::Ellipsis)
            .aria_label(ts!("actions", name = host.title()))
            .dropdown_menu(move |menu, _, _| {
                let menu = menu
                    .when(opens, |menu| {
                        menu.menu(
                            t!("open"),
                            OpenMachine {
                                host_id: host_id.clone(),
                                group: scope.clone(),
                            },
                        )
                    })
                    .when(linked, |menu| {
                        menu.menu(t!("machine_settings"), MachineSettings(host_id.clone()))
                    })
                    .when_some(label_in.clone(), |menu, group| {
                        menu.menu(
                            tr_s!("machines.label.set"),
                            SetHostLabel {
                                host_id: host_id.clone(),
                                group,
                            },
                        )
                    })
                    .menu(
                        t_if!(hidden, "show_here", "hide_here"),
                        HideMachine {
                            host_id: host_id.clone(),
                            hidden: !hidden,
                        },
                    );
                let host_id = host_id.clone();
                match removal.clone() {
                    Some(Removal::FromGroup(group)) => {
                        menu.menu(t!("forget"), RemoveFromGroup { host_id, group })
                    }
                    Some(Removal::Link(group)) => {
                        menu.menu(t!("forget"), Unlink { host_id, group })
                    }
                    Some(Removal::Record) => menu.menu(t!("forget"), ForgetHost(host_id)),
                    None => menu,
                }
            })
    }

    fn host_rows(
        &self,
        id: &'static str,
        hosts: &[&PairedHost],
        compact: bool,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        crate::motion::keyed(
            id,
            hosts
                .iter()
                .map(|host| (ss!("host-{}", host.host_id), (*host).clone())),
            window,
            cx,
            |_, host, window, cx| self.host_row(host, None, compact, window, cx),
        )
        .render(vstack().fill_width())
    }

    fn add(&self, cx: &mut ModelCx<Self>) {
        self.window_state
            .update(cx, |state, cx| state.go(Destination::Pair, cx));
    }

    pub(crate) fn header_actions(&self, cx: &mut ModelCx<Self>) -> Option<Widget> {
        let compact = self.window_state.read(cx).compact;
        let create = own_machine(cx).then(|| {
            outlined_action(Button::new_dbg("hosts-create-group"), compact, cx)
                .label(t!("create_group"))
                .on_activate(
                    cx.handler(|panel, _, window, cx| match panel.own_spaces(cx) {
                        Some(spaces) => group::open_create(spaces, window, cx),
                        None => window.notify_error(panel.own_unavailable(cx), cx),
                    }),
                )
        });
        Some(
            kids!(
                hstack().fixed().gap(8.0),
                outlined_action(Button::new_dbg("hosts-pair"), compact, cx)
                    .label(t!("add"))
                    .on_activate(cx.handler(|panel, _, _, cx| panel.add(cx))),
                ..create
            )
            .widget(),
        )
    }

    pub(crate) fn render_hosts(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> Widget {
        let compact = self.window_state.read(cx).compact;
        let client = self.client(cx);
        let (saved, unreadable) = match client.load_hosts() {
            Ok(hosts) => (hosts, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        let own_id = client.local_machine_id().ok().flatten();
        let own_groups = client.local_machine_groups().unwrap_or_default();
        let sections = Grouping::of(
            saved
                .iter()
                .filter(|host| Some(host.host_id.as_str()) != own_id.as_deref()),
            &own_groups,
            |_| true,
        );
        let local = cx.global::<ClientAttachment>().can_attach_local();
        let own = self.own(cx);

        let others: Vec<PairedHost> = saved
            .iter()
            .filter(|host| Some(host.host_id.as_str()) != own_id.as_deref())
            .cloned()
            .collect();
        let latest = self.latest_tcode(cx);
        let mut column = vstack()
            .gap(cx.theme().tokens.spacing.lg)
            .children(self.updates_group(&others, latest.as_deref(), compact, window, cx));
        if local {
            let row = self.local_row(&own, compact, window, cx);
            column = column.child(section(t!("this_computer"), row, cx));
        }
        if let Some(error) = &unreadable {
            column = column.child(kids!(
                flat_row(compact, cx).dbg("hosts-unreadable"),
                block()
                    .text_secondary(compact, cx)
                    .ink(cx.theme().danger_foreground)
                    .child(tr!("errors.file_unreadable", error = error))
            ));
        } else if !local && others.is_empty() {
            column = column.child(
                flat_row(compact, cx)
                    .border_top(0.)
                    .child(block().text_secondary(compact, cx).child(t!("empty"))),
            );
        }
        for group in &sections.groups {
            column = column.child(self.group_section(group, &own, &saved, compact, window, cx));
        }
        for (id, caption, hosts) in [
            ("hosts-direct", t!("direct_section"), &sections.direct),
            ("hosts-shared", t!("shared_section"), &sections.spaces),
        ] {
            if !hosts.is_empty() {
                let rows = self.host_rows(id, hosts, compact, window, cx);
                column = column.child(section(caption, rows, cx));
            }
        }
        self.page(column, &self.hosts_scroll, window, cx)
    }

    fn page(
        &self,
        body: crate::scene::Block,
        scroll: &Scroller,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let compact = self.window_state.read(cx).compact;
        let content = on_actions!(
            block()
                .id("hosts-scroll")
                .grow_min_h()
                .fill_width()
                .overflow_y_scroll()
                .track_scroll(scroll),
            cx => Self::on_open, Self::on_machine_settings, Self::on_hide, Self::on_forget,
                Self::on_unlink, Self::on_remove_from_group, Self::on_set_label
        );
        crate::scroll::page_viewport(
            "hosts-scroll-bounce",
            scroll,
            content.child(crate::settings_rows::content_column(
                body,
                compact,
                &self.motion,
                window,
                cx,
            )),
        )
        .widget()
    }

    fn on_open(&mut self, action: &OpenMachine, window: &mut Surface, cx: &mut ModelCx<Self>) {
        self.select_machine(&action.host_id, action.group.as_deref(), window, cx);
    }

    fn on_machine_settings(
        &mut self,
        action: &MachineSettings,
        _: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.window_state.update(cx, |state, cx| {
            state.open_settings_on(HostKey::Remote(action.0.clone()), cx)
        });
    }

    fn on_hide(&mut self, action: &HideMachine, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let request = cx.global::<ClientAttachment>().requester();
        request(
            HostRequest::Hide {
                host_id: action.host_id.clone(),
                hidden: action.hidden,
            },
            window,
            cx,
        );
    }

    fn machine_in_group(
        &self,
        host_id: &str,
        group: &str,
        cx: &mut ClientUi,
    ) -> Option<(
        Model<spaces::Spaces>,
        tcode_protocol::GroupInfo,
        tcode_protocol::GroupMachineInfo,
    )> {
        let saved = self.client(cx).load_hosts().unwrap_or_default();
        let (spaces, info) = self.known_group(&saved, group, cx)?;
        let machine = info.machines.iter().find(|known| known.id == host_id)?;
        let machine = machine.clone();
        Some((spaces, info, machine))
    }

    fn on_set_label(
        &mut self,
        action: &SetHostLabel,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        if let Some((spaces, _, machine)) =
            self.machine_in_group(&action.host_id, &action.group, cx)
        {
            let label = machine.label.as_deref();
            group::open_label(
                spaces,
                vec![action.group.clone()],
                &machine.id,
                &machine.name,
                label,
                window,
                cx,
            );
        }
    }

    fn on_remove_from_group(
        &mut self,
        action: &RemoveFromGroup,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        if let Some((spaces, info, machine)) =
            self.machine_in_group(&action.host_id, &action.group, cx)
        {
            let modern = spaces.read(cx).roles().is_some();
            group::open_remove_machine(spaces, &machine, &info, modern, window, cx);
        }
    }

    fn saved_title(&self, host_id: &str, cx: &ClientUi) -> Option<String> {
        self.client(cx)
            .load_hosts()
            .ok()?
            .into_iter()
            .find(|host| host.host_id == host_id)
            .map(|host| host.title().to_owned())
    }

    fn on_unlink(&mut self, action: &Unlink, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let (Some(name), Some(spaces)) =
            (self.saved_title(&action.host_id, cx), self.own_spaces(cx))
        else {
            return;
        };
        let group = action.group.clone();
        confirm_destructive(
            ts!("forget_title", name = name),
            ts!("unlink_description"),
            ts!("forget"),
            move |window, cx| {
                let left = spaces.update(cx, |spaces, cx| {
                    spaces.act_hosting(
                        tcode_protocol::HostingAction::InGroup {
                            group: group.clone(),
                            action: tcode_protocol::GroupAction::Leave,
                        },
                        cx,
                    )
                });
                report("remote.failed", left, window, cx);
            },
            window,
            cx,
        );
    }

    fn on_forget(&mut self, action: &ForgetHost, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let id = action.0.clone();
        let Some(name) = self.saved_title(&id, cx) else {
            return;
        };
        let panel = cx.owner().downgrade();
        confirm_destructive(
            ts!("forget_title", name = name.as_str()),
            ts!("forget_description"),
            ts!("forget"),
            move |window, cx| {
                if let Err(error) = cx.global::<ClientAttachment>().remove_host(&id) {
                    window
                        .notify_error(t!("forget_failed", name = name.as_str(), error = error), cx);
                }
                let _ = panel.update(cx, |_, cx| cx.changed());
            },
            window,
            cx,
        );
    }
}

pub(crate) fn version_label(app_version: &str, protocol_version: u32) -> String {
    if app_version.is_empty() {
        tr!("remote.version.protocol", version = protocol_version).into_owned()
    } else {
        format!("Tcode {app_version}")
    }
}

pub(crate) fn device_label(name: &str, platform: Option<&str>) -> String {
    match platform {
        Some(platform) => format!("{name} · {platform}"),
        None => name.to_owned(),
    }
}

pub(crate) fn path_label(path: Option<&tcode_protocol::PathInfo>) -> String {
    use tcode_protocol::PathKind;
    match path.map(tcode_protocol::PathInfo::kind) {
        None => tr!("remote.path.offline"),
        Some(PathKind::Lan) => tr!("remote.path.lan"),
        Some(PathKind::Tunnel) => tr!("remote.path.tunnel"),
        Some(PathKind::Relay { url, .. }) => match url.and_then(relay_region) {
            Some(region) => tr!("remote.path.relay_region", region = region),
            None => tr!("remote.path.relay"),
        },
    }
    .into_owned()
}

fn relay_region(relay: &str) -> Option<String> {
    let host = url::Url::parse(relay).ok()?.host_str()?.to_owned();
    Some(match host.strip_suffix(".relay.n0.iroh.link") {
        Some(region) => region.to_owned(),
        None => host,
    })
}

pub(crate) fn connection_label(store: &crate::store::WorkspaceStore, cx: &ClientUi) -> String {
    connection_line(store, false, cx)
}

pub(crate) fn connection_label_beside_pair_again(
    store: &crate::store::WorkspaceStore,
    cx: &ClientUi,
) -> String {
    connection_line(store, true, cx)
}

pub(crate) fn connection_detail(store: &crate::store::WorkspaceStore, cx: &ClientUi) -> String {
    match &store.connection_state() {
        tcode_client::ConnectionState::Offline { reason }
        | tcode_client::ConnectionState::Reconnecting {
            reason: Some(reason @ tcode_client::ConnectionFailure::AccessClosed),
            ..
        } => failure_description(reason, saved_of(store, cx).as_ref(), false),
        _ => connection_line(store, false, cx),
    }
}

fn saved_of(store: &crate::store::WorkspaceStore, cx: &ClientUi) -> Option<PairedHost> {
    crate::machines::saved(store.remote_host_id()?, cx)
}

fn connection_line(
    store: &crate::store::WorkspaceStore,
    pair_again_shown: bool,
    cx: &ClientUi,
) -> String {
    use tcode_client::ConnectionState;
    match &store.connection_state() {
        ConnectionState::Connected { path } | ConnectionState::Syncing { path } => match path {
            Some(path) if path.probing_direct => {
                tr_s!("remote.path.probing_direct")
            }
            Some(path) => format!(
                "{} · {}",
                path_label(Some(path)),
                tr!("remote.state.connected")
            ),
            None => tr_s!("remote.state.connected"),
        },
        ConnectionState::Reconnecting {
            reason: Some(reason @ tcode_client::ConnectionFailure::AccessClosed),
            ..
        } => failure_label(reason, saved_of(store, cx).as_ref(), pair_again_shown),
        ConnectionState::Reconnecting { .. } => {
            tr_s!("remote.state.reconnecting")
        }
        ConnectionState::Offline { reason } => format!(
            "{} · {}",
            tr!("remote.path.offline"),
            failure_label(reason, saved_of(store, cx).as_ref(), pair_again_shown)
        ),
    }
}

fn failure_label(
    reason: &tcode_client::ConnectionFailure,
    host: Option<&PairedHost>,
    pair_again_shown: bool,
) -> String {
    use tcode_client::ConnectionFailure::*;
    match reason {
        Unreachable(_) => tr!("remote.failure.unreachable"),
        Timeout => tr!("remote.failure.timeout"),
        AuthenticationRejected if pair_again_shown => {
            tr!("remote.failure.authentication_rejected")
        }
        AuthenticationRejected => format!(
            "{} · {}",
            tr!("remote.failure.authentication_rejected"),
            t!("pair_again")
        )
        .into(),
        ProtocolMismatch(None) => tr!("remote.failure.machine_before_versions"),
        ProtocolMismatch(Some(theirs)) => {
            let version = version_label(&theirs.app_version, theirs.protocol_version);
            if theirs.protocol_version < tcode_protocol::MIN_PROTOCOL_VERSION {
                tr!("remote.failure.machine_too_old", version = version)
            } else {
                tr!("remote.failure.app_too_old", version = version)
            }
        }
        HostClosed => tr!("remote.failure.host_closed"),
        AccessClosed if host.is_some_and(closed_as_older) => tr!("remote.failure.closed_older"),
        AccessClosed => tr!("remote.failure.closed"),
    }
    .into_owned()
}

pub(crate) fn connection_failure(
    state: tcode_client::ConnectionState,
) -> Option<tcode_client::ConnectionFailure> {
    match state {
        tcode_client::ConnectionState::Offline { reason } => Some(reason),
        tcode_client::ConnectionState::Reconnecting { reason, .. } => reason,
        _ => None,
    }
}

const ROLES_PROTOCOL: u32 = 45;

fn closed_as_older(host: &PairedHost) -> bool {
    !host.groups.iter().any(crate::workspace::closed_towards)
        && host
            .version
            .as_ref()
            .is_some_and(|version| version.protocol_version < ROLES_PROTOCOL)
}

fn failure_description(
    reason: &tcode_client::ConnectionFailure,
    host: Option<&PairedHost>,
    pair_again_shown: bool,
) -> String {
    match reason {
        tcode_client::ConnectionFailure::Unreachable(Some(cause)) => {
            tr_s!("remote.failure.unreachable_cause", reason = cause)
        }
        tcode_client::ConnectionFailure::AccessClosed if host.is_some_and(closed_as_older) => {
            tr_s!("remote.failure.closed_older_hint")
        }
        tcode_client::ConnectionFailure::AccessClosed => tr_s!("remote.failure.closed_hint"),
        reason => failure_label(reason, host, pair_again_shown),
    }
}

#[cfg(test)]
mod tests;
