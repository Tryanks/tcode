use crate::ui_prelude::*;
use std::rc::Rc;

use gpui::MouseButton;
use gpui::ScrollHandle;
use gpui::Subscription;
use gpui_base::InteractiveElementExt as _;
use tcode_client::host::ClientHost;
use tcode_client::pairing::PairedHost;

use crate::material::{
    CARD_INSET, COMPACT_PAGE_INSET, group_row, group_row_stacked, panel_row, section_gap,
};
use crate::overlay::DialogActions;
use crate::overlay::Notification;
use crate::pairing::PairForm;
use crate::settings_rows::{CONTENT_MAX_WIDTH, settings_group};
use crate::store::{HostKey, WorkspaceStore};
use crate::widgets::input::{Input, InputEvent, InputState};
use crate::widgets::menu::DropdownMenu as _;
use crate::window_state::{Destination, WindowState};

#[cfg(feature = "remote-hosting")]
mod hosting;
#[cfg(feature = "remote-hosting")]
mod traverse;

#[cfg(any(feature = "remote-hosting", target_family = "wasm"))]
mod access;
#[expect(dead_code)]
mod connection;
mod group;
mod qr;
pub(crate) mod spaces;
mod updates;

#[cfg(target_family = "wasm")]
pub(crate) use access::AccessSection;
pub(crate) use group::GroupSection;
#[cfg(feature = "remote-hosting")]
pub use hosting::{HostingPanel, RemoteController, machine_name};
#[cfg(any(feature = "remote-hosting", target_family = "wasm"))]
pub(crate) use spaces::SpacesSection;
#[cfg(feature = "remote-hosting")]
pub use traverse::TraversePanel;

use updates::{Offer, offer};

crate::tr_scope!("hosts.");

pub use crate::attachment::{AttachmentTarget, ClientAttachment, HostRequest, RequestHost};

crate::actions!(tcode_hosts =>
    struct DisconnectHost(String);
    struct MoveHost { host_id: String, earlier: bool }
    struct ForgetHost(String);
    struct SetHostLabel(String);
    struct UpdateHost { host_id: String, version: String, now: bool }
);

pub(crate) fn local_machine_name(cx: &App) -> Option<String> {
    #[cfg(feature = "remote-hosting")]
    {
        cx.try_global::<RemoteController>()
            .map(RemoteController::machine_name)
    }
    #[cfg(not(feature = "remote-hosting"))]
    {
        let _ = cx;
        None
    }
}

fn hosting(cx: &App) -> bool {
    #[cfg(feature = "remote-hosting")]
    {
        cx.try_global::<RemoteController>()
            .is_some_and(RemoteController::is_hosting)
    }
    #[cfg(not(feature = "remote-hosting"))]
    {
        let _ = cx;
        false
    }
}

pub(crate) fn open_in_editor(path: &std::path::Path, cx: &App) -> Option<Result<(), String>> {
    cx.global::<ClientAttachment>().host().open_in_editor(path)
}

pub(crate) struct ZedEntry {
    pub(crate) host: HostKey,
    pub(crate) label: &'static str,
}

impl ZedEntry {
    pub(crate) fn of(store: &WorkspaceStore, cx: &App) -> Option<Self> {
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

    pub(crate) fn current(cx: &App) -> Option<Self> {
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
    window: &mut Window,
    cx: &mut App,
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
    store: &Entity<WorkspaceStore>,
    path: &std::path::Path,
    window: &mut Window,
    cx: &mut App,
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
    window: &mut Window,
    cx: &mut App,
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
                    |text: gpui::SharedString| crate::typography::secondary(text, compact, cx);
                content.child(
                    kids!(v_flex()
                        .gap_3()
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
                                .on_click(clone_move!(toggle => move |checked: &bool, window, _| {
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
                    .on_click(move |_, window, cx| {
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
    window: &mut Window,
    cx: &mut App,
) {
    let opening = cx.foreground_executor().spawn(editor.open(target));
    report("editor.zed.open_failed", opening, window, cx);
}

fn report<T: 'static>(
    failed: &'static str,
    task: gpui::Task<Result<T, String>>,
    window: &mut Window,
    cx: &mut App,
) {
    window.report_err(task, move |error| tr!(failed, error = error).into(), cx);
}

#[cfg(any(feature = "remote-hosting", target_family = "wasm"))]
fn sync_countdown<V: 'static>(
    ticker: &mut Option<gpui::Task<()>>,
    live: bool,
    cx: &mut Context<V>,
) {
    match (live, ticker.is_some()) {
        (true, false) => {
            *ticker = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(1))
                        .await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }));
        }
        (false, true) => *ticker = None,
        _ => {}
    }
}

fn footnote_with_docs(
    text: impl Into<SharedString>,
    anchor: &str,
    compact: bool,
    cx: &App,
) -> gpui::Div {
    crate::settings_rows::footnote(text, compact, cx)
        .flex()
        .flex_col()
        .items_start()
        .gap_1()
        .child(crate::settings_rows::external_link(
            format!("remote-docs-{anchor}"),
            tr!("remote.learn_more").into(),
            format!("https://github.com/Tryanks/tcode/blob/main/docs/remote.md#{anchor}"),
        ))
}

fn confirm_destructive(
    title: String,
    description: String,
    action: String,
    on_ok: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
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

type Submit = Rc<dyn Fn(&mut Window, &mut App) -> bool>;

#[allow(clippy::type_complexity)]
fn open_input_dialog(
    info: (&'static str, String, SharedString),
    field: Entity<InputState>,
    body: Option<(Option<&'static str>, Rc<dyn Fn(bool, &App) -> AnyElement>)>,
    submit: impl Fn(String, &mut Window, &mut App) -> bool + 'static,
    window: &mut Window,
    cx: &mut App,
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
                            v_flex().gap_3().when_some(*selector, |col, s| col.dbg(s)),
                            Input::new(&input),
                            extra(compact, cx)
                        )
                        .into_any_element(),
                        None => Input::new(&input).into_any_element(),
                    })
                }),
            id,
            confirm.clone(),
            action.clone(),
        )
    });
    field.update(cx, |field, cx| field.focus(window, cx));
}

