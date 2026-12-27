use std::sync::{Arc, OnceLock};

use tcode_client::HostLink;
use tcode_client::attachment::{AttachmentMessage, AttachmentPolicy, AttachmentSender};
use tcode_protocol::{
    ClientMessage, ClientPayload, Command, CommandResponse, HostMessage, Principal, ProtocolError,
    Query, QueryResponse, decode_client_line,
};
#[cfg(test)]
use tcode_protocol::{EventEnvelope, ServerEvent, Subscription, Topic};
use tcode_services::store::SessionStore;

use crate::app::{AppState, DomainDiff};
use crate::host::{HostCx, HostFn};

#[derive(Default)]
pub struct HostServices {
    pub user_directories: tcode_services::user_files::UserDirectories,
    pub background_startup_probes: bool,
    pub ai_title_generation: bool,
    pub preview: Option<preview_mcp::PreviewMcpServer>,
    pub pull_requests: Option<pull_request_mcp::PullRequestMcpServer>,
    pub computer_use: Option<computer_use_mcp::ComputerUseMcpServer>,
    pub control: Option<control_mcp::ControlMcpServer>,
    pub plugins: Vec<crate::app::PluginSlot>,
    pub mcp_unavailable: Option<String>,
    pub login_shell_unread: Option<String>,
    pub clock: crate::clock::HostClock,
    pub provider_launcher: crate::app::ProviderLauncher,
    pub machines: Option<tcode_client::machines::MachineLink>,
    pub self_update: Option<crate::app::SelfUpdateHost>,
    pub speech: Option<crate::app::SpeechHost>,
}

impl HostServices {
    pub fn start_mcp_servers(&mut self, computer_use: bool) {
        let started = (|| {
            let mut host = mcp_host::Host::bind()?;
            let preview = preview_mcp::start(&mut host);
            let pull_requests = pull_request_mcp::start(&mut host);
            let control = control_mcp::start(&mut host);
            let plugins = crate::app::mount_all(&mut host);
            let computer_use = computer_use.then(|| computer_use_mcp::start(&mut host));
            host.start()?;
            std::io::Result::Ok((preview, pull_requests, control, plugins, computer_use))
        })();
        match started {
            Ok((preview, pull_requests, control, plugins, computer_use)) => {
                self.preview = Some(preview);
                self.pull_requests = Some(pull_requests);
                self.control = Some(control);
                self.plugins = plugins;
                self.computer_use = computer_use;
            }
            Err(error) => self.mcp_unavailable = Some(error.to_string()),
        }
    }
}

type OriginalIngress = (
    String,
    async_channel::Sender<Result<tcode_client::original::OriginalSource, ProtocolError>>,
);

#[derive(serde::Serialize, serde::Deserialize)]
struct OriginalAdmission {
    principal: Principal,
    target: tcode_protocol::OriginalTarget,
}

#[derive(Clone)]
pub struct SpawnedHost {
    originals: async_channel::Sender<OriginalIngress>,
    pub attachments: async_channel::Sender<AttachmentMessage>,
    pub to_host: AttachmentSender,
    pub from_host: async_channel::Receiver<String>,
    pub stopped: async_channel::Receiver<()>,
    link: Arc<OnceLock<HostLink>>,
    #[cfg(any(test, feature = "test-support"))]
    test_mailbox: async_channel::Sender<HostFn>,
}

impl tcode_client::original::OriginalBackend for SpawnedHost {
    fn open(
        &self,
        principal: Principal,
        target: tcode_protocol::OriginalTarget,
    ) -> tcode_client::original::OriginalFuture<'static, tcode_client::original::OriginalSource>
    {
        let ingress = self.originals.clone();
        Box::pin(async move {
            let (answer, result) = async_channel::bounded(1);
            struct Cancel(
                async_channel::Receiver<
                    Result<tcode_client::original::OriginalSource, ProtocolError>,
                >,
            );
            impl Drop for Cancel {
                fn drop(&mut self) {
                    self.0.close();
                }
            }
            let cancel = Cancel(result);
            let request = serde_json::to_string(&OriginalAdmission { principal, target })
                .map_err(tcode_client::original::error)?;
            ingress
                .send((request, answer))
                .await
                .map_err(tcode_client::original::error)?;
            cancel
                .0
                .recv()
                .await
                .map_err(tcode_client::original::error)?
        })
    }
}

impl SpawnedHost {
    pub fn link(&self) -> HostLink {
        self.link
            .get_or_init(|| {
                let link = HostLink::new(self.to_host.clone(), self.from_host.clone());
                smol::spawn({
                    let link = link.clone();
                    async move { link.pump().await }
                })
                .detach();
                link
            })
            .clone()
    }

