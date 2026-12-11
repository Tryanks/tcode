use std::collections::{HashMap, HashSet, VecDeque};
use std::future::pending;
use std::io::{self, BufRead, Read, Write};
use std::sync::Arc;
use std::time::Duration;

use async_channel::{Receiver, Sender};
use base64::Engine as _;
use serde_json::{Value, json};
use smol::future::race;
use tcode_client::ConnectionState;
use tcode_client::host::Transport;
use tcode_client::original::{OpenedOriginal, OriginalOpener};
use tcode_client::outgoing::Outgoing;
use tcode_protocol::{ClientPayload, MAX_LINE_BYTES, OriginalTarget};
use tcode_traverse::Connection;
use tcode_traverse::preview::{AttachedPreview, DevicePreviewRequest};

use crate::editor::{Action as EditorAction, Editor};
use crate::hosting::{Hosting, Update};

pub fn local(
    connection: Connection,
    hosting: Hosting,
    originals: Arc<dyn OriginalOpener>,
    editor: Editor,
) -> io::Result<()> {
    run(
        connection.to_host.into(),
        connection.from_host,
        None,
        Some(hosting),
        Some(originals),
        editor,
        None,
    )
}

pub fn remote(transport: Transport, data_dir: std::path::PathBuf) -> io::Result<()> {
    let host = transport
        .current_host
        .ok_or_else(|| io::Error::other("Native machine is unavailable"))?;
    let preview = AttachedPreview::new(host.clone());
    let editor = Editor::new(data_dir, Some(host));
    run(
        transport.to_host,
        transport.from_host,
        Some(transport.state),
        None,
        transport.originals,
        editor,
        preview,
    )
}

enum Input {
    Request(Option<io::Result<String>>),
    Reply(Option<String>),
    State(Option<ConnectionState>),
    Hosting(Box<Update>),
    Original(u64, Value, bool),
    Close,
}