fn secondary_line(text: impl Into<SharedString>, compact: bool, cx: &App) -> AnyElement {
    div()
        .text_secondary(compact, cx)
        .overflow_hidden()
        .child(fade_text(text.into()))
        .into_any_element()
}

fn entry_body(title: SharedString, lines: Vec<AnyElement>, cx: &App) -> gpui::Div {
    kids!(
        v_flex().grow_min().gap_xxs(cx),
        div()
            .text_title(cx)
            .overflow_hidden()
            .child(fade_text(title)),
        ..lines
    )
}

fn submit_actions(
    dialog: crate::overlay::Dialog,
    id: &'static str,
    confirm: SharedString,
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
                .on_click(move |_, window, cx| {
                    if submit(window, cx) {
                        window.close_dialog(cx);
                    }
                }),
        ))
}

struct GroupHeader<'a> {
    id: &'a str,
    name: SharedString,
    total: usize,
    includes_local: bool,
    active: bool,
}

type Row = crate::material::Clickable<gpui::Div>;

fn group_entry(
    id: impl Into<gpui::ElementId>,
    label: SharedString,
    compact: bool,
    cx: &App,
) -> Row {
    panel_row(id, label, compact, cx).px(px(CARD_INSET))
}

pub struct RemotePanel {
    stores: Vec<Entity<WorkspaceStore>>,
    local_failure: Option<String>,
    window_state: Entity<WindowState>,
    form: PairForm,
    pairing: bool,
    focus_invitation: bool,
    fixed_machine: bool,
    hosts_scroll: ScrollHandle,
    pair_scroll: ScrollHandle,
    #[cfg(feature = "remote-hosting")]
    invitation_ticker: Option<gpui::Task<()>>,
    #[cfg(feature = "remote-hosting")]
    space_qr: Option<String>,
    #[cfg(feature = "remote-hosting")]
    spaces_observer: spaces::SpacesObserver,
    motion: crate::motion::owned::Owned,
    updates: Entity<updates::MachineUpdates>,
    _subscriptions: Vec<Subscription>,
}

impl RemotePanel {
    pub fn new(
        window_state: Entity<WindowState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fixed_machine = cx.global::<ClientAttachment>().host().fixed_machine();
        let form = PairForm::new(window, cx);
        let updates = updates::MachineUpdates::shared(cx);
        let subscriptions = vec![
            cx.observe(&updates, |_, _, cx| cx.notify()),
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
                        if this.form.should_submit(cx) {
                            this.submit(window, cx);
                        }
                        cx.notify();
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
                    InputEvent::Change => cx.notify(),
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
            fixed_machine,
            hosts_scroll: ScrollHandle::new(),
            pair_scroll: ScrollHandle::new(),
            #[cfg(feature = "remote-hosting")]
            invitation_ticker: None,
            #[cfg(feature = "remote-hosting")]
            space_qr: None,
            #[cfg(feature = "remote-hosting")]
            spaces_observer: spaces::SpacesObserver::default(),
            motion: Default::default(),
            updates,
            _subscriptions: subscriptions,
        }
    }

    pub fn set_stores(&mut self, stores: Vec<Entity<WorkspaceStore>>, cx: &mut Context<Self>) {
        self.stores = stores;
        cx.notify();
    }

    pub(crate) fn set_local_failure(&mut self, reason: Option<String>, cx: &mut Context<Self>) {
        self.local_failure = reason;
        cx.notify();
    }

    pub(crate) fn set_pairing_error(&mut self, error: Option<String>) {
        self.form.error = error;
    }

    fn client(&self, cx: &App) -> Rc<dyn ClientHost> {
        cx.global::<ClientAttachment>().host()
    }