    pub fn stop(&self) -> impl std::future::Future<Output = ()> + use<> {
        struct Unfinished;
        impl Drop for Unfinished {
            fn drop(&mut self) {
                agent::stop_every_tree();
            }
        }
        let unfinished = Unfinished;
        let to_host = self.to_host.clone();
        let stopped = self.stopped.clone();
        async move {
            let unfinished = unfinished;
            to_host.close();
            let _ = stopped.recv().await;
            std::mem::forget(unfinished);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn shutdown_blocking(&self) -> Result<(), ProtocolError> {
        self.link().shutdown_blocking()?;
        self.stopped.recv_blocking().map_err(transport_error)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_state_for_test<R>(
        &self,
        update: impl FnOnce(&mut AppState, &mut HostCx) -> R + Send + 'static,
    ) -> Result<R, ProtocolError>
    where
        R: Send + 'static,
    {
        let (sender, receiver) = smol::channel::bounded(1);
        self.test_mailbox
            .send(Box::new(move |state, cx| {
                let result = update(state, cx);
                let _ = sender.try_send(result);
            }))
            .await
            .map_err(transport_error)?;
        receiver.recv().await.map_err(transport_error)
    }
}

#[cfg(any(test, feature = "test-support"))]
fn transport_error(error: impl std::fmt::Display) -> ProtocolError {
    ProtocolError::new("transport_closed", error.to_string())
}

struct RunningHost;

static RUNNING_HOSTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl RunningHost {
    fn enter() -> Self {
        RUNNING_HOSTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self
    }
}

impl Drop for RunningHost {
    fn drop(&mut self) {
        if RUNNING_HOSTS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 1 {
            agent::stop_every_tree();
        }
    }
}

pub fn spawn_host(store: SessionStore, mut services: HostServices) -> std::io::Result<SpawnedHost> {
    fn assert_send<T: Send>() {}
    assert_send::<AppState>();

    let (original_tx, original_rx) = async_channel::bounded::<OriginalIngress>(8);
    let (attachment_tx, attachment_rx) = async_channel::unbounded::<AttachmentMessage>();
    let (event_tx, event_rx) = async_channel::unbounded::<String>();
    let (stopped_tx, stopped_rx) = smol::channel::bounded(1);
    let (mailbox_tx, mailbox_rx) = smol::channel::unbounded::<HostFn>();
    let (preview_registration, preview_requests) = match services.preview.take() {
        Some(preview_mcp::PreviewMcpServer {
            url,
            tokens,
            requests,
        }) => (Some((url, tokens)), Some(requests)),
        None => (None, None),
    };

    #[cfg(any(test, feature = "test-support"))]
    let test_mailbox = mailbox_tx.clone();

    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("tcode-host".into())
        .spawn(move || {
            let running = RunningHost::enter();
            let mut state = match AppState::with_ai_titles(
                store,
                services.ai_title_generation,
                services.user_directories,
            ) {
                Ok(state) => state,
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                    return;
                }
            };
            if let Some((url, tokens)) = preview_registration {
                state.attach_preview_mcp(url, tokens);
            }
            if let Some(server) = services.computer_use.take() {
                state.attach_computer_use_mcp(server.url, server.tokens);
            }
            if let Some(server) = services.control.take() {
                state.attach_control_mcp(server);
            }
            state.attach_tcode_plugins(std::mem::take(&mut services.plugins));
            state.mcp_unavailable(services.mcp_unavailable.take());
            state.login_shell_unread(services.login_shell_unread.take());
            state.set_provider_launcher(services.provider_launcher);
            state.attach_machine_link(services.machines.take());
            let mut cx = HostCx::new(mailbox_tx, event_tx, services.clock.clone());
            state.attach_self_update(services.self_update.take(), &mut cx);
            state.follow_machine_roles(&mut cx);
            state.attach_speech(services.speech.take(), &mut cx);
            state.start(&mut cx);
            state.resume_project_moves(&mut cx);
            state.pump_pull_request_requests(services.pull_requests.take(), &mut cx);
            state.start_pull_request_workers(&mut cx);
            state.pump_control_requests(&mut cx);
            state.pump_preview_requests(preview_requests, &mut cx);
            state.resume_undelivered_reports(&mut cx);
            state.continue_on_restart(&mut cx);
            if services.background_startup_probes {
                state.recover_orphaned_worktrees(&mut cx);
                state.refresh_model_catalogs(&mut cx);
                state.refresh_missing_acp_catalogs(&mut cx);
                if state.provider_update_checks_enabled() {
                    state.check_provider_versions(&mut cx);
                }
                state.check_tcode_release_if_enabled(&mut cx);
                state.watch_tcode_releases(&cx);
                state.refresh_provider_usage(&mut cx);
                state.refresh_provider_status(&mut cx);
                state.index_session_search(&mut cx);
            }
            state.start_storage_pass(&mut cx);
            state.sync_terminal_handles();
            state.start_activity(&mut cx);
            let _ = ready_tx.send(Ok(()));
            let mut state =
                smol::block_on(host_loop(state, cx, attachment_rx, mailbox_rx, original_rx));
            drop(running);
            if let Err(error) = state.close_store() {
                log::error!("could not close the session store cleanly: {error}");
            }
            let _ = stopped_tx.send_blocking(());
        })?;
    ready_rx.recv().map_err(|error| {
        std::io::Error::new(
            std::io::ErrorKind::BrokenPipe,
            format!("host failed during startup: {error}"),
        )
    })??;

    Ok(SpawnedHost {
        originals: original_tx,
        to_host: AttachmentSender::new(attachment_tx.clone(), AttachmentPolicy::LOCAL),
        attachments: attachment_tx,
        from_host: event_rx,
        stopped: stopped_rx,
        link: Arc::new(OnceLock::new()),
        #[cfg(any(test, feature = "test-support"))]
        test_mailbox,
    })
}

async fn host_loop(
    mut state: AppState,
    mut cx: HostCx,
    client: async_channel::Receiver<AttachmentMessage>,
    mailbox: smol::channel::Receiver<HostFn>,
    originals: async_channel::Receiver<OriginalIngress>,
) -> AppState {
    let mut domain_diff = DomainDiff::new(&state);
    loop {
        enum Input {
            Client(Result<AttachmentMessage, smol::channel::RecvError>),
            Internal(Result<HostFn, smol::channel::RecvError>),
            Original(OriginalIngress),
        }
        match smol::future::race(async { Input::Client(client.recv().await) }, async {
            smol::future::race(async { Input::Internal(mailbox.recv().await) }, async {
                match originals.recv().await {
                    Ok(request) => Input::Original(request),
                    Err(_) => std::future::pending().await,
                }
            })
            .await
        })
        .await
        {
            Input::Client(message) => match message {
                Ok(AttachmentMessage { line, policy }) => match decode_client_line(&line) {
                    Ok(message) => handle_client_message(&mut state, &mut cx, message, policy),
                    Err(refusal) => cx.send_message(*refusal),
                },
                Err(_) => break,
            },
            Input::Original((request, answer)) => {
                match serde_json::from_str::<OriginalAdmission>(&request) {
                    Ok(request) => {
                        state.start_original(request.principal, request.target, answer, &mut cx)
                    }
                    Err(error) => {
                        let _ = answer.try_send(Err(tcode_client::original::error(error)));
                    }
                }
            }
            Input::Internal(message) => match message {
                Ok(operation) => operation(&mut state, &mut cx),
                Err(_) => break,
            },
        }
        after_input(&mut state, &mut domain_diff, &mut cx);
    }
    mailbox.close();
    while let Ok(operation) = mailbox.try_recv() {
        drop(operation);
    }
    state
}

pub(crate) fn after_input(state: &mut AppState, domain_diff: &mut DomainDiff, cx: &mut HostCx) {
    state.sync_terminal_handles();
    state.reap_terminal_projections();
    state.store_changed_queues(cx);
    state.store_turn_spaces(cx);
    domain_diff.emit_changes(state, cx);
}

pub(crate) fn handle_client_message(
    state: &mut AppState,
    cx: &mut HostCx,
    message: ClientMessage,
    policy: AttachmentPolicy,
) {
    let ClientMessage {
        id,
        payload,
        key,
        principal,
    } = message;
    cx.principal = principal.unwrap_or(Principal::Full);
    cx.space = match &cx.principal {
        Principal::Full | Principal::Machine { .. } | Principal::Viewer { .. } => None,
        Principal::Space { space_id, .. } => Some(space_id.clone()),
    };
    cx.origin = Some(tcode_core::session::MessageOrigin::Human);
    cx.author = match &cx.principal {
        Principal::Full | Principal::Machine { .. } | Principal::Viewer { .. } => None,
        Principal::Space {
            device_id,
            device_name,
            ..
        } => Some(tcode_core::session::Author {
            device_id: device_id.clone(),
            name: device_name.clone(),
        }),
    };
    if !matches!(payload, ClientPayload::Unsubscribe(_)) && state.observe_principal(&cx.principal) {
        state.space_policy_changed(cx);
    }
    let update_from_afar = policy.line_limit().is_some()
        && matches!(
            payload,
            ClientPayload::Query(Query::UpdateTo(_))
                | ClientPayload::Command(Command::ApplyTcodeUpdate { .. })
        );
    let authorized = state.authorize(&cx.principal, &payload, cx).and_then(|()| {
        if update_from_afar && state.remote_updates_refused() {
            Err(ProtocolError::new(
                "updates_off",
                "This machine does not take updates from elsewhere.",
            ))
        } else {
            Ok(())
        }
    });
    if let Err(error) = authorized {
        let reply = if matches!(payload, ClientPayload::Query(_)) {
            HostMessage::QueryResult {
                id,
                result: Err(error),
            }
        } else {
            HostMessage::Ack {
                id,
                result: Err(error),
            }
        };
        cx.send_message(reply);
        cx.principal = Principal::Full;
        cx.author = None;
        cx.space = None;
        cx.origin = None;
        return;
    }
    state.update_asked_from_afar(update_from_afar);
    match payload {
        ClientPayload::Command(command) => {
            let scoped_key = key.filter(|_| command.requires_delivery_key()).map(|key| {
                let (device, key) = key.split_once(':').unwrap_or(("local", &key));
                (device.to_owned(), key.to_owned())
            });
            if let Some((device, key)) = &scoped_key {
                let mut completed = cx.completed.lock().unwrap();
                if let Some(cache) = completed.get_mut(device)
                    && let Some(index) = cache.iter().position(|(cached, _)| cached == key)
                {
                    let cached = cache.remove(index).unwrap();
                    let result = cached.1.clone();
                    cache.push_back(cached);
                    cx.send_message(HostMessage::Ack { id, result });
                    cx.principal = Principal::Full;
                    cx.author = None;
                    cx.space = None;
                    cx.origin = None;
                    return;
                }
            }
            if scoped_key.is_some() && state.leaves_to_the_next_run(&command) {
                cx.principal = Principal::Full;
                cx.author = None;
                cx.space = None;
                cx.origin = None;
                return;
            }
            cx.delivery_key = scoped_key.as_ref().map(|(_, key)| key.clone());
            let outcome = dispatch_command(state, cx, command);
            cx.delivery_key = None;
            match outcome {
                CommandOutcome::Immediate(result) => {
                    complete_command(cx, id, scoped_key, result);
                }
                CommandOutcome::Pending(task) => {
                    let response_cx = cx.clone();
                    cx.spawn_detached(async move {
                        complete_command(&response_cx, id, scoped_key, task.await);
                    });
                }
                CommandOutcome::StoreBarrier(barrier) => {
                    let response_cx = cx.clone();
                    cx.spawn_detached(async move {
                        let result = store_flushed(barrier).await;
                        response_cx.send_message(HostMessage::Ack { id, result });
                    });
                }
            }
        }
        ClientPayload::Query(query) => {
            let task = dispatch_query(state, cx, query, policy);
            let response_cx = cx.clone();
            cx.spawn_detached(async move {
                response_cx.send_message(HostMessage::QueryResult {
                    id,
                    result: task.await,
                });
            });
        }
        ClientPayload::Subscribe(subscription) => {
            state.subscribe(&subscription, cx);
            state.reply_to_subscription(Some(id), subscription, policy.line_limit(), cx);
        }
        ClientPayload::Unsubscribe(subscription) => {
            state.unsubscribe(&subscription, cx);
            cx.send_message(HostMessage::Ack {
                id,
                result: Ok(CommandResponse::Unit),
            });
        }
    }
    state.update_asked_from_afar(false);
    cx.principal = Principal::Full;
    cx.author = None;
    cx.space = None;
    cx.origin = None;
}

async fn store_flushed(
    barrier: smol::channel::Receiver<Result<(), String>>,
) -> Result<CommandResponse, ProtocolError> {
    match barrier.recv().await {
        Ok(Ok(())) => Ok(CommandResponse::Unit),
        Ok(Err(message)) => Err(ProtocolError {
            code: "store_flush_failed".into(),
            message,
        }),
        Err(error) => Err(ProtocolError::new(
            "store_barrier_closed",
            error.to_string(),
        )),
    }
}

fn complete_command(
    cx: &HostCx,
    id: u64,
    scoped_key: Option<(String, String)>,
    result: Result<CommandResponse, ProtocolError>,
) {
    if let Some((device, key)) = scoped_key {
        let mut completed = cx.completed.lock().unwrap();
        let cache = completed.entry(device).or_default();
        cache.push_back((key, result.clone()));
        while cache.len() > 512 {
            cache.pop_front();
        }
    }
    cx.send_message(HostMessage::Ack { id, result });
}

enum CommandOutcome {
    Immediate(Result<CommandResponse, ProtocolError>),
    StoreBarrier(smol::channel::Receiver<Result<(), String>>),
    Pending(crate::host::HostTask<Result<CommandResponse, ProtocolError>>),
}

fn pending_unit(
    cx: &HostCx,
    task: crate::host::HostTask<Result<(), ProtocolError>>,
) -> CommandOutcome {
    CommandOutcome::Pending(
        cx.spawn_background(async move { task.await.map(|()| CommandResponse::Unit) }),
    )
}

macro_rules! dispatch_arm {
    (unit, $resp:ident, $cx:ident, $body:expr) => {{
        $body;
    }};
    (resp, $resp:ident, $cx:ident, $body:expr) => {
        $resp = $body
    };
    (imm, $resp:ident, $cx:ident, $body:expr) => {
        return CommandOutcome::Immediate($body)
    };
    (imm_unit, $resp:ident, $cx:ident, $body:expr) => {
        return immediate_unit($body)
    };
    (pend, $resp:ident, $cx:ident, $body:expr) => {
        return CommandOutcome::Pending($body)
    };
    (pend_unit, $resp:ident, $cx:ident, $body:expr) => {{
        let task = $body;
        return pending_unit($cx, task);
    }};
}

macro_rules! dispatch_commands {
    ($cmd:expr, $resp:ident, $cx:ident; $($kind:ident $var:ident $({ $($f:ident)* })? => $body:expr;)* ; $($tail:tt)*) => {
        match $cmd {
            $(Command::$var $({ $($f),* })? => dispatch_arm!($kind, $resp, $cx, $body),)*
            $($tail)*
        }
    };
}

macro_rules! dispatch_queries {
    ($q:expr, $cx:ident; $($var:ident $({ $($f:ident)* })? => $body:expr;)* ; $($tail:tt)*) => {
        match $q {
            $(Query::$var $({ $($f),* })? => $body,)*
            $($tail)*
        }
    };
}

fn dispatch_command(app: &mut AppState, cx: &mut HostCx, command: Command) -> CommandOutcome {
    app.load_message_target(&command, cx);
    if let Err(error) = app.validate_command_target(&command) {
        return CommandOutcome::Immediate(Err(error));
    }
    let mut response = CommandResponse::Unit;
    dispatch_commands! {
        command, response, cx;
        unit TerminalInput { terminal_id bytes } => app.write_terminal_input(terminal_id, bytes, cx);
        unit ResizeTerminal { terminal_id cols rows cell_width cell_height } => app.resize_terminal(terminal_id, cols, rows, cell_width, cell_height, cx);
        unit ClearTerminal { terminal_id } => app.clear_terminal(terminal_id, cx);
        unit PreviewReply { request_id response } => app.resolve_preview(request_id, response, cx);
        unit ShowPreviewHere { session_id client_id take_over } => if let Err(error) = app.show_preview_here(&session_id, &client_id, take_over, cx) { return CommandOutcome::Immediate(Err(error)); };
        unit ReportPreviewTabs { session_id client_id tabs } => app.report_preview_tabs(&session_id, &client_id, tabs, cx);
        unit ReportPreviewInput { session_id client_id } => app.report_preview_input(&session_id, &client_id, cx);
        resp ApplyPendingRelaunch => { let (section, session_id) = app.apply_pending_relaunch(); CommandResponse::PendingRelaunchSection { section, session_id } };
        resp OpenLatestSession => CommandResponse::SessionId(app.sessions.first().map(|m| m.id.clone()));
        unit ShutdownAllAndFlush => { app.shutdown_all(cx); return CommandOutcome::StoreBarrier(app.store_write_barrier(cx)); };
        pend SuspendThreads { cause } => { let stopped = app.suspend_threads(cause, cx); let host_cx = cx.clone(); cx.spawn_background(async move { let _ = stopped.recv().await; let flushed = host_cx.enqueue_and_wait(|app, cx| app.store_write_barrier(cx)).await.map_err(|()| ProtocolError::new("host_stopped", "The host stopped before the threads were saved."))?; store_flushed(flushed).await }) };
        unit RestoreCutOff { session_ids } => app.restore_cut_off(&session_ids, cx);
        unit DismissCutOff { session_ids } => app.dismiss_cut_off(&session_ids, cx);
        unit ReloadProvider => app.reload_provider(cx);
        pend LinkPullRequest { session_id reference } => app.link_pull_request(&session_id, reference, tcode_core::pull_request::PullRequestSource::Manual, cx);
        imm_unit RefreshPullRequest { session_id key } => app.refresh_pull_request(&session_id, key, cx);
        pend SetPullRequestFilesViewed { session_id key paths viewed } => app.set_pull_request_files_viewed(&session_id, key, paths, viewed, cx);
        pend RunPullRequestAction { session_id key action } => app.run_pull_request_action(&session_id, key, action, cx);
        pend EditPullRequestReviewDraft { session_id key edit } => app.edit_pull_request_review_draft(&session_id, key, edit, cx);
        unit UnlinkPullRequest { session_id key } => app.unlink_pull_request(&session_id, &key, cx);
        imm WatchPullRequest { session_id key watching } => app.watch_pull_request(&session_id, &key, watching, cx);
        unit SetPullRequestWatchesPaused { session_id paused } => app.set_pull_request_watches_paused(&session_id, paused, cx);
        unit RefreshHostCredentials => app.identify_host_credentials(cx);
        pend SetHostToken { host token email } => app.set_host_token(host, token, email, cx);
        pend VerifyHostToken { host token email } => app.verify_host_token(host, token, email, cx);
        unit SetProfileSecret { profile_id name value } => app.set_profile_secret(&profile_id, &name, value.as_deref(), cx);
        unit UpdateProfileSettings { profile_id patch } => app.update_profile_settings(&profile_id, patch, cx);
        unit CreateThirdPartyProfile { provider name base_url model api_key inherit_config } => app.create_third_party_profile(provider, crate::app::NewEndpointProfile { name: &name, base_url: &base_url, model: model.as_deref(), api_key: &api_key }, inherit_config, cx);
        pend CreateAccountProfile { provider name inherit_config } => { let task = app.create_account_profile(provider, &name, inherit_config, cx); cx.spawn_background(async move { task.await.map(CommandResponse::ProfileId) }) };
        pend DeleteProfile { profile_id } => { let removed = app.delete_profile(&profile_id, cx); cx.spawn_background(async move { removed.await; Ok(CommandResponse::Unit) }) };
        unit StartProviderLogin { profile_id } => app.start_provider_login(&profile_id, cx);
        unit SubmitProviderLoginCode { profile_id code } => app.submit_provider_login_code(&profile_id, &code);
        unit CancelProviderLogin { profile_id } => app.cancel_provider_login(&profile_id);
        unit LogoutProvider { profile_id } => app.logout_provider(&profile_id, cx);
        unit RefreshProviderStatus => app.refresh_provider_status(cx);
        unit RefreshProviderUsage => app.refresh_provider_usage(cx);
        unit CheckProviderVersions => { app.check_provider_versions(cx); app.check_tcode_release_if_enabled(cx); };
        unit CheckTcodeUpdate => app.check_tcode_release(cx);
        unit DownloadTcodeUpdate => app.download_tcode_update(cx);
        unit ApplyTcodeUpdate { idle } => app.apply_tcode_update(idle, cx);
        unit OpenTcodeDownload => if let Err(error) = app.open_tcode_download() { return CommandOutcome::Immediate(Err(ProtocolError::new("tcode_download", error))); };
        unit MeasureDiskUsage => app.measure_disk_usage(cx);
        unit DownloadSpeechModel => if let Some(model) = app.speech_model() { model.download(); };
        unit CancelSpeechModelDownload => if let Some(model) = app.speech_model() { model.cancel_download(); };
        unit DeleteSpeechModel => if let Some(model) = app.speech_model() { model.delete(); };
        unit DictationAudio { dictation_id pcm } => app.hear_dictation(&dictation_id, &pcm);
        unit FinishDictation { dictation_id } => app.finish_dictation(&dictation_id);
        unit UpdateProviders { providers } => app.update_providers(providers, cx);
        unit CancelProviderUpdate => app.cancel_provider_update(cx);
        unit SetSidebarCollapsed { collapsed } => app.set_sidebar_collapsed(collapsed, cx);
        unit RunGitAction { session_id action message included feature_branch } => app.run_git_action(&session_id, action, message, included, feature_branch, cx);
        unit RefreshAcpRegistry => app.refresh_acp_registry(cx);
        unit InstallAcpAgent { id } => app.install_acp_agent(id, cx);
        unit CancelAcpInstall { id } => app.cancel_acp_install(&id, cx);
        unit RemoveAcpAgent { id } => app.remove_acp_agent(&id, cx);
        unit AddCustomAcpAgent { name command args } => app.add_custom_acp_agent(name, command, args, cx);
        unit UpdateAcpAgent { id patch } => app.update_acp_agent(&id, patch, cx);
        unit SetActiveAcpAgent { session_id id model } => { app.set_collaboration(&session_id, None, cx); app.set_active_acp_agent(&session_id, &id, model, cx); app.release_policy_holds(&session_id, cx); };
        unit RefreshModels { provider } => app.refresh_models(provider, cx);
        unit RefreshAcpCatalog { id } => app.refresh_acp_catalog(&id, cx);
        unit RefreshProviderPlugins { profile_id cwd } => app.refresh_provider_plugins(&profile_id, cwd, cx);
        imm_unit ResolvePluginChallenge { op_id accept } => app.resolve_plugin_challenge(op_id, accept, cx);
        unit CancelPluginOperation { profile_id } => app.cancel_plugin_operation(&profile_id, cx);
        unit StopPluginListing { profile_id } => app.stop_plugin_listing(&profile_id);
        unit ResetSettings => app.reset_settings(cx);
        unit WriteRelaunchMarker { session_id reopen_settings } => if let Err(error) = app.write_relaunch_marker(session_id.as_deref(), &reopen_settings) { return CommandOutcome::Immediate(Err(ProtocolError::new("relaunch_marker", format!("could not write the relaunch marker: {error}")))); };
        unit ClearRelaunchMarker => if let Err(error) = app.clear_relaunch_marker() { return CommandOutcome::Immediate(Err(ProtocolError::new("relaunch_marker", format!("could not clear the relaunch marker: {error}")))); };
        unit SetTerminalHeight { session_id height } => app.set_terminal_height(&session_id, height, cx);
        unit ToggleTerminalPanel { session_id } => app.toggle_terminal_panel(&session_id, cx);
        unit CloseTerminalPanel { session_id } => app.close_terminal_panel(&session_id, cx);
        unit RestartTerminal { session_id terminal_id } => app.restart_terminal(&session_id, terminal_id, cx);
        unit NewTerminal { session_id } => app.new_terminal(&session_id, cx);
        unit SplitTerminal { session_id direction } => app.split_terminal(&session_id, direction, cx);
        unit ActivateTerminal { session_id terminal_id } => app.activate_terminal(&session_id, terminal_id, cx);
        unit CloseTerminal { session_id terminal_id } => app.close_terminal(&session_id, terminal_id, cx);
        unit CaptureTerminalSelection { session_id terminal_id selection } => app.capture_terminal_selection(&session_id, terminal_id, selection, cx);
        unit RemoveTerminalContext { session_id context_id } => app.remove_terminal_context(&session_id, context_id, cx);
        unit AddReviewComment { session_id comment } => app.add_review_comment(&session_id, comment, cx);
        unit RemoveReviewComment { session_id index } => app.remove_review_comment(&session_id, index, cx);
        unit CycleProjectSort => app.cycle_project_sort(cx);
        unit SetProjectIcon { project_id png } => if let Err(error) = app.set_project_icon(&project_id, png, cx) { return CommandOutcome::Immediate(Err(io_protocol_error(error))); };
        resp CreateProject { root } => match app.create_project(root, cx) { Ok(project_id) => CommandResponse::ProjectId(Some(project_id)), Err(error) => return CommandOutcome::Immediate(Err(error)) };
        pend CreateNewProject { name parent } => { let task = app.create_new_project(name, parent, cx); cx.spawn_background(async move { task.await.map(|id| CommandResponse::ProjectId(Some(id))) }) };
        pend_unit SetProjectRoot { project_id root move_files } => app.set_project_root(&project_id, root, move_files, cx);
        pend StartScratchDraft => { let task = app.start_scratch_draft(cx); cx.spawn_background(async move { task.await.map(|id| CommandResponse::SessionId(Some(id))) }) };
        resp StartExternalImport { project_id threads } => match app.start_external_import(&project_id, threads, cx) { Ok(started) => CommandResponse::ExternalImportStarted(started), Err(error) => return CommandOutcome::Immediate(Err(error)) };
        unit ToggleProjectCollapsed { project_id } => app.toggle_project_collapsed(&project_id, cx);
        unit PatchSettings { patch } => { app.patch_settings(patch, cx); app.space_policy_changed(cx); };
        resp SettleChildren { session_id } => CommandResponse::ChildrenSettled(app.settle_children(&session_id, cx));
        unit SettleSession { session_id } => app.settle_session(&session_id, cx);
        unit SetFollowUp { session_id on note } => app.set_follow_up(&session_id, on, note, cx);
        unit SetParked { session_id parked } => app.set_parked(&session_id, parked, cx);
        unit DismissSettleSuggestion { session_id } => app.dismiss_settle_suggestion(&session_id, cx);
        unit RevokeSelfSettle { session_id } => app.revoke_self_settle(&session_id, cx);
        unit StopWatchingThreads { session_id thread_ids } => app.stop_watching_threads(&session_id, &thread_ids, cx);
        unit CancelAgent { session_id } => app.cancel_child(&session_id, cx);
        pend_unit ControlRemoteChild { session_id machine thread_id op } => app.control_remote_child(&session_id, &machine, &thread_id, op, cx);
        unit SetAutoSettle { session_id enabled } => app.set_auto_settle(&session_id, enabled, cx);
        unit UnsettleSession { session_id } => app.unsettle_session(&session_id, cx);
        unit PinSession { session_id order_key } => app.pin_session(&session_id, order_key, cx);
        unit UnpinSession { session_id } => app.unpin_session(&session_id, cx);
        unit ReorderPinned { session_id order_key } => app.reorder_pinned(&session_id, order_key, cx);
        unit ArchiveSession { session_id } => app.archive_session(&session_id, cx);
        unit UnarchiveSession { session_id } => app.unarchive_session(&session_id, cx);
        unit RenameSession { session_id title } => app.rename_session(&session_id, &title, cx);
        unit RegenerateSessionTitle { session_id } => app.regenerate_session_title(&session_id, cx);
        unit CancelTitleGeneration { session_id } => app.cancel_title_generation(&session_id);
        resp ForkThread { id at } => match at { None => match app.fork_thread(&id, cx) { Ok(forked) => CommandResponse::SessionId(Some(forked)), Err(refusal) => return CommandOutcome::Immediate(Err(ProtocolError::new("fork_unavailable", refusal))) }, Some(at) => match app.fork_thread_at(&id, &at, cx) { Some(forked) => CommandResponse::SessionId(Some(forked)), None => return CommandOutcome::Immediate(Err(ProtocolError::new("fork_unavailable", "This thread cannot be forked through that turn now."))) } };
        pend_unit MoveSession { session_id project_id cwd } => app.move_session(session_id, project_id, cwd, cx);
        unit MergeWorktree { session_id } => app.merge_worktree(&session_id, cx);
        pend_unit DeleteSession { session_id remove_worktree } => app.delete_session(&session_id, remove_worktree, cx);
        pend_unit DeleteProject { project_id } => app.delete_project(&project_id, cx);
        pend_unit MoveProject { project_id machine root include_ignored } => app.move_project(&project_id, &machine, &root, include_ignored, cx);
        pend_unit ResumeProjectMove { project_id } => app.resume_project_move(&project_id, cx);
        pend_unit CancelProjectMove { project_id force } => app.cancel_project_move(&project_id, force, cx);
        unit MarkSessionUnread { session_id } => app.mark_session_unread(&session_id, cx);
        unit MarkSessionRead { session_id through } => app.mark_session_read(&session_id, through, cx);
        resp StartDraft { project_id cwd } => { let id = match app.start_draft(project_id, cwd, cx) { Ok(id) => id, Err(error) => return CommandOutcome::Immediate(Err(error)) }; app.fit_draft_to_space(&id, cx); CommandResponse::SessionId(Some(id)) };
        unit RestoreDraft { session_id } => app.restore_draft(&session_id, cx);
        unit SetDraftText { session_id text } => app.set_draft_text(&session_id, text, cx);
        unit SetDraftWorkspace { session_id mode } => app.set_draft_workspace(&session_id, mode, cx);
        unit SendTurn { session_id text attachment_paths } => app.send_turn(&session_id, text, attachment_paths, cx);
        unit ScheduleTurn { session_id text attachment_paths due } => app.schedule_turn(&session_id, text, attachment_paths, due, cx);
        unit ConfirmRelayAndSend { session_id text attachment_paths } => app.confirm_relay_and_send(&session_id, text, attachment_paths, cx);
        unit Steer { session_id text attachment_paths } => app.steer(&session_id, text, attachment_paths, cx);
        unit SteerQueued { session_id id } => app.steer_queued(&session_id, id, cx);
        unit DropQueued { session_id id } => app.drop_queued(&session_id, id, cx);
        unit MoveQueued { session_id id before } => app.move_queued(&session_id, id, before);
        imm_unit RetryTurn { session_id turn_id } => app.retry_turn(&session_id, turn_id, cx);
        imm Interrupt { session_id } => app.interrupt(&session_id, true, cx).map(|unsent| if unsent.is_empty() { CommandResponse::Unit } else { CommandResponse::Unsent(unsent) });
        imm_unit ForceTerminate { session_id } => app.force_terminate(&session_id, cx);
        imm_unit MoveToBackground { session_id item_id } => app.move_to_background(&session_id, item_id);
        imm_unit StopBackgroundTask { session_id task_id } => app.stop_background_task(&session_id, task_id, cx);
        imm_unit CompactContext { session_id } => app.compact_context(&session_id, cx);
        pend AskSideQuestion { session_id question } => { let answer = app.ask_side_question(&session_id, question, cx); cx.spawn_background(async move { answer?.recv().await.map_err(|_| ProtocolError::new("side_question_unanswered", "The provider stopped before it answered."))?.map(CommandResponse::SideAnswer).map_err(|error| ProtocolError::new("side_question_failed", error)) }) };
        imm_unit SetGoal { session_id objective status } => app.change_goal(&session_id, agent::SessionCommand::SetGoal { objective, status }, cx);
        imm_unit ClearGoal { session_id } => app.change_goal(&session_id, agent::SessionCommand::ClearGoal, cx);
        imm_unit RespondApproval { session_id request_id decision } => app.respond_approval(&session_id, request_id, decision, cx);
        imm_unit RespondUserInput { session_id request_id answers } => app.respond_user_input(&session_id, request_id, answers, cx);
        unit SetActiveModel { session_id provider model profile_id } => { let target = session_id.clone(); return after_timeline_settles(app, &target, "The host stopped before the model could change.", move |app, cx| { app.set_collaboration(&session_id, None, cx); app.set_active_model(&session_id, provider, model, profile_id, cx); app.release_policy_holds(&session_id, cx); Ok(CommandResponse::Unit) }, cx); };
        unit SetActiveCollaboration { session_id collaboration_id } => { let target = session_id.clone(); return after_timeline_settles(app, &target, "The host stopped before the model could change.", move |app, cx| { app.set_active_collaboration(&session_id, &collaboration_id, cx); app.release_policy_holds(&session_id, cx); Ok(CommandResponse::Unit) }, cx); };
        pend ResearchModel { model lead } => { let opened = app.research_model(model, lead, cx); cx.spawn_background(async move { opened.await.map(|id| CommandResponse::SessionId(Some(id))) }) };
        pend_unit RefreshCollaborationTemplates => app.refresh_collaboration_templates(cx);
        unit SetActiveOption { session_id id value } => { app.set_active_option(&session_id, &id, value, cx); app.release_policy_holds(&session_id, cx); };
        pend_unit LoadBranches { session_id } => app.load_branches(&session_id, cx);
        unit CheckoutBranch { session_id branch } => app.checkout_branch(&session_id, branch, cx);
        unit ToggleFavoriteModel { provider profile_id acp_agent_id model } => app.toggle_favorite_model(provider, profile_id, acp_agent_id, model, cx);
        unit RewindTurn { session_id turn steer checkpoint_id mode client_id } => { let target = session_id.clone(); return after_timeline_settles(app, &target, "The host stopped before the rewind could start.", move |app, cx| { let at = crate::app::RewindAt { turn, steer: steer.as_deref(), checkpoint: checkpoint_id.as_deref() }; app.rewind_turn(&session_id, at, mode, client_id, cx).map(|_| CommandResponse::Unit).ok_or_else(|| ProtocolError::new("rewind_unavailable", "This turn cannot be restored now.")) }, cx); };
        pend PreviewRewind { session_id turn steer checkpoint_id mode } => { let at = crate::app::RewindAt { turn, steer: steer.as_deref(), checkpoint: checkpoint_id.as_deref() }; let answer = app.preview_rewind(&session_id, at, mode, cx); cx.spawn_background(async move { answer.recv().await.map(CommandResponse::RewindPreview).map_err(|error| ProtocolError::new("rewind_preview_unanswered", error.to_string())) }) };
        unit UndoRewind { session_id checkpoint_id } => app.undo_rewind(&session_id, &checkpoint_id, cx);
        resp OpenRewoundBranch { session_id turn checkpoint_id } => CommandResponse::SessionId(app.open_rewound_branch(&session_id, turn, &checkpoint_id, cx));
        ;
        Command::StopStackRebase { key, stack, .. } => app.stop_stack_rebase(&key, stack),
        cmd @ (Command::InstallProviderPlugin { .. }
        | Command::UninstallProviderPlugin { .. }
        | Command::SetProviderPluginEnabled { .. }
        | Command::UpdateProviderPlugin { .. }
        | Command::AddProviderMarketplace { .. }
        | Command::RemoveProviderMarketplace { .. }) => {
            let (profile_id, cwd, op) =
                crate::app::plugin_command_op(&cmd).expect("validated plugin command");
            app.start_plugin_operation(profile_id, cwd.cloned(), op, cx);
        }
    }
    CommandOutcome::Immediate(Ok(response))
}

fn immediate_unit(result: Result<(), ProtocolError>) -> CommandOutcome {
    CommandOutcome::Immediate(result.map(|()| CommandResponse::Unit))
}

fn after_timeline_settles(
    app: &mut AppState,
    session_id: &str,
    stopped_message: &'static str,
    switch: impl FnOnce(&mut AppState, &mut HostCx) -> Result<CommandResponse, ProtocolError>
    + Send
    + 'static,
    cx: &mut HostCx,
) -> CommandOutcome {
    let Some(settled) = app.timeline_settled(session_id) else {
        return CommandOutcome::Immediate(switch(app, cx));
    };
    let host_cx = cx.clone();
    CommandOutcome::Pending(cx.spawn_background(async move {
        let _ = settled.recv().await;
        host_cx
            .enqueue_and_wait(switch)
            .await
            .map_err(|()| ProtocolError::new("host_stopped", stopped_message))?
    }))
}

fn query_value<T: Send + 'static>(
    cx: &HostCx,
    value: Result<T, ProtocolError>,
) -> crate::host::HostTask<Result<T, ProtocolError>> {
    cx.spawn_background(async move { value })
}

fn unblock_io<T: Send + 'static>(
    cx: &HostCx,
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
    map: impl FnOnce(T) -> QueryResponse + Send + 'static,
) -> crate::host::HostTask<Result<QueryResponse, ProtocolError>> {
    let task = cx.unblock(work);
    cx.spawn_background(async move { task.await.map(map).map_err(io_protocol_error) })
}