#[derive(serde::Deserialize)]
struct Request {
    id: u64,
    payload: Option<ClientPayload>,
    editor: Option<EditorAction>,
    permission: Option<PermissionAction>,
    #[serde(flatten)]
    preview: DevicePreviewRequest,
    original: Option<OriginalTarget>,
    #[serde(default)]
    cancel_original: bool,
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", content = "kind", rename_all = "snake_case")]
enum PermissionAction {
    Request(computer_use_mcp::permissions::PermissionKind),
    OpenSettings(computer_use_mcp::permissions::PermissionKind),
}

impl PermissionAction {
    fn apply(self, local: bool) -> Result<Value, tcode_protocol::ProtocolError> {
        use computer_use_mcp::permissions;
        if !local || !cfg!(target_os = "macos") {
            return Err(tcode_protocol::ProtocolError::new(
                "local_permissions",
                "Manage system permissions on the Mac running Tcode.",
            ));
        }
        match self {
            Self::Request(kind) => {
                permissions::request(kind);
            }
            Self::OpenSettings(kind) => permissions::open_settings_pane(kind),
        }
        Ok(json!(permissions::host_status()))
    }
}

#[derive(serde::Deserialize)]
struct ReplyHeader {
    content: ReplyId,
}

#[derive(serde::Deserialize)]
struct ReplyId {
    id: Option<u64>,
    request_id: Option<u64>,
}

fn request_lines() -> io::Result<Receiver<io::Result<String>>> {
    let (sender, receiver) = async_channel::bounded(8);
    std::thread::Builder::new()
        .name("fuju-stdin".into())
        .spawn(move || {
            let mut input = io::stdin().lock();
            loop {
                let mut line = String::new();
                match input
                    .by_ref()
                    .take(MAX_LINE_BYTES as u64 + 1)
                    .read_line(&mut line)
                {
                    Ok(0) => break,
                    Ok(n) if n > MAX_LINE_BYTES => {
                        let _ = sender
                            .send_blocking(Err(io::Error::other("Request exceeds protocol limit")));
                        break;
                    }
                    Ok(_) => {
                        if sender.send_blocking(Ok(line)).is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        let _ = sender.send_blocking(Err(error));
                        break;
                    }
                }
            }
        })?;
    Ok(receiver)
}

fn run(
    to_host: Outgoing,
    from_host: Receiver<String>,
    state: Option<Receiver<ConnectionState>>,
    mut hosting: Option<Hosting>,
    originals: Option<Arc<dyn OriginalOpener>>,
    editor: Editor,
    mut preview: Option<AttachedPreview>,
) -> io::Result<()> {
    let requests = request_lines()?;
    let (blocks, original_rx) = async_channel::bounded(4);
    let mut transfers = HashMap::<u64, smol::Task<()>>::new();
    let mut outstanding = HashSet::<u64>::new();
    let mut closed = false;
    let mut connected = state.is_none();
    let mut waiting = VecDeque::<String>::new();
    let mut waiting_bytes = 0;
    let mut eof_timeout: Option<smol::Timer> = None;
    let mut stdout = io::stdout().lock();

    let result = smol::block_on(async {
        loop {
            if closed && waiting.is_empty() && outstanding.is_empty() && transfers.is_empty() {
                return Ok(());
            }
            let request = async {
                if connected && let Some(request) = waiting.pop_front() {
                    waiting_bytes -= request.len();
                    return Input::Request(Some(Ok(request)));
                }
                if closed {
                    return pending().await;
                }
                Input::Request(requests.recv().await.ok())
            };
            let connection = async {
                match &state {
                    Some(rx) => Input::State(rx.recv().await.ok()),
                    None => pending().await,
                }
            };
            let update = async {
                match &hosting {
                    Some(hosting) => Input::Hosting(Box::new(hosting.next().await)),
                    None => pending().await,
                }
            };
            let original = async {
                let (id, content, last) = original_rx
                    .recv()
                    .await
                    .expect("original sender lives with relay");
                Input::Original(id, content, last)
            };
            let timeout = async {
                if let Some(deadline) = &mut eof_timeout {
                    deadline.await;
                } else {
                    return pending().await;
                }
                Input::Close
            };
            let next = race(
                race(request, connection),
                race(
                    race(update, original),
                    race(timeout, async { Input::Reply(from_host.recv().await.ok()) }),
                ),
            )
            .await;
            match next {
                Input::Request(None) => {
                    closed = true;
                    eof_timeout = Some(smol::Timer::after(Duration::from_secs(2)));
                }
                Input::Request(Some(request)) => {
                    let request = request?;
                    if !connected {
                        if waiting.len() >= tcode_client::outgoing::MAX_LINES
                            || request.len() > MAX_LINE_BYTES.saturating_sub(waiting_bytes)
                        {
                            return Err(io::Error::other(
                                "Too many requests waiting for the machine to connect",
                            ));
                        }
                        waiting_bytes += request.len();
                        waiting.push_back(request);
                        continue;
                    }
                    let message: Request = serde_json::from_str(&request)?;
                    let id = message.id;
                    if message.cancel_original {
                        transfers.remove(&id);
                        continue;
                    }
                    if outstanding.contains(&id) || transfers.contains_key(&id) {
                        return Err(io::Error::other("Duplicate outstanding request id"));
                    }
                    if let Some(action) = message.permission {
                        let result = action.apply(hosting.is_some());
                        write_value(
                            &mut stdout,
                            &json!({"type":"ack","content":{"id":id,"result":result}}),
                        )?;
                        continue;
                    }
                    if message.preview.present() {
                        let result = message.preview.respond(preview.as_mut());
                        write_value(
                            &mut stdout,
                            &json!({"type":"ack","content":{"id":id,"result":result}}),
                        )?;
                        continue;
                    }
                    if let Some(action) = message.editor {
                        write_value(
                            &mut stdout,
                            &json!({"type":"ack","content":{"id":id,"result":editor.act(action).await}}),
                        )?;
                        continue;
                    }
                    if let Some(target) = message.original {
                        let task = smol::spawn(stream_original(
                            id,
                            originals.clone(),
                            target,
                            blocks.clone(),
                        ));
                        transfers.insert(id, task);
                        continue;
                    }
                    let payload = message
                        .payload
                        .ok_or_else(|| io::Error::other("Missing request payload"))?;
                    if let Some(reply) = hosting.as_mut().and_then(|h| h.request(id, &payload)) {
                        write_value(&mut stdout, &reply)?;
                    } else {
                        match to_host.try_send(request) {
                            Ok(()) => {
                                outstanding.insert(id);
                            }
                            Err(error) if error.is_full() => {
                                use tcode_protocol::{HostMessage, ProtocolError};
                                let error =
                                    ProtocolError::new("queue_full", "Outgoing queue is full");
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
                                write_value(&mut stdout, &reply)?;
                            }
                            Err(_) => return Err(io::Error::other("Host closed the connection")),
                        }
                    }
                }
                Input::Reply(Some(line)) => {
                    let header: ReplyHeader = serde_json::from_str(&line)?;
                    if let Some(id) = header.content.id.or(header.content.request_id) {
                        outstanding.remove(&id);
                    }
                    writeln!(stdout, "{}", line.trim_end())?;
                    stdout.flush()?;
                }
                Input::Close => return Ok(()),
                Input::Reply(None) => {
                    if let Some(states) = &state {
                        write_value(
                            &mut stdout,
                            &json!({"type":"connection_path","content":{"path":null,"online":false}}),
                        )?;
                        while let Ok(status) = states.try_recv() {
                            if let ConnectionState::Offline { reason } = status {
                                return Err(io::Error::other(format!(
                                    "Native machine disconnected: {reason:?}"
                                )));
                            }
                        }
                        return Err(io::Error::other("Native machine disconnected"));
                    }
                    return Ok(());
                }
                Input::State(status) => {
                    let path = status.as_ref().and_then(ConnectionState::transfer_path);
                    let online = status.as_ref().is_some_and(ConnectionState::is_connected);
                    write_value(
                        &mut stdout,
                        &json!({"type":"connection_path","content":{"path":path,"online":online}}),
                    )?;
                    match status {
                        Some(
                            ConnectionState::Syncing { .. } | ConnectionState::Connected { .. },
                        ) => connected = true,
                        Some(ConnectionState::Reconnecting { .. }) if !connected => {}
                        _ => {
                            return Err(io::Error::other(format!(
                                "Native machine disconnected: {status:?}"
                            )));
                        }
                    }
                }
                Input::Hosting(update) => {
                    if let Some(reply) = hosting.as_mut().and_then(|h| h.update(*update)) {
                        write_value(&mut stdout, &reply)?;
                    }
                }
                Input::Original(id, content, last) => {
                    if transfers.contains_key(&id) {
                        write_value(&mut stdout, &json!({"type":"original","content":content}))?;
                        if last {
                            transfers.remove(&id);
                        }
                    }
                }
            }
        }
    });
    to_host.close();
    from_host.close();
    match result {
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

fn write_value(output: &mut impl Write, value: &impl serde::Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *output, value)?;
    writeln!(output)?;
    output.flush()
}

struct Reading(OpenedOriginal);
impl Drop for Reading {
    fn drop(&mut self) {
        self.0.reader.cancel();
    }
}

async fn stream_original(
    id: u64,
    opener: Option<Arc<dyn OriginalOpener>>,
    target: OriginalTarget,
    output: Sender<(u64, Value, bool)>,
) {
    let result = async {
        let opener = opener.ok_or_else(|| "Original file transfer is unavailable".to_string())?;
        let mut original = Reading(opener.open(target).await.map_err(|e| e.message)?);
        output
            .send((id, json!({"id":id,"metadata":original.0.metadata}), false))
            .await
            .map_err(|e| e.to_string())?;
        while let Some(block) = original.0.reader.read().await.map_err(|e| e.message)? {
            let block = base64::engine::general_purpose::STANDARD.encode(block);
            output
                .send((id, json!({"id":id,"block":block}), false))
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok::<_, String>(())
    }
    .await;
    let content = match result {
        Ok(()) => json!({"id":id,"complete":true}),
        Err(error) => json!({"id":id,"error":error}),
    };
    let _ = output.send((id, content, true)).await;
}