    fn scan(&mut self, cx: &mut Context<Self>) {
        let host = self.client(cx);
        self.form.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let scanned = host.scan_qr().await;
            let _ = this.update_in(cx, |panel, window, cx| {
                match scanned {
                    Ok(Some(value)) => {
                        if panel.form.fill_invite(&value, window, cx) {
                            panel.submit(window, cx);
                        } else {
                            panel.form.error = Some(ts!("pair.bad_invite"));
                        }
                    }
                    Ok(None) => {}
                    Err(error) => panel.form.error = Some(crate::i18n::device_failure(&error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn submit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let client = self.client(cx);
        let Some((request, address, generation)) = self.form.begin_pair(cx) else {
            return;
        };
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = client.pair(request, address).await;
            let _ = this.update_in(cx, |panel, window, cx| {
                panel.finish_pair(generation, result, window, cx);
            });
        })
        .detach();
    }

    fn finish_pair(
        &mut self,
        generation: u64,
        result: Result<PairedHost, tcode_client::pairing::PairError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(host) = self.form.finish_pair(generation, result) {
            if let Some(message) = crate::pairing::joined_message(&host) {
                window.push_notification(Notification::success(message), cx);
            }
            let attachment = cx.global::<ClientAttachment>();
            if let Err(error) = attachment.save_host(host.clone()) {
                window.notify_error(t!("pair.unsaved", name = host.title(), error = error), cx);
            }
            let attachment = cx.global::<ClientAttachment>();
            let request = attachment.requester();
            request(HostRequest::Paired(Box::new(host)), window, cx);
        }
        cx.notify();
    }

    fn latest_tcode(&self, cx: &App) -> Option<String> {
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

    fn update_offer(&self, host: &PairedHost, latest: Option<&str>) -> Option<Offer> {
        if self.fixed_machine {
            return None;
        }
        let latest = latest?;
        match &host.version {
            Some(version) if host.space_id.is_none() => offer(version, true, latest),
            None if host.space_id.is_none() => Some(Offer::Update(latest.to_owned())),
            _ => None,
        }
    }

    fn update_host(&self, host: PairedHost, version: String, now: bool, cx: &mut Context<Self>) {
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

    fn on_update_host(&mut self, action: &UpdateHost, _: &mut Window, cx: &mut Context<Self>) {
        let host = self
            .client(cx)
            .load_hosts()
            .unwrap_or_default()
            .into_iter()
            .find(|host| host.host_id == action.host_id);
        if let Some(host) = host {
            self.update_host(host, action.version.clone(), action.now, cx);
        }
    }

    fn updates_group(
        &self,
        hosts: &[PairedHost],
        latest: Option<&str>,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let offered: Vec<PairedHost> = hosts
            .iter()
            .filter(|host| {
                matches!(self.update_offer(host, latest), Some(Offer::Update(_)))
                    && !self.updates.read(cx).underway(&host.host_id)
            })
            .cloned()
            .collect();
        let shown = crate::motion::shown(
            "hosts-updates",
            latest
                .filter(|_| !offered.is_empty())
                .map(|version| (version.to_owned(), offered)),
            window,
            cx,
        )?;
        let (version, offered) = shown.value.clone();
        let title = if offered.len() == 1 {
            ts!("updates.title_one", version = version.clone())
        } else {
            ts!(
                "updates.title",
                count = offered.len(),
                version = version.clone()
            )
        };
        let row = kids!(
            crate::settings_rows::row_frame(compact, cx).dbg("hosts-updates"),
            entry_body(
                title.into(),
                vec![
                    div()
                        .text_secondary(compact, cx)
                        .child(t!("updates.description"))
                        .into_any_element()
                ],
                cx,
            ),
            Button::new_dbg("hosts-update-all")
                .primary()
                .compact()
                .label(t!("updates.all"))
                .on_click(cx.listener(move |panel, _, _, cx| {
                    for host in &offered {
                        panel.update_host(host.clone(), version.clone(), false, cx);
                    }
                }))
        )
        .into_any_element();
        Some(shown.fold(settings_group(t!("updates.section"), vec![row], cx)))
    }

    fn store_of(&self, host: &HostKey, cx: &App) -> Option<&Entity<WorkspaceStore>> {
        self.stores
            .iter()
            .find(|store| store.read(cx).host_key() == *host)
    }

    fn status_glyph(&self, host_id: &str, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = self
            .store_of(&HostKey::Remote(host_id.to_owned()), cx)
            .map(|store| {
                cx.theme()
                    .connection_color(&store.read(cx).connection_state())
            })
            .unwrap_or(cx.theme().success);
        let color = crate::motion::step((ss!("host-status-{host_id}"), "color"), color, window, cx);
        crate::material::status_dot(color)
    }

    fn current_glyph(cx: &App) -> impl IntoElement {
        Icon::new(IconName::Check).flex_none().muted_fg(cx)
    }

    fn local_row(
        &self,
        viewing_group: bool,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Row> {
        cx.global::<ClientAttachment>().can_attach_local().then(|| {
            let current = self.store_of(&HostKey::Local, cx).is_some() && !viewing_group;
            let failure = self.local_failure.clone();
            let failed = failure.is_some();
            let failure =
                crate::motion::shown("hosts-local-failure", failure, window, cx).map(|shown| {
                    shown.fold(
                        div()
                            .dbg("hosts-local-failure")
                            .text_secondary(compact, cx)
                            .text_color(cx.theme().danger_foreground)
                            .child(t!("local.unavailable", reason = shown.value.clone())),
                    )
                });
            let current =
                crate::motion::fade_if("hosts-local-current", current, window, cx, |_, cx| {
                    Self::current_glyph(cx).into_any_element()
                });
            let actions =
                crate::motion::shown_if("hosts-local-actions", failed, window, cx).map(|shown| {
                    shown.fade(kids!(
                        h_flex().gap_2(),
                        Button::new_dbg("hosts-local-retry")
                            .primary()
                            .compact()
                            .label(t!("local.retry"))
                            .on_click(|_, window, cx| {
                                let request = cx.global::<ClientAttachment>().requester();
                                request(HostRequest::Open(AttachmentTarget::Local), window, cx);
                            }),
                        Button::new("hosts-local-quit")
                            .compact()
                            .label(tr!("quit.confirm"))
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(crate::shell::Quit), cx);
                            })
                    ))
                });
            kids!(
                group_entry("hosts-local", t!("this_computer").into(), compact, cx,),
                entry_body(
                    t!("this_computer").into(),
                    failure.into_iter().collect(),
                    cx,
                ),
                ..current,
                ..actions
            )
            .when(!failed, |row| {
                row.on_click(|_, window, cx| {
                    let request = cx.global::<ClientAttachment>().requester();
                    request(HostRequest::Open(AttachmentTarget::Local), window, cx);
                })
            })
        })
    }

    fn group_header_row(
        &self,
        group: GroupHeader<'_>,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let subtitle: SharedString = if group.includes_local {
            ts!("group_machines_with_local", count = group.total).into()
        } else if group.total == 1 {
            t!("group_machine_one").into()
        } else {
            ts!("group_machines", count = group.total).into()
        };
        let current = crate::motion::shown_if(
            ss!("host-group-current-{}", group.id),
            group.active,
            window,
            cx,
        )
        .map(|shown| shown.fade(Self::current_glyph(cx)));
        let open_id = group.id.to_owned();
        let selector = format!("host-group-{}", group.id);
        kids!(
            group_entry(
                SharedString::from(selector.clone()),
                group.name.clone(),
                compact,
                cx,
            )
            .dbg(selector),
            entry_body(group.name, vec![secondary_line(subtitle, compact, cx)], cx,),
            ..current
        )
        .on_click(move |_, window, cx| {
            let request = cx.global::<ClientAttachment>().requester();
            request(HostRequest::OpenGroup(open_id.clone()), window, cx);
        })
        .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn host_row(
        &self,
        host: &PairedHost,
        current: bool,
        local_group: Option<&str>,
        group_managed: bool,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let reason = if current {
            self.store_of(&HostKey::Remote(host.host_id.clone()), cx)
                .and_then(|store| connection_failure(store.read(cx).connection_state()))
        } else {
            None
        };
        let needs_pairing = reason == Some(tcode_client::ConnectionFailure::AuthenticationRejected)
            && !self.fixed_machine;
        let name = SharedString::from(host.title().to_owned());
        let connect_host = host.clone();
        let part = |part: &str| ss!("host-{part}-{}", host.host_id);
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
                div()
                    .text_secondary(compact, cx)
                    .text_color(cx.theme().danger_foreground)
                    .child(shown.value.clone()),
            )
        });
        let status = crate::motion::fade_if(part("current"), current, window, cx, |window, cx| {
            self.status_glyph(&host.host_id, window, cx)
                .into_any_element()
        });
        let repair =
            crate::motion::shown_if(part("repair"), needs_pairing, window, cx).map(|shown| {
                shown.fade(
                    Button::new(ss!("repair-{}", host.host_id))
                        .primary()
                        .compact()
                        .label(t!("pair_again"))
                        .on_click(cx.listener(move |panel, _, _, cx| {
                            panel
                                .window_state
                                .update(cx, |state, cx| state.go(Destination::Pair, cx));
                        })),
                )
            });
        let mut lines = Vec::new();
        if host.label.is_some() {
            lines.push(secondary_line(
                tr_s!("machines.label.machine_name", name = host.name.as_str()),
                compact,
                cx,
            ));
        }
        if let Some(space) = host.space_name.as_deref() {
            lines.push(secondary_line(
                tr_s!("member.space", space = space),
                compact,
                cx,
            ));
        }
        if let Some(version) = &host.version {
            lines.push(secondary_line(
                version_label(&version.app_version, version.protocol_version),
                compact,
                cx,
            ));
        }
        let offer = self.update_offer(host, self.latest_tcode(cx).as_deref());
        let update = self
            .updates
            .read(cx)
            .line(&host.host_id)
            .or_else(|| match &offer {
                Some(Offer::LeftOut(reason)) => Some(updates::reason_line(reason)),
                _ => None,
            });
        if let Some(update) = update {
            lines.push(
                div()
                    .text_secondary(compact, cx)
                    .child(update)
                    .into_any_element(),
            );
        }
        lines.extend(reason);
        let row = kids!(
            group_entry(ss!("host-{}", host.host_id), name.clone(), compact, cx)
                .dbg(format!("host-{}", host.host_id)),
            entry_body(name.clone(), lines, cx),
            ..status,
            ..repair
        )
        .when(!needs_pairing, |row| {
            row.on_click(move |_, window, cx| {
                let request = cx.global::<ClientAttachment>().requester();
                request(
                    HostRequest::Open(AttachmentTarget::Remote(Box::new(connect_host.clone()))),
                    window,
                    cx,
                );
            })
        })
        .child(self.host_menu(
            host,
            current,
            self.labels(host, local_group, group_managed, cx),
            cx,
        ));
        row.into_any_element()
    }