fn dispatch_query(
    app: &mut AppState,
    cx: &mut HostCx,
    query: Query,
    policy: AttachmentPolicy,
) -> crate::host::HostTask<Result<QueryResponse, ProtocolError>> {
    dispatch_queries! {
        query, cx;
        SessionHistoryPage { session_id before limit } => app.session_history_page(&session_id, before, limit, policy.line_limit(), cx);
        ComputerUsePermissions => query_value(cx, Ok(QueryResponse::ComputerUsePermissions(computer_use_mcp::permissions::host_status())));
        Ping => query_value(cx, Ok(QueryResponse::Pong));
        TestUpdateConnection => {
            let task = cx.unblock(tcode_services::version_check::release::test_connection);
            cx.spawn_background(async move {
                task.await.map(|()| QueryResponse::UpdateConnectionVerified)
                    .map_err(|message| ProtocolError::new("update_connection_failed", message))
            })
        };
        ListActiveWorkspace { session_id } => app.list_workspace(&session_id, cx);
        ScanExternalHistory => { let task = app.scan_external_history(cx); cx.spawn_background(async move { Ok(QueryResponse::ExternalHistory(task.await)) }) };
        GenerateCommitMessage { session_id included } => { let task = app.generate_commit_message(&session_id, included, cx); cx.spawn_background(async move { task.await.map(QueryResponse::CommitMessage).map_err(|message| ProtocolError::new("commit_message_failed", message)) }) };
        LoadGitDiff { cwd scope base ignore_whitespace } => { let task = cx.unblock(move || tcode_services::git::load_git_diff(&cwd, scope, base.as_deref(), ignore_whitespace)); cx.spawn_background(async move { Ok(QueryResponse::GitDiff(task.await)) }) };
        BrowseIconImages { directory } => unblock_io(cx, move || tcode_services::project_icons::browse(&directory), std::convert::identity);
        BrowseDirectories { path } => { let directories = app.user_directories().clone(); unblock_io(cx, move || directories.browse_directories(&path), QueryResponse::Directories) };
        ReadIconImage { path } => unblock_io(cx, move || tcode_services::project_icons::thumbnail(&path), QueryResponse::FileBytes);
        ReadImagePreview { path pixels cover } => app.image_preview(path, pixels, cover, cx);
        ReadProjectIcon { project_id pixels } => { let project = app.projects.iter().find(|p| p.id == project_id).cloned(); unblock_io(cx, move || { let project = project.ok_or_else(|| std::io::Error::other("unknown project"))?; tcode_services::project_icons::read_project_icon(&project, pixels) }, QueryResponse::FileBytes) };
        ReadFilePreview { path } => { let limit = policy.read_limit(Some(tcode_services::git::MAX_FILE_TEXT_BYTES)).unwrap(); unblock_io(cx, move || tcode_services::user_files::read_bounded(&path, limit), QueryResponse::FileBytes) };
        ReadFileBytes { path max_bytes } => { let max_bytes = policy.read_limit(max_bytes); let task = cx.unblock(move || match max_bytes { Some(limit) => tcode_services::user_files::read_bounded(&path, limit), None => std::fs::read(path) }); cx.spawn_background(async move { task.await.map(QueryResponse::FileBytes).map_err(|error| if error.kind() == std::io::ErrorKind::FileTooLarge { ProtocolError::new("file_too_large", error.to_string()) } else { io_protocol_error(error) }) }) };
        SaveAttachment { dir bytes ext } => { if bytes.len() as u64 > tcode_core::attachments::MAX_BYTES || !app.accepts_attachment(&dir, &ext) { return query_value(cx, Err(ProtocolError::new("invalid_attachment", "attachment too large or outside the host's attachments directory"))); } unblock_io(cx, move || AppState::save_attachment_to_dir(&dir, &bytes, &ext), QueryResponse::SavedAttachment) };
        RemoveUserFile { path } => unblock_io(cx, move || std::fs::remove_file(&path), |()| QueryResponse::UserFileRemoved);
        BeginUpload { session_id name size } => { if size > tcode_core::attachments::MAX_UPLOAD_BYTES { return query_value(cx, Err(upload_refused("file too large"))); } else if app.find_meta(&session_id).is_none() { return query_value(cx, Err(upload_refused("unknown thread"))); } let directories = app.user_directories().clone(); let today = cx.clock().today(); unblock_io(cx, move || directories.reserve_upload(&session_id, &name, today), QueryResponse::UploadBegun) };
        WriteUpload { session_id path offset bytes } => { let end = offset.saturating_add(bytes.len() as u64); if end > tcode_core::attachments::MAX_UPLOAD_BYTES || !app.user_directories().is_upload_of(&session_id, &path) { return query_value(cx, Err(upload_refused("not an open upload"))); } unblock_io(cx, move || tcode_services::user_files::append_upload(&path, offset, &bytes), |_| QueryResponse::UploadWritten) };
        DiscardUpload { session_id path } => { if !app.user_directories().is_upload_of(&session_id, &path) { return query_value(cx, Err(upload_refused("not an upload"))); } unblock_io(cx, move || tcode_services::user_files::discard_upload(&path), |()| QueryResponse::UploadDiscarded) };
        RenderThreadExport { session_id format } => app.render_thread_export(&session_id, format, cx);
        SearchSessionContent { query limit } => { let task = app.search_session_content(query, limit, cx); cx.spawn_background(async move { Ok(QueryResponse::SessionContentHits(task.await)) }) };
        ReadItemOutput { session_id item_id } => app.item_output(&session_id, item_id, policy.line_limit(), cx);
        ThreadAnchorTurn { session_id position } => app.thread_anchor_turn(&session_id, position, cx);
        ThreadTurnMarks { session_id } => app.thread_turn_marks(&session_id, cx);
        ReadItemImage { session_id item_id image_index max_bytes } => app.item_image(&session_id, item_id, image_index, policy.read_limit(max_bytes), cx);
        ReadItemImagePreview { session_id item_id image_index width height } => app.item_image_preview(&session_id, item_id, image_index, width, height, cx);
        PullRequest { session_id key read } => app.read_pull_request(&session_id, key, read, cx);
        ArchivedSessions => query_value(cx, Ok(QueryResponse::ArchivedSessions(app.scoped_archived_sessions(&cx.principal))));
        SettledSessions { scope before limit } => query_value(cx, Ok(QueryResponse::SettledSessions(app.settled_sessions(&cx.principal, &scope, before.as_ref(), limit as usize))));
        FindSettledSessions { query limit } => query_value(cx, Ok(QueryResponse::SettledSessions(app.find_settled_sessions(&cx.principal, &query, limit as usize))));
        ThreadFamily { session_id } => query_value(cx, app.thread_family(&cx.principal, &session_id).map(QueryResponse::ThreadFamily).ok_or_else(|| ProtocolError::new("thread_not_found", format!("no thread {session_id} to read"))));
        ControlActivity { limit filter } => query_value(cx, Ok(QueryResponse::ControlActivity(app.control_activity(&filter, limit as usize))));
        CollaborationTemplates => query_value(cx, Ok(QueryResponse::CollaborationTemplates(app.collaboration_templates())));
        NativeMcpServers { profile_id } => { let servers = app.native_mcp_servers(profile_id, cx); cx.spawn_background(async move { servers.await.map(QueryResponse::NativeMcpServers).map_err(|message| ProtocolError::new("native_mcp_unreadable", message)) }) };
        ProjectMovePreview { project_id machine } => { let task = app.project_move_preview(&project_id, &machine, cx); cx.spawn_background(async move { task.await.map(QueryResponse::ProjectMovePreview) }) };
        MovedThread { thread_id } => query_value(cx, Ok(QueryResponse::MovedThread(app.moved_thread_machine(&thread_id).map(str::to_owned))));
        ;
        Query::Hosting { .. } => query_value(cx, Err(ProtocolError::new("unsupported", "this host has no remote hosting controls"))),
        Query::UpdateTo(request) => { let reply = app.answer_update_request(request, cx); query_value(cx, Ok(QueryResponse::Update(reply))) }
        Query::UpdateMachine { machine, request } => {
            let update = app.machine_link().map(|link| link.update(&machine, request));
            cx.spawn_background(async move { update?.await.map(QueryResponse::Update) })
        }
        Query::Machine(request) => {
            let Principal::Machine { machine_id, machine_name } = cx.principal.clone() else {
                return query_value(cx, Err(ProtocolError::out_of_scope("only another machine of the group sends machine requests")));
            };
            let peer = crate::app::machines::MachinePeer { id: machine_id, name: machine_name };
            let task = app.handle_machine_request(&peer, request, cx);
            cx.spawn_background(async move { task.await.map(QueryResponse::Machine) })
        }
    }
}