    fn host_menu(
        &self,
        host: &PairedHost,
        current: bool,
        labels: bool,
        cx: &App,
    ) -> impl IntoElement {
        let host_id = host.host_id.clone();
        let member = host.space_id.is_none() && !host.groups.is_empty();
        let waiting = self.updates.read(cx).waiting(&host.host_id);
        let latest = self.latest_tcode(cx);
        let update = match self.update_offer(host, latest.as_deref()) {
            Some(Offer::Update(version))
                if waiting || !self.updates.read(cx).underway(&host.host_id) =>
            {
                Some(version)
            }
            _ => None,
        };
        let key = HostKey::Remote(host.host_id.clone());
        let place = self
            .stores
            .iter()
            .position(|store| store.read(cx).host_key() == key)
            .filter(|_| self.stores.len() > 1);
        let last = self.stores.len().saturating_sub(1);
        let label = ts!("actions", name = host.title());
        let offered = update.is_some() || labels || place.is_some() || !member;
        div()
            .flex_none()
            .size(px(crate::material::TOUCH_TARGET))
            .center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(offered, |slot| {
                slot.child(
                    Button::new_dbg(ss!("host-menu-{host_id}"))
                        .ghost()
                        .icon(IconName::Ellipsis)
                        .aria_label(label)
                        .dropdown_menu(move |menu, _window, _cx| {
                            let menu = menu
                                .when_some(update.clone(), |menu, version| {
                                    let label = if waiting {
                                        tr_s!("group.machines.update.now")
                                    } else {
                                        tr_s!(
                                            "group.machines.update.action",
                                            version = version.clone()
                                        )
                                    };
                                    menu.menu(
                                        label,
                                        UpdateHost {
                                            host_id: host_id.clone(),
                                            version,
                                            now: waiting,
                                        },
                                    )
                                })
                                .when(labels, |menu| {
                                    menu.menu(
                                        tr_s!("machines.label.set"),
                                        SetHostLabel(host_id.clone()),
                                    )
                                })
                                .when(place.is_some_and(|place| place > 0), |menu| {
                                    menu.menu(
                                        ts!("move_up"),
                                        MoveHost {
                                            host_id: host_id.clone(),
                                            earlier: true,
                                        },
                                    )
                                })
                                .when(place.is_some_and(|place| place < last), |menu| {
                                    menu.menu(
                                        ts!("move_down"),
                                        MoveHost {
                                            host_id: host_id.clone(),
                                            earlier: false,
                                        },
                                    )
                                })
                                .when(current && !member, |menu| {
                                    menu.menu(ts!("disconnect"), DisconnectHost(host_id.clone()))
                                });
                            menu.when(!member, |menu| {
                                menu.menu(ts!("forget"), ForgetHost(host_id.clone()))
                            })
                        }),
                )
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn host_rows(
        &self,
        id: &'static str,
        hosts: Vec<PairedHost>,
        unreadable: Option<&tcode_client::host::FileFailure>,
        local_group_id: Option<&str>,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows: Vec<(SharedString, Option<(PairedHost, bool)>)> = if hosts.is_empty() {
            let key = if unreadable.is_some() {
                "hosts-unreadable"
            } else {
                "hosts-empty"
            };
            vec![(key.into(), None)]
        } else {
            hosts
                .into_iter()
                .map(|host| {
                    let current = self
                        .store_of(&HostKey::Remote(host.host_id.clone()), cx)
                        .is_some();
                    (
                        format!("host-{}", host.host_id).into(),
                        Some((host, current)),
                    )
                })
                .collect()
        };
        crate::motion::keyed(id, rows, window, cx, |_, row, window, cx| match row {
            Some((host, current)) => {
                self.host_row(host, *current, local_group_id, false, compact, window, cx)
            }
            None => match unreadable {
                Some(error) => {
                    crate::material::empty_row(tr!("errors.file_unreadable", error = error), cx)
                        .dbg("hosts-unreadable")
                }
                None => crate::material::empty_row(t!("empty"), cx),
            }
            .text_secondary(compact, cx)
            .into_any_element(),
        })
        .render(v_flex().w_full())
    }

    pub(crate) fn render_hosts(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = self.window_state.read(cx).compact;
        let client = self.client(cx);
        let (hosts, unreadable) = match client.load_hosts() {
            Ok(hosts) => (hosts, None),
            Err(error) => (Vec::new(), Some(error)),
        };
        let preference = crate::device::DevicePreferences::workspace(cx);
        let local_machine_id = client.local_machine_id().ok().flatten();
        let local_groups = client.local_machine_groups().unwrap_or_default();
        let local_group = local_groups.first();
        let can_local = cx.global::<ClientAttachment>().can_attach_local();
        let last_host_id = client.last_host_id();
        let active_scope = crate::workspace::active_scope(&crate::workspace::Device {
            saved: &hosts,
            preference: preference.as_ref(),
            last_host_id: last_host_id.as_deref(),
            local: can_local,
            local_machine_id: local_machine_id.as_deref(),
            local_group_id: local_group.map(|group| group.id.as_str()),
            fixed_machine: self.fixed_machine,
        });
        let viewing_group = matches!(
            active_scope,
            tcode_client::host::WorkspaceScope::Group { .. }
        );
        let local_group_id = local_group.map(|group| group.id.as_str());

        let mut column = v_flex().gap(section_gap(cx));
        let others: Vec<PairedHost> = hosts
            .iter()
            .filter(|host| {
                Some(host.host_id.as_str()) != local_machine_id.as_deref()
                    && crate::workspace::listed(host)
                    && !crate::machines::invisible(&host.host_id, cx)
            })
            .cloned()
            .collect();
        let latest = self.latest_tcode(cx);
        column =
            column.children(self.updates_group(&others, latest.as_deref(), compact, window, cx));

        let mut this_machine: Vec<AnyElement> = Vec::new();
        if let Some(local) = self.local_row(viewing_group, compact, window, cx) {
            this_machine.push(local.into_any_element());
        }
        #[cfg(feature = "remote-hosting")]
        if cx.has_global::<RemoteController>() {
            this_machine.push(self.invitation_row(compact, window, cx));
        }
        if !this_machine.is_empty() {
            column = column.child(settings_group(t!("this_machine_section"), this_machine, cx));
        }
        #[cfg(feature = "remote-hosting")]
        if cx.has_global::<RemoteController>() {
            column = column.children(self.space_links(compact, window, cx));
        }

        let mut group_order: Vec<String> = Vec::new();
        let mut grouped: std::collections::HashMap<String, Vec<PairedHost>> =
            std::collections::HashMap::new();
        let mut standalone: Vec<PairedHost> = Vec::new();
        let mut shared: Vec<PairedHost> = Vec::new();
        for host in hosts {
            if Some(host.host_id.as_str()) == local_machine_id.as_deref() {
                continue;
            }
            if host.space_id.is_some() {
                shared.push(host);
            } else if let Some(group_id) = host.groups.first().map(|group| group.id.clone()) {
                if !crate::workspace::listed(&host) || crate::machines::invisible(&host.host_id, cx)
                {
                    continue;
                }
                if !grouped.contains_key(&group_id) {
                    group_order.push(group_id.clone());
                }
                grouped.entry(group_id).or_default().push(host);
            } else {
                standalone.push(host);
            }
        }

        let card_gap = cx.theme().tokens.spacing.sm;
        let mut yours: Vec<AnyElement> = Vec::new();
        for group_id in &group_order {
            let mut members = grouped.remove(group_id).unwrap_or_default();
            let active = active_scope
                == tcode_client::host::WorkspaceScope::Group {
                    group_id: group_id.clone(),
                };
            if active {
                members.sort_by_key(|host| {
                    let key = HostKey::Remote(host.host_id.clone());
                    self.stores
                        .iter()
                        .position(|store| store.read(cx).host_key() == key)
                        .unwrap_or(self.stores.len())
                });
            }
            let includes_local =
                can_local && local_group.is_some_and(|group| group.id == *group_id);
            let total = members.len() + usize::from(includes_local);
            let group_name: SharedString =
                crate::workspace::group_name(group_id, &members, local_group)
                    .map(str::to_owned)
                    .unwrap_or_else(|| tr_s!("group.section"))
                    .into();
            let header = self.group_header_row(
                GroupHeader {
                    id: group_id,
                    name: group_name,
                    total,
                    includes_local,
                    active,
                },
                compact,
                window,
                cx,
            );
            let group_managed = members.iter().any(|host| {
                self.store_of(&HostKey::Remote(host.host_id.clone()), cx)
                    .is_some_and(|store| store.read(cx).can_manage_host())
            });
            let member_items: Vec<(SharedString, (PairedHost, bool))> = members
                .into_iter()
                .map(|host| {
                    let current = self
                        .store_of(&HostKey::Remote(host.host_id.clone()), cx)
                        .is_some();
                    (format!("host-{}", host.host_id).into(), (host, current))
                })
                .collect();
            let member_rows = crate::motion::keyed(
                ss!("hosts-group-{group_id}"),
                member_items,
                window,
                cx,
                |_, (host, current), window, cx| {
                    self.host_row(
                        host,
                        *current,
                        local_group_id,
                        group_managed,
                        compact,
                        window,
                        cx,
                    )
                },
            );
            yours.push(
                crate::material::group(cx)
                    .child(header)
                    .child(member_rows.render(v_flex().w_full()))
                    .into_any_element(),
            );
        }

        if !standalone.is_empty() || group_order.is_empty() || unreadable.is_some() {
            let saved = self.host_rows(
                "hosts-saved",
                standalone,
                unreadable.as_ref(),
                local_group_id,
                compact,
                window,
                cx,
            );
            yours.push(crate::material::group(cx).child(saved).into_any_element());
        }
        column = column.child(kids!(
            v_flex().dbg("hosts-yours"),
            crate::material::group_caption(t!("saved"), cx),
            v_flex().gap(card_gap).children(yours)
        ));
        if !shared.is_empty() {
            let rows = self.host_rows(
                "hosts-shared",
                shared,
                None,
                local_group_id,
                compact,
                window,
                cx,
            );
            column = column.child(settings_group(t!("shared_section"), vec![rows], cx));
        }
        if !self.fixed_machine {
            column = column.child(self.add_machine(compact, window, cx));
        }
        self.page(column, &self.hosts_scroll, window, cx)
    }

    #[cfg(feature = "remote-hosting")]
    fn invitation_row(
        &mut self,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use hosting::{InvitationOffer, RemoteController};
        let offer = cx
            .try_global::<RemoteController>()
            .map(RemoteController::invitation_offer)
            .unwrap_or(InvitationOffer::NotHosting);
        let live = matches!(offer, InvitationOffer::Live { .. });
        sync_countdown(&mut self.invitation_ticker, live, cx);
        let live = match &offer {
            InvitationOffer::Live {
                invitation,
                remaining,
            } => Some((
                invitation.url(),
                *remaining,
                spaces::local(cx)
                    .and_then(|spaces| spaces.read(cx).group().map(|group| group.name.clone())),
            )),
            _ => None,
        };
        let live = crate::motion::shown("hosts-invite-live", live, window, cx).map(|shown| {
            let (link, remaining, group) = &shown.value;
            shown.fold(access::invitation_card(
                link,
                *remaining,
                group.as_deref(),
                self.motion
                    .reflow_in("hosts-invite-qr", u64::from(compact), window, cx),
                compact,
                hosting::new_invitation(),
                window,
                cx,
            ))
        });
        let expired = crate::motion::fold_if(
            "hosts-invite-expired",
            offer == InvitationOffer::Expired,
            window,
            cx,
            |_, cx| access::expired_invitation_row(compact, hosting::new_invitation(), cx),
        );
        let note = matches!(
            offer,
            InvitationOffer::NotHosting | InvitationOffer::PairingOff
        )
        .then_some(offer == InvitationOffer::PairingOff);
        let note = crate::motion::shown("hosts-invite-note", note, window, cx).map(|shown| {
            let note = if shown.value {
                t!("invite.pairing_off")
            } else {
                t!("invite.disabled")
            };
            shown.fold(kids!(
                crate::settings_rows::row_frame(compact, cx),
                crate::settings_rows::row_labels(note, None, None, compact, cx,),
                Button::new_dbg("hosts-remote-settings")
                    .ghost_outline_compact()
                    .label(t!("invite.open_settings"))
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.window_state.update(cx, |state, cx| {
                            state.pending_settings_section = Some("remote".into());
                            state.open_settings(cx);
                        });
                    }))
            ))
        });
        kids!(v_flex().w_full(), ..live, ..expired, ..note).into_any_element()
    }

    #[cfg(feature = "remote-hosting")]
    fn space_links(
        &mut self,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let spaces = spaces::local(cx);
        self.spaces_observer.watch(spaces.as_ref(), cx);
        spaces.and_then(|spaces| {
            spaces::machine_links(
                &spaces,
                &self.motion,
                self.space_qr.as_deref(),
                |panel: &mut Self, id, cx| {
                    panel.space_qr = (panel.space_qr.as_deref() != Some(id.as_str())).then_some(id);
                    cx.notify();
                },
                compact,
                window,
                cx,
            )
        })
    }

    fn add_machine(
        &self,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scannable = self.client(cx).supports_qr();
        let entry = |id: &'static str, title: SharedString, cx: &mut Context<Self>| {
            kids!(
                group_entry(id, title.clone(), compact, cx).dbg(id),
                div()
                    .grow_min()
                    .text_body(compact, cx)
                    .overflow_hidden()
                    .child(fade_text(title)),
                Icon::new(IconName::ChevronRight).flex_none().muted_fg(cx)
            )
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if scannable {
            rows.push(
                entry("hosts-scan", t!("pair.scan").into(), cx)
                    .on_click(cx.listener(|panel, _, _, cx| panel.scan(cx)))
                    .into_any_element(),
            );
        }
        rows.push(
            entry("hosts-pair", t!("pair.paste").into(), cx)
                .on_click(cx.listener(|panel, _, _, cx| {
                    panel
                        .window_state
                        .update(cx, |state, cx| state.go(Destination::Pair, cx));
                }))
                .into_any_element(),
        );
        let in_row = |line: AnyElement, cx: &App| group_row(cx).child(line);
        rows.extend(self.attempt_status(compact, in_row, window, cx));
        rows.extend(self.address_prompt(true, compact, in_row, window, cx));
        settings_group(t!("pair.title"), rows, cx)
            .dbg("hosts-add-machine")
            .into_any_element()
    }