fn upload_refused(reason: &str) -> ProtocolError {
    ProtocolError::new("invalid_upload", reason)
}

fn io_protocol_error(error: std::io::Error) -> ProtocolError {
    ProtocolError::new("io_error", error.to_string())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use agent::ProviderKind;
    use agent::test_support::{TempDir, ev, item};
    use std::path::Path;
    use tcode_core::test_support::meta as session_meta;
    use tcode_protocol::test_support::{cmd, session_topic};
    use tcode_traverse::HostMux;

    pub(crate) struct PipeHost {
        pub(super) dir: TempDir,
        pub(super) store: SessionStore,
        pub(super) host: SpawnedHost,
        pub(super) mux: HostMux,
        pub(crate) link: HostLink,
        pub(crate) events: async_channel::Receiver<EventEnvelope>,
    }

    impl PipeHost {
        pub(super) fn new(
            prefix: &str,
            seed: impl FnOnce(&SessionStore, &Path),
            services: HostServices,
        ) -> Self {
            Self::with_services(prefix, |root| {
                let store = SessionStore::open_at(root.to_path_buf()).expect("open session store");
                seed(&store, root);
                (store, services)
            })
        }

        pub(super) fn with_services(
            prefix: &str,
            make: impl FnOnce(&Path) -> (SessionStore, HostServices),
        ) -> Self {
            let dir = TempDir::new(prefix);
            let (store, services) = make(dir.path());
            Self::over(dir, store, services)
        }

        pub(crate) fn over(dir: TempDir, store: SessionStore, services: HostServices) -> Self {
            let host = spawn_host(store.clone(), services).expect("spawn host");
            let mux = HostMux::new(host.attachments.clone(), host.from_host.clone());
            let (link, events) = Self::attach_mux(&mux, Principal::Full);
            Self {
                dir,
                store,
                host,
                mux,
                link,
                events,
            }
        }

        pub(crate) fn attach(
            &self,
            principal: Principal,
        ) -> (HostLink, async_channel::Receiver<EventEnvelope>) {
            Self::attach_mux(&self.mux, principal)
        }

        fn attach_mux(
            mux: &HostMux,
            principal: Principal,
        ) -> (HostLink, async_channel::Receiver<EventEnvelope>) {
            let link = p4b_tests::linked(mux, principal);
            let events = p4b_tests::observed_events(&link);
            (link, events)
        }

        pub(crate) fn from_store(
            store: SessionStore,
            clock: Option<crate::clock::HostClock>,
        ) -> Self {
            let mut services = HostServices::default();
            if let Some(clock) = clock {
                services.clock = clock;
            }
            let pipe = Self::over(TempDir::new("index-host"), store, services);
            pipe.sub(Topic::Index);
            pipe
        }

        pub(super) fn empty(prefix: &str) -> Self {
            Self::new(prefix, |_, _| {}, HostServices::default())
        }

        pub(crate) fn cmd(&self, command: Command) -> CommandResponse {
            self.link.command_blocking(command).unwrap()
        }

        pub(crate) fn sub(&self, topic: Topic) {
            self.link
                .subscribe(Subscription::new(topic.clone()))
                .unwrap();
            if matches!(topic, Topic::SessionEvents { .. }) {
                next_event(&self.events, |event| {
                    event.topic == topic
                        && matches!(event.event, ServerEvent::SessionSnapshot { .. })
                });
            } else {
                self.query(Query::Ping).unwrap();
            }
        }

        pub(super) fn next(&self, predicate: impl Fn(&ServerEvent) -> bool) -> ServerEvent {
            next_event(&self.events, |event| predicate(&event.event)).event
        }

        pub(crate) fn next_snapshot(&self) -> tcode_protocol::IndexSnapshot {
            match self.next(|e| matches!(e, ServerEvent::IndexSnapshot(_))) {
                ServerEvent::IndexSnapshot(snapshot) => snapshot,
                _ => unreachable!(),
            }
        }

        pub(crate) fn settled_threads(&self) -> tcode_protocol::SessionPage {
            match self
                .query(Query::SettledSessions {
                    scope: Default::default(),
                    before: None,
                    limit: u32::MAX,
                })
                .unwrap()
            {
                QueryResponse::SettledSessions(page) => page,
                other => panic!("unexpected settled query response: {other:?}"),
            }
        }

        pub(crate) fn wait_settled(&self, id: &str, settled_at: u64) {
            let ServerEvent::IndexUpsertSession(meta) = self.next(
                |e| matches!(e, ServerEvent::IndexUpsertSession(m) if m.id == id && m.is_settled()),
            ) else {
                unreachable!()
            };
            assert_eq!(meta.settled_at, Some(settled_at));
        }

        pub(super) fn query(&self, query: Query) -> Result<QueryResponse, ProtocolError> {
            smol::block_on(self.link.query(query))
        }

        pub(super) fn cmd_as(
            &self,
            principal: Principal,
            command: Command,
        ) -> Result<CommandResponse, ProtocolError> {
            let (link, _) = self.attach(principal);
            let result = link.command_blocking(command);
            link.close();
            result
        }

        pub(super) fn query_as(
            &self,
            principal: Principal,
            query: Query,
        ) -> Result<QueryResponse, ProtocolError> {
            let (link, _) = self.attach(principal);
            let result = smol::block_on(link.query(query));
            link.close();
            result
        }

        pub(super) fn sub_as(
            &self,
            principal: Principal,
            topic: Topic,
        ) -> Result<(), ProtocolError> {
            let conn = self.mux.attach(
                principal,
                tcode_client::attachment::AttachmentPolicy::network(),
            );
            let msg = ClientMessage {
                principal: None,
                key: None,
                id: 1,
                payload: ClientPayload::Subscribe(Subscription::new(topic)),
            };
            conn.to_host
                .send_blocking(tcode_protocol::encode_line(&msg).unwrap())
                .unwrap();
            loop {
                let line = conn.from_host.recv_blocking().unwrap();
                if let HostMessage::Ack { id: 1, result } =
                    tcode_protocol::decode_host_line(&line).unwrap()
                {
                    conn.to_host.close();
                    return result.map(|_| ());
                }
            }
        }

        pub(crate) fn shutdown(self) -> TempDir {
            self.link.shutdown_blocking().expect("stop host");
            self.host.to_host.close();
            self.host
                .stopped
                .recv_blocking()
                .expect("host thread stopped");
            drop(self.store);
            self.dir
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_quit_that_stops_waiting_for_the_host_still_ends_every_harness() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = TempDir::new("abandoned-stop");
        let root = dir.path();
        let stuck = root.join("ignores-signals");
        let pid_file = root.join("ignores-signals.pid");
        let fifo = std::ffi::CString::new(pid_file.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: `fifo` is a NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        std::fs::write(
            &stuck,
            format!(
                "#!/bin/sh\ntrap '' HUP INT TERM\necho $$ > '{pid}'\nexec sleep 120\n",
                pid = pid_file.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o755)).unwrap();
        let host = spawn_host(
            SessionStore::open_at(root.join("store")).unwrap(),
            HostServices::default(),
        )
        .unwrap();

        let catalog = std::thread::spawn(move || {
            smol::block_on(agent::pi::list_models(
                Some(stuck),
                Default::default(),
                &Default::default(),
            ))
        });
        let harness: libc::pid_t = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();

        let (entered, busy) = async_channel::bounded(1);
        let (release, released) = async_channel::bounded::<()>(1);
        let working = std::thread::spawn({
            let host = host.clone();
            move || {
                smol::block_on(host.update_state_for_test(move |_, _| {
                    entered.send_blocking(()).unwrap();
                    let _ = released.recv_blocking();
                }))
            }
        });
        busy.recv_blocking().unwrap();

        let mut stop = Box::pin(host.stop());
        assert!(
            smol::block_on(smol::future::poll_once(&mut stop)).is_none(),
            "the host was still busy"
        );
        drop(stop);
        loop {
            // SAFETY: `info` is a valid, writable siginfo.
            let waited = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                libc::waitid(
                    libc::P_PID,
                    harness as libc::id_t,
                    &mut info,
                    libc::WEXITED | libc::WNOWAIT,
                )
            };
            let error = std::io::Error::last_os_error();
            if waited == 0 || error.raw_os_error() == Some(libc::ECHILD) {
                break;
            }
            assert_eq!(error.kind(), std::io::ErrorKind::Interrupted, "{error}");
        }

        release.send_blocking(()).unwrap();
        working.join().unwrap().unwrap();
        assert!(catalog.join().unwrap().is_err());
        host.stopped.recv_blocking().unwrap();
    }

    pub(super) fn next_event(
        events: &async_channel::Receiver<EventEnvelope>,
        ready: impl Fn(&EventEnvelope) -> bool,
    ) -> EventEnvelope {
        loop {
            let envelope = events
                .recv_blocking()
                .expect("host event stream closed before the expected event");
            if ready(&envelope) {
                return envelope;
            }
        }
    }

    #[test]
    fn a_message_to_a_missing_thread_is_refused_over_the_pipe() {
        let pipe = PipeHost::empty("missing-thread");
        for command in [
            cmd::send("gone", "must not disappear"),
            cmd::schedule("gone", "hi", tcode_protocol::TurnDue::AtUnixSecs(1)),
            cmd::steer("gone", "hi"),
            cmd::confirm_relay("gone", "hi"),
        ] {
            assert_eq!(
                pipe.link.command_blocking(command).unwrap_err().code,
                "unknown_session"
            );
        }
        pipe.shutdown();
    }

    #[test]
    fn an_original_of_a_subscribed_session_streams_in_full_blocks() {
        use base64::Engine as _;
        use tcode_client::original::OriginalBackend as _;
        let bytes = include_bytes!("../../../docs/images/acp-marketplace.png").to_vec();
        let pipe = PipeHost::new(
            "original-pipe",
            |store, root| {
                store
                    .upsert_meta(&session_meta("pictured", ProviderKind::Codex, None))
                    .unwrap();
                let _ = root;
                store
                    .append_event(
                        "pictured",
                        1,
                        &ev::completed(agent::ThreadItem {
                            id: "recorded-image".into(),
                            parent_item_id: None,
                            content: agent::ItemContent::ImageRead {
                                path: "screen.png".into(),
                                image: Some(agent::Attachment {
                                    media_type: "image/png".into(),
                                    data_base64: base64::engine::general_purpose::STANDARD
                                        .encode(&bytes),
                                    source_path: None,
                                }),
                            },
                        }),
                    )
                    .unwrap();
            },
            HostServices::default(),
        );
        pipe.sub(session_topic("pictured"));
        let source = smol::block_on(pipe.host.open(
            tcode_protocol::Principal::Full,
            tcode_protocol::OriginalTarget::Item {
                session_id: "pictured".into(),
                item_id: "recorded-image".into(),
                image_index: 0,
            },
        ))
        .expect("open the original");
        assert_eq!(source.metadata.len, bytes.len() as u64);
        assert_eq!(source.metadata.dimensions, Some((1968, 1360)));
        let (mut received, mut block_lens) = (Vec::new(), Vec::new());
        while let Some(block) =
            Some(source.blocks.recv_blocking().unwrap().unwrap()).filter(|b| !b.is_empty())
        {
            block_lens.push(block.len());
            received.extend(block);
        }
        assert_eq!(received, bytes);
        assert!(
            block_lens[..block_lens.len() - 1]
                .iter()
                .all(|&len| len == 64 * 1024),
            "every block but the last is full: {block_lens:?}"
        );

        drop(source);
        pipe.shutdown();
    }

    #[test]
    fn a_withheld_record_is_read_whole_from_its_row() {
        use tcode_client::original::OriginalBackend as _;
        let long = agent::AgentEvent::Warning {
            message: "w".repeat(64 * 1024 * 3 + 5),
        };
        let pipe = PipeHost::new(
            "original-record",
            |store, _| {
                store
                    .upsert_meta(&session_meta("long", ProviderKind::Codex, None))
                    .unwrap();
                store
                    .append_event(
                        "long",
                        1,
                        &agent::AgentEvent::Warning {
                            message: "short".into(),
                        },
                    )
                    .unwrap();
                store.append_event("long", 2, &long).unwrap();
            },
            HostServices::default(),
        );
        let source = smol::block_on(pipe.host.open(
            tcode_protocol::Principal::Full,
            tcode_protocol::OriginalTarget::Record {
                session_id: "long".into(),
                row: 1,
            },
        ))
        .expect("open the record");
        let mut received = Vec::new();
        while let Some(block) =
            Some(source.blocks.recv_blocking().unwrap().unwrap()).filter(|b| !b.is_empty())
        {
            received.extend(block);
        }
        assert_eq!(source.metadata.len, received.len() as u64);
        let record: tcode_core::session::StoredEvent =
            serde_json::from_slice(&received).expect("a record");
        assert_eq!(record.event, long);

        drop(source);
        pipe.shutdown();
    }

    #[test]
    fn command_output_is_rendered_per_width_and_pushed_while_it_grows() {
        use tcode_protocol::terminal::{CellFlags, TerminalColor, TerminalFrame};

        let provider = crate::app::scripted_provider(agent::ProviderKind::ClaudeCode);
        let pipe = PipeHost::new(
            "command-output",
            |store, _| {
                let mut meta = session_meta(
                    "command-output-session",
                    agent::ProviderKind::ClaudeCode,
                    None,
                );
                meta.model = Some("opus".into());
                store
                    .append_event(
                        "command-output-session",
                        1,
                        &ev::completed(item::cmd_done(
                            "cmd-1",
                            "echo red",
                            "\u{1b}[1;31mabcdefghijklmnopqrstuvwxy\u{1b}[0m\nplain\r\nend\n",
                            Some(0),
                        )),
                    )
                    .unwrap();
                store
                    .append_event(
                        "command-output-session",
                        2,
                        &ev::completed(item::cmd_done("empty-output", "true", "", Some(0))),
                    )
                    .unwrap();
                store.upsert_meta(&meta).unwrap();
            },
            HostServices {
                provider_launcher: provider.launcher.clone(),
                ..HostServices::default()
            },
        );
        let s_topic = session_topic("command-output-session");
        pipe.sub(s_topic.clone());

        let topic = |item_id: &str, cols: u16| Topic::CommandOutput {
            session_id: "command-output-session".into(),
            item_id: item_id.into(),
            cols,
        };
        let frame_of = |event: EventEnvelope| match event.event {
            ServerEvent::CommandOutputReplaced(frame) => *frame,
            other => panic!("unexpected command output event: {other:?}"),
        };
        let reply = |t: &Topic| {
            pipe.sub(t.clone());
            frame_of(next_event(&pipe.events, |e| {
                e.topic == *t && e.request_id.is_some()
            }))
        };
        let text = |frame: &TerminalFrame, row: usize| {
            frame.visible[row]
                .cells
                .iter()
                .map(|c| c.text.as_str())
                .collect::<String>()
        };

        for (requested, cols, first_line_rows) in [(20, 20, 2), (40, 40, 1), (4000, 400, 1)] {
            let rendered = reply(&topic("cmd-1", requested));
            assert_eq!(
                (rendered.cols, usize::from(rendered.rows)),
                (cols, first_line_rows + 2)
            );
            if cols == 20 {
                assert_eq!(
                    (text(&rendered, 0).as_str(), text(&rendered, 1).as_str()),
                    ("abcdefghijklmnopqrst", "uvwxy")
                );
            } else {
                assert_eq!(text(&rendered, 0), "abcdefghijklmnopqrstuvwxy");
            }
            assert_eq!(
                (
                    text(&rendered, first_line_rows).as_str(),
                    text(&rendered, first_line_rows + 1).as_str()
                ),
                ("plain", "end")
            );
            for row in &rendered.visible[..first_line_rows] {
                for cell in &row.cells {
                    let style = rendered.style(cell);
                    assert_eq!(style.fg, TerminalColor::Indexed(1));
                    assert!(style.flags().contains(CellFlags::BOLD));
                }
            }
            assert!(
                !rendered
                    .style(&rendered.visible[first_line_rows].cells[0])
                    .flags()
                    .contains(CellFlags::BOLD)
            );
            assert!(rendered.history.is_empty() && rendered.cursor.is_none());
        }
        assert_eq!(reply(&topic("empty-output", 40)).rows, 0);

        pipe.cmd(cmd::send("command-output-session", "build it"));
        assert!(matches!(
            crate::app::next_command_blocking(&provider.commands),
            Ok(agent::SessionCommand::SendTurn { .. })
        ));
        let record = |played: Vec<agent::AgentEvent>| {
            let count = played.len();
            for event in played {
                provider.events.try_send(event).expect("play the provider");
            }
            for _ in 0..count {
                next_event(&pipe.events, |e| {
                    e.topic == s_topic && matches!(e.event, ServerEvent::SessionEvent(_))
                });
            }
        };

        let delta = |text: &str| ev::delta("run-1", agent::DeltaKind::CommandOutput, text);
        record(vec![ev::started(item::cmd(
            "run-1",
            "build",
            agent::ItemStatus::InProgress,
        ))]);
        let running = topic("run-1", 40);
        let mut held = reply(&running);
        assert_eq!(held.rows, 0);

        let mut growth = (1..=9)
            .map(|step| delta(&format!("{}%\r", step * 10)))
            .collect::<Vec<_>>();
        growth.push(delta("100%\n\u{1b}[32mok\u{1b}[0m\n"));
        let deltas = growth.len();
        for event in growth {
            provider.events.try_send(event).expect("play the provider");
        }
        let mut pushes = 0;
        let latest = loop {
            match next_event(&pipe.events, |e| e.topic == running).event {
                ServerEvent::CommandOutputDelta(d) => held.apply(&d),
                other => panic!("a push after the answer sent {other:?}"),
            }
            pushes += 1;
            if held.rows == 2 {
                break held;
            }
        };
        assert!(pushes < deltas, "{pushes} pushes for {deltas} deltas");
        assert_eq!(
            (text(&latest, 0).as_str(), text(&latest, 1).as_str()),
            ("100%", "ok")
        );
        assert_eq!(
            latest.style(&latest.visible[1].cells[0]).fg,
            TerminalColor::Indexed(2)
        );

        pipe.link
            .unsubscribe(Subscription::new(running.clone()))
            .unwrap();
        record(vec![delta("unseen\n")]);
        pipe.sub(running.clone());
        let resubscribed = next_event(&pipe.events, |e| e.topic == running);
        assert!(
            resubscribed.request_id.is_some(),
            "pushed after unsubscribe"
        );
        assert_eq!(text(&frame_of(resubscribed), 2), "unseen");

        pipe.shutdown();
    }

    #[test]
    fn scope_and_space_index_subscriptions_reply_over_the_host_pipe() {
        let pipe = PipeHost::empty("scope");
        for (topic, expected) in [
            (
                Topic::Scope,
                ServerEvent::ScopeSnapshot {
                    scope: tcode_protocol::Scope::Full,
                    host_unix_ms: 0,
                    view_only: false,
                    home: None,
                },
            ),
            (
                Topic::SpaceIndex {
                    space_id: "shared".into(),
                },
                tcode_protocol::test_support::index_snapshot(vec![], vec![]),
            ),
        ] {
            pipe.sub(topic.clone());
            let mut snapshot = next_event(&pipe.events, |e| e.topic == topic);
            if let ServerEvent::ScopeSnapshot {
                host_unix_ms, home, ..
            } = &mut snapshot.event
            {
                *host_unix_ms = 0;
                *home = None;
            }
            assert_eq!(snapshot.event, expected);
            assert!(snapshot.request_id.is_some());
        }
        pipe.shutdown();
    }

    const LEGACY_START_DIR: &str = "TCODE_LEGACY_START_DIR";
    const LEGACY_START_REPORT: &str = "legacy start: ";

    fn legacy_events() -> [(Option<u64>, agent::AgentEvent); 5] {
        use agent::{AgentEvent, TurnStatus};
        [
            (None, ev::turn_started("t1")),
            (None, ev::user("user", "What changed?")),
            (Some(1_000), ev::assistant("assistant", "The parser.")),
            (Some(2_000), ev::turn_end("t1", TurnStatus::Completed)),
            (
                Some(3_000),
                AgentEvent::Warning {
                    message: "Reconnecting.".into(),
                },
            ),
        ]
    }

    #[test]
    fn legacy_files_migrated_at_startup_serve_the_same_timelines() {
        let dir = TempDir::new("host-migration");
        let data_root = dir.path();
        let events = legacy_events();
        let line = |(ts, event): &(Option<u64>, agent::AgentEvent)| match ts {
            None => serde_json::to_string(event).unwrap(),
            Some(ts) => serde_json::json!({"ts": ts, "event": event}).to_string(),
        };
        let log = events
            .iter()
            .take(2)
            .map(line)
            .chain(std::iter::once("\n{torn".into()))
            .chain(events[2..].iter().map(line))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(data_root.join("legacy-thread.jsonl"), &log).unwrap();
        std::fs::write(
            data_root.join("sessions.json"),
            serde_json::json!({
                "projects": [{"id": "p", "name": "Project", "root": "/work", "created_at": 1}],
                "sessions": [{
                    "id": "legacy-thread", "title": "Legacy", "provider": "codex",
                    "cwd": "/work", "project_id": "p", "created_at": 1, "updated_at": 2
                }]
            })
            .to_string(),
        )
        .unwrap();

        for start in ["migrating", "restarted"] {
            let output = tcode_services::process::command(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "pipe::tests::legacy_files_start_process",
                    "--ignored",
                    "--nocapture",
                ])
                .env(LEGACY_START_DIR, data_root)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success(),
                "{start}: {stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                stdout.contains(&format!("{LEGACY_START_REPORT}{start}")),
                "{start}: {stdout}"
            );
            assert!(!data_root.join("sessions.json").exists(), "{start}");
            assert!(!data_root.join("legacy-thread.jsonl").exists(), "{start}");
        }
    }

    #[test]
    #[ignore = "a start of legacy_files_migrated_at_startup_serve_the_same_timelines, which runs it"]
    fn legacy_files_start_process() {
        use tcode_core::session::{StoredEvent, Timeline};

        let data_root = std::path::PathBuf::from(std::env::var_os(LEGACY_START_DIR).unwrap());
        let store = SessionStore::open_at(data_root).unwrap();
        let migrating = store.needs_migration().unwrap();
        if migrating {
            store
                .migrate(|_| {}, &std::sync::atomic::AtomicBool::new(false))
                .unwrap();
        }
        let host = spawn_host(store, HostServices::default()).unwrap();
        let link = host.link();
        let stream = p4b_tests::observed_events(&link);
        let topic = session_topic("legacy-thread");
        link.subscribe(Subscription::new(topic.clone())).unwrap();
        let ServerEvent::SessionSnapshot {
            records,
            end,
            total,
            ..
        } = next_event(&stream, |e| {
            e.topic == topic && matches!(e.event, ServerEvent::SessionSnapshot { .. })
        })
        .event
        else {
            unreachable!()
        };
        assert_eq!(end, total, "the window reaches the end of the log");
        let mut logged: Vec<_> = legacy_events().into();
        logged.insert(
            2,
            (
                None,
                agent::AgentEvent::UnreadableRecord {
                    line: "{torn".into(),
                },
            ),
        );
        assert_eq!(
            Timeline::fold_events(records),
            Timeline::fold_events(
                logged
                    .into_iter()
                    .map(|(ts, event)| StoredEvent { ts, ..event.into() })
            )
        );
        host.shutdown_blocking().unwrap();
        println!(
            "{LEGACY_START_REPORT}{}",
            if migrating { "migrating" } else { "restarted" }
        );
    }

    #[test]
    fn dedicated_host_round_trips_commands_queries_events_and_quit_barrier() {
        let dir = TempDir::new("host-pipe-test");
        let root = dir.path();
        let project_root = root.join("project");
        std::fs::create_dir_all(&project_root).unwrap();
        let store = SessionStore::open_at(root.to_path_buf()).unwrap();
        let host = spawn_host(store, HostServices::default()).unwrap();

        host.to_host
            .try_send("{not valid ndjson}\n".into())
            .unwrap();
        let decode_error = loop {
            if let HostMessage::Ack {
                id: 0,
                result: Err(error),
            } =
                tcode_protocol::decode_host_line(&host.from_host.recv_blocking().unwrap()).unwrap()
            {
                break error;
            }
        };
        assert_eq!(decode_error.code, "decode_error");

        let link = host.link();
        let events = p4b_tests::observed_events(&link);
        link.subscribe(Subscription::new(Topic::Index)).unwrap();
        let snapshot = next_event(&events, |e| {
            matches!(&e.event, ServerEvent::IndexSnapshot(_))
        })
        .event;
        assert!(matches!(
            snapshot,
            ServerEvent::IndexSnapshot(tcode_protocol::IndexSnapshot {
                ref sessions,
                ref projects,
                ..
            }) if sessions.is_empty() && projects.is_empty()
        ));

        let CommandResponse::ProjectId(Some(project_id)) = link
            .command_blocking(cmd::create_project(&project_root))
            .unwrap()
        else {
            panic!("expected project id")
        };
        let ServerEvent::IndexUpsertProject(project) = next_event(
            &events,
            |e| matches!(&e.event, ServerEvent::IndexUpsertProject(p) if p.id == project_id),
        )
        .event
        else {
            unreachable!()
        };
        assert_eq!(project.root, project_root);

        let rejected = link
            .command_blocking(cmd::create_project(project_root.join("does-not-exist")))
            .unwrap_err();
        assert_eq!(rejected.code, "invalid_project_root");

        host.shutdown_blocking().unwrap();
    }
}

#[cfg(test)]
#[path = "pipe_p4b_tests.rs"]
pub(crate) mod p4b_tests;

#[cfg(test)]
#[path = "terminal_replication_tests.rs"]
#[cfg(unix)]
mod terminal_replication_tests;

#[cfg(test)]
#[path = "pipe_spaces_tests.rs"]
mod spaces_tests;

#[cfg(test)]
#[path = "pipe_speech_tests.rs"]
mod speech_tests;

#[cfg(test)]
#[path = "pipe_project_creation_tests.rs"]
mod project_creation_tests;

#[cfg(test)]
#[path = "pipe_project_root_tests.rs"]
mod project_root_tests;