    fn attempt_status(
        &self,
        compact: bool,
        frame: impl Fn(AnyElement, &App) -> gpui::Div,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let busy =
            crate::motion::shown_if("hosts-pairing", self.form.busy, window, cx).map(|shown| {
                shown.fold(frame(
                    kids!(
                        h_flex()
                            .w_full()
                            .gap_2()
                            .items_center()
                            .text_secondary(compact, cx)
                            .dbg("hosts-pairing"),
                        crate::widgets::spinner::Spinner::new(),
                        div().min_w_0().child(fade_text(t!("pair.connecting")))
                    )
                    .into_any_element(),
                    cx,
                ))
            });
        let error = (!self.form.busy)
            .then(|| {
                self.form
                    .error
                    .clone()
                    .or_else(|| self.form.invalid(cx).then(|| ts!("pair.bad_invite")))
            })
            .flatten();
        let error = crate::motion::shown("hosts-pair-error", error, window, cx).map(|shown| {
            shown.fold(frame(
                div()
                    .w_full()
                    .text_secondary(compact, cx)
                    .min_w_0()
                    .text_color(cx.theme().danger_foreground)
                    .dbg("hosts-pair-error")
                    .child(shown.value.clone())
                    .into_any_element(),
                cx,
            ))
        });
        busy.into_iter().chain(error).collect()
    }

    fn address_prompt(
        &self,
        retry: bool,
        compact: bool,
        frame: impl Fn(AnyElement, &App) -> gpui::Div,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let shown = crate::motion::shown_if(
            "hosts-pair-address",
            self.form.needs_address(cx),
            window,
            cx,
        )?;
        let invalid = self.form.typed_address(cx).is_err();
        let error = if invalid {
            Some(ts!("pair.bad_address"))
        } else {
            self.form.address_error(cx).map(str::to_owned)
        };
        let error =
            crate::motion::shown("hosts-pair-address-error", error, window, cx).map(|shown| {
                shown.fold(
                    div()
                        .pt_1p5()
                        .text_secondary(compact, cx)
                        .min_w_0()
                        .text_color(cx.theme().danger_foreground)
                        .dbg("hosts-pair-address-error")
                        .child(shown.value.clone()),
                )
            });
        let busy = self.form.busy;
        Some(
            shown.fold(frame(
                kids!(v_flex()
                    .w_full()
                    .dbg("hosts-pair-address"), kids!(v_flex()
                            .w_full()
                            .gap_1p5(), crate::typography::body(
                                t!("pair.address"),
                                compact,
                                cx,
                            ), div()
                                    .text_secondary(compact, cx)
                                    .min_w_0()
                                    .child(t!("pair.address_description")), Input::new(&self.form.address)
                                    .placeholder(t!("pair.address_placeholder"))), ..error, if retry => div().pt_1p5().child(
                                Button::new("hosts-pair-retry")
                                    .primary()
                                    .when(compact, |button| button.w_full())
                                    .loading(busy)
                                    .disabled(busy || invalid)
                                    .label(t!("pair.retry"))
                                    .on_click(
                                        cx.listener(|panel, _, window, cx| {
                                            panel.submit(window, cx)
                                        }),
                                    ),
                            ))
                    .into_any_element(),
                cx,
            )),
        )
    }

    pub(crate) fn render_pair(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = self.window_state.read(cx).compact;
        if std::mem::take(&mut self.focus_invitation) {
            self.form
                .invitation
                .update(cx, |input, cx| input.focus(window, cx));
        }
        let busy = self.form.busy;
        let ready = !busy && self.form.request(cx).is_some() && self.form.typed_address(cx).is_ok();
        let scannable = self.client(cx).supports_qr();
        let action = Button::new("hosts-pair-submit")
            .primary()
            .loading(busy)
            .disabled(!ready)
            .label(t!("pair.action"))
            .on_click(cx.listener(|panel, _, window, cx| panel.submit(window, cx)));
        let scan = scannable.then(|| {
            Button::new("hosts-scan")
                .ghost()
                .outline()
                .disabled(busy)
                .label(t!("pair.scan"))
                .on_click(cx.listener(|panel, _, _, cx| panel.scan(cx)))
        });
        let field =
            Input::new(&self.form.invitation).placeholder(t!("pair.invitation_placeholder"));
        let as_is = |line: AnyElement, _: &App| div().w_full().child(line);
        let reflow = self
            .motion
            .reflow_in("hosts-pair", u64::from(compact), window, cx);
        if !compact {
            let form = kids!(
                group_row_stacked(cx),
                crate::settings_rows::row_labels(
                    t!("pair.invitation"),
                    Some(t!("pair.description").into()),
                    None,
                    false,
                    cx,
                ),
                kids!(
                    h_flex().w_full().gap_sm(cx).items_center(),
                    reflow.part("field", div().grow_min().child(field)),
                    ..scan.map(|scan| reflow.part("scan", scan)),
                    reflow.part("action", action)
                ),
                ..self.attempt_status(compact, as_is, window, cx),
                ..self.address_prompt(false, compact, as_is, window, cx)
            );
            let page = v_flex().child(
                crate::material::group(cx)
                    .dbg("hosts-pair-form")
                    .child(form),
            );
            return reflow.render(self.page(page, &self.pair_scroll, window, cx));
        }
        let body = kids!(
            v_flex().gap(section_gap(cx)),
            div()
                .text_secondary(compact, cx)
                .min_w_0()
                .child(t!("pair.description")),
            kids!(
                v_flex().w_full().gap_1p5(),
                crate::typography::caption(fade_text(t!("pair.invitation")), cx,),
                reflow.part("field", field)
            ),
            ..self.attempt_status(compact, as_is, window, cx),
            ..self.address_prompt(false, compact, as_is, window, cx),
            ..scan.map(|scan| reflow.part("scan", scan.w_full()))
        );
        let action = reflow.part("action", action.w_full());
        reflow.render(self.page_with_footer(body, action, window, cx))
    }

    fn page(
        &self,
        body: gpui::Div,
        scroll: &ScrollHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = self.window_state.read(cx).compact;
        crate::scroll::page_viewport(
            "hosts-scroll-bounce",
            scroll,
            div()
                .id("hosts-scroll")
                .grow_min_h()
                .w_full()
                .overflow_y_scroll()
                .lock_scroll_axis()
                .track_scroll(scroll)
                .on_action(cx.listener(Self::on_disconnect))
                .on_action(cx.listener(Self::on_move))
                .on_action(cx.listener(Self::on_forget))
                .on_action(cx.listener(Self::on_set_label))
                .on_action(cx.listener(Self::on_update_host))
                .child(crate::settings_rows::content_column(
                    body,
                    compact,
                    &self.motion,
                    window,
                    cx,
                )),
        )
        .into_any_element()
    }

    fn page_with_footer(
        &self,
        body: gpui::Div,
        action: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        kids!(
            v_flex().size_full(),
            self.page(body, &self.pair_scroll, window, cx),
            h_flex().flex_none().w_full().justify_center().child(
                div()
                    .w_full()
                    .max_w(px(CONTENT_MAX_WIDTH))
                    .px(px(COMPACT_PAGE_INSET))
                    .pb(px(COMPACT_PAGE_INSET))
                    .pt(cx.theme().tokens.spacing.sm)
                    .child(action),
            )
        )
    }

    fn on_disconnect(
        &mut self,
        action: &DisconnectHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = cx.global::<ClientAttachment>().requester();
        request(
            HostRequest::Leave(HostKey::Remote(action.0.clone())),
            window,
            cx,
        );
    }

    fn on_move(&mut self, action: &MoveHost, window: &mut Window, cx: &mut Context<Self>) {
        let request = cx.global::<ClientAttachment>().requester();
        request(
            HostRequest::Move {
                host: HostKey::Remote(action.host_id.clone()),
                earlier: action.earlier,
            },
            window,
            cx,
        );
    }

    fn labels(
        &self,
        host: &PairedHost,
        local_group: Option<&str>,
        group_managed: bool,
        cx: &App,
    ) -> bool {
        cfg!(any(feature = "remote-hosting", target_family = "wasm"))
            && host.space_id.is_none()
            && host.groups.first().is_some_and(|group| {
                (local_group == Some(group.id.as_str()) && hosting(cx))
                    || group_managed
                    || self
                        .store_of(&HostKey::Remote(host.host_id.clone()), cx)
                        .is_some_and(|store| store.read(cx).can_manage_host())
            })
    }

    #[cfg(any(feature = "remote-hosting", target_family = "wasm"))]
    fn on_set_label(&mut self, action: &SetHostLabel, window: &mut Window, cx: &mut Context<Self>) {
        let hosts = self.client(cx).load_hosts().unwrap_or_default();
        let Some(host) = hosts.iter().find(|host| host.host_id == action.0).cloned() else {
            return;
        };
        let Some(group_id) = host.groups.first().map(|group| group.id.clone()) else {
            return;
        };
        #[cfg(feature = "remote-hosting")]
        let local = spaces::local(cx).filter(|local| {
            local
                .read(cx)
                .group()
                .is_some_and(|group| group.id == group_id)
        });
        #[cfg(not(feature = "remote-hosting"))]
        let local: Option<Entity<spaces::Spaces>> = None;
        let stores: Vec<_> = std::iter::once(host.host_id.clone())
            .chain(
                hosts
                    .iter()
                    .filter(|other| {
                        other.space_id.is_none()
                            && other
                                .groups
                                .first()
                                .is_some_and(|group| group.id == group_id)
                    })
                    .map(|other| other.host_id.clone()),
            )
            .filter_map(|id| self.store_of(&HostKey::Remote(id), cx).cloned())
            .collect();
        let Some(spaces) =
            local.or_else(|| stores.iter().find_map(|store| spaces::for_store(store, cx)))
        else {
            return;
        };
        let (name, label) = spaces
            .read(cx)
            .group()
            .filter(|group| group.id == group_id)
            .and_then(|group| {
                group
                    .machines
                    .iter()
                    .find(|machine| machine.id == host.host_id)
            })
            .map_or((host.name.clone(), host.label.clone()), |machine| {
                (machine.name.clone(), machine.label.clone())
            });
        group::open_label(spaces, &host.host_id, &name, label.as_deref(), window, cx);
    }

    #[cfg(not(any(feature = "remote-hosting", target_family = "wasm")))]
    fn on_set_label(&mut self, _: &SetHostLabel, _: &mut Window, _: &mut Context<Self>) {}

    fn on_forget(&mut self, action: &ForgetHost, window: &mut Window, cx: &mut Context<Self>) {
        let id = action.0.clone();
        let Some(name) = self
            .client(cx)
            .load_hosts()
            .ok()
            .and_then(|hosts| hosts.into_iter().find(|host| host.host_id == id))
            .map(|host| host.title().to_owned())
        else {
            return;
        };
        let panel = cx.entity().downgrade();
        let title = ts!("forget_title", name = name.as_str());
        confirm_destructive(
            title,
            ts!("forget_description"),
            ts!("forget"),
            move |window, cx| {
                if let Err(error) = cx.global::<ClientAttachment>().remove_host(&id) {
                    window
                        .notify_error(t!("forget_failed", name = name.as_str(), error = error), cx);
                }
                let _ = panel.update(cx, |_, cx| cx.notify());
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
        Some(PathKind::Relay { url }) => match url.and_then(relay_region) {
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

pub(crate) fn connection_label(store: &crate::store::WorkspaceStore, cx: &App) -> String {
    connection_line(store, false, cx)
}

pub(crate) fn connection_label_beside_pair_again(
    store: &crate::store::WorkspaceStore,
    cx: &App,
) -> String {
    connection_line(store, true, cx)
}

pub(crate) fn connection_detail(store: &crate::store::WorkspaceStore, cx: &App) -> String {
    match &store.connection_state() {
        tcode_client::ConnectionState::Offline { reason }
        | tcode_client::ConnectionState::Reconnecting {
            reason: Some(reason @ tcode_client::ConnectionFailure::AccessClosed),
            ..
        } => failure_description(reason, saved_of(store, cx).as_ref(), false),
        _ => connection_line(store, false, cx),
    }
}

fn saved_of(store: &crate::store::WorkspaceStore, cx: &App) -> Option<PairedHost> {
    crate::machines::saved(store.remote_host_id()?, cx)
}

fn connection_line(
    store: &crate::store::WorkspaceStore,
    pair_again_shown: bool,
    cx: &App,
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
    !host
        .groups
        .first()
        .and_then(|group| group.hidden)
        .is_some_and(|claim| claim.hidden == tcode_protocol::Hidden::FromGroup)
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
