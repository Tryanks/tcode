use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use futures_util::{SinkExt as _, StreamExt as _};
use tcode_client::host::{FileFailure, Transport};
use tcode_client::original::OriginalOpener;
use tcode_client::page::{OwnMachines, PageCall, PageEvent, PageLine};
use tcode_client::pairing::{HostsChange, PairError, PairedHost};
use tcode_client::{ConnectionFailure, ConnectionState};
use tcode_protocol::{
    ClientMessage, ClientPayload, HostMessage, HostingAction, Query, QueryResponse,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use super::{PING_INTERVAL, Shared, bearer, json_response, same_origin, ws_send_json};
use crate::http::{Request, response};
use crate::identity::{self, DeviceIdentity};
use crate::native_host::{default_device_name, default_device_platform};

type Opened = HashMap<(uuid::Uuid, String), Vec<Arc<dyn OriginalOpener>>>;

pub(super) struct Machines {
    data_dir: PathBuf,
    device: Mutex<Option<DeviceIdentity>>,
    opened: Mutex<Opened>,
}

impl Machines {
    pub(super) fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            device: Mutex::new(None),
            opened: Mutex::default(),
        }
    }

    pub(super) fn changes(&self) -> async_channel::Receiver<()> {
        crate::hosts::watch(&self.data_dir)
    }

    pub(super) fn originals(
        &self,
        login: uuid::Uuid,
        host_id: &str,
    ) -> Option<Arc<dyn OriginalOpener>> {
        let opened = self.opened.lock().unwrap();
        opened.get(&(login, host_id.to_owned()))?.last().cloned()
    }

    pub(super) fn change_hosts(&self, change: HostsChange) -> io::Result<()> {
        let stamps = matches!(change, HostsChange::Connected { .. });
        crate::hosts::update_hosts(&self.data_dir, |hosts| change.apply(hosts))?;
        if !stamps && let Some(device) = &*self.device.lock().unwrap() {
            device.hosts_changed();
        }
        Ok(())
    }
}

impl Shared {
    pub(super) fn device(&self) -> Result<DeviceIdentity, String> {
        let mut open = self.machines.device.lock().unwrap();
        let device = match &*open {
            Some(device) => device.clone(),
            None => {
                let device = DeviceIdentity::load_or_create(&self.machines.data_dir)
                    .map_err(|error| format!("{}: {error}", identity::DEVICE_FILE))?;
                device.set_details(default_device_name(), default_device_platform());
                open.insert(device).clone()
            }
        };
        device.set_update_way(self.update.lock().unwrap().clone());
        Ok(device)
    }

    pub(super) fn own_machines(&self) -> OwnMachines {
        let data_dir = &self.machines.data_dir;
        let id = identity::existing_machine_id(data_dir).unwrap_or_else(|error| {
            log::error!("{}: {error}", identity::HOST_FILE);
            None
        });
        let groups = identity::existing_machine_groups(data_dir).unwrap_or_else(|error| {
            log::error!("{}: {error}", identity::HOST_FILE);
            Vec::new()
        });
        OwnMachines {
            id: id.map(|id| id.to_string()),
            name: self
                .hosting(HostingAction::State)
                .ok()
                .map(|state| state.host_name),
            groups,
            hosts: crate::hosts::load_hosts(data_dir)
                .map_err(|error| FileFailure::new("hosts.json", error)),
        }
    }
}

pub(super) async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    request: Request,
    shared: &Arc<Shared>,
) -> io::Result<()> {
    if !shared.auth.lock().unwrap().token_is_valid(bearer(&request)) {
        return response(stream, "401 Unauthorized", "text/plain", b"invalid token").await;
    }
    if !same_origin(&request) {
        return response(stream, "403 Forbidden", "text/plain", b"foreign origin").await;
    }
    if request.method == "GET" {
        return json_response(stream, "200 OK", &shared.own_machines()).await;
    }
    let Ok(call) = serde_json::from_slice::<PageCall>(&request.body) else {
        return response(
            stream,
            "400 Bad Request",
            "text/plain",
            b"malformed request",
        )
        .await;
    };
    match call {
        PageCall::Pair { invite, address } => {
            let paired = match shared.device() {
                Ok(device) => crate::pair(&invite, address, &device).await,
                Err(error) => Err(PairError::Device(error)),
            };
            json_response(stream, "200 OK", &paired).await
        }
        PageCall::Update { host, request } => {
            let asked = match shared.device() {
                Ok(device) => crate::client::request_update(&host, &device, request).await,
                Err(error) => Err(ConnectionFailure::Unreachable(Some(error))),
            };
            json_response(stream, "200 OK", &asked).await
        }
        PageCall::Hosts { change } => {
            let changed = shared
                .machines
                .change_hosts(change)
                .map_err(|error| FileFailure::new("hosts.json", error));
            json_response(stream, "200 OK", &changed).await
        }
    }
}

struct Link {
    shared: Arc<Shared>,
    key: (uuid::Uuid, String),
    transport: Transport,
}

impl Link {
    fn open(shared: Arc<Shared>, login: uuid::Uuid, host: &PairedHost) -> Result<Self, String> {
        let transport = crate::connect(host, &shared.device()?);
        let key = (login, host.host_id.clone());
        if let Some(originals) = &transport.originals {
            let mut opened = shared.machines.opened.lock().unwrap();
            opened
                .entry(key.clone())
                .or_default()
                .push(originals.clone());
        }
        Ok(Self {
            shared,
            key,
            transport,
        })
    }

    fn event(&self, state: ConnectionState) -> PageLine {
        let host = match state {
            ConnectionState::Connected { .. } | ConnectionState::Syncing { .. } => self
                .transport
                .current_host
                .as_ref()
                .map(|live| Box::new(live.snapshot())),
            _ => None,
        };
        PageLine {
            page: PageEvent::Link { state, host },
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.transport.to_host.close();
        self.transport.from_host.close();
        let Some(originals) = &self.transport.originals else {
            return;
        };
        let mut opened = self.shared.machines.opened.lock().unwrap();
        if let Some(links) = opened.get_mut(&self.key) {
            links.retain(|link| !Arc::ptr_eq(link, originals));
            if links.is_empty() {
                opened.remove(&self.key);
            }
        }
    }
}

fn pong(line: &str) -> Option<HostMessage> {
    const PING_LEN: usize = 256;
    if line.len() > PING_LEN {
        return None;
    }
    let ClientMessage { id, payload, .. } = serde_json::from_str(line).ok()?;
    matches!(payload, ClientPayload::Query(Query::Ping)).then_some(HostMessage::QueryResult {
        id,
        result: Ok(QueryResponse::Pong),
    })
}

pub(super) async fn relay<S>(
    websocket: &mut WebSocketStream<S>,
    shared: Arc<Shared>,
    login: uuid::Uuid,
    token: &str,
    host: &PairedHost,
) -> io::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let link = match Link::open(shared.clone(), login, host) {
        Ok(link) => link,
        Err(error) => {
            log::error!("{error}");
            let refused = PageLine {
                page: PageEvent::Link {
                    state: ConnectionState::Offline {
                        reason: ConnectionFailure::Unreachable(Some(error)),
                    },
                    host: None,
                },
            };
            return ws_send_json(websocket, &refused).await;
        }
    };
    let (to_host, from_host, states) = (
        &link.transport.to_host,
        &link.transport.from_host,
        &link.transport.state,
    );
    let (freed, space) = async_channel::bounded(1);
    to_host.on_space(freed);
    let mut held: Option<String> = None;
    let mut unanswered_pings = 0_u8;
    loop {
        enum Input {
            Page(Option<Result<Message, tokio_tungstenite::tungstenite::Error>>),
            Space,
            State(ConnectionState),
            Line(Result<String, async_channel::RecvError>),
            Ping,
            Shutdown,
        }
        let input = tokio::select! {
            _ = shared.shutdown.recv() => Input::Shutdown,
            Ok(state) = states.recv() => Input::State(state),
            _ = space.recv(), if held.is_some() => Input::Space,
            line = from_host.recv() => Input::Line(line),
            message = websocket.next(), if held.is_none() => Input::Page(message),
            _ = tokio::time::sleep(PING_INTERVAL) => Input::Ping,
        };
        if !shared.auth.lock().unwrap().token_is_valid(token) {
            break;
        }
        match input {
            Input::Page(Some(Ok(Message::Text(line)))) => {
                if let Some(pong) = pong(&line) {
                    ws_send_json(websocket, &pong).await?;
                    continue;
                }
                held = Some(format!("{line}\n"));
            }
            Input::Page(Some(Ok(Message::Ping(payload)))) => websocket
                .send(Message::Pong(payload))
                .await
                .map_err(io::Error::other)?,
            Input::Page(Some(Ok(Message::Pong(_)))) => unanswered_pings = 0,
            Input::Page(Some(Ok(Message::Close(_))) | Some(Err(_)) | None) | Input::Shutdown => {
                break;
            }
            Input::Page(Some(Ok(_))) | Input::Space => {}
            Input::State(state) => ws_send_json(websocket, &link.event(state)).await?,
            Input::Line(Ok(line)) => websocket
                .send(Message::Text(line.trim_end().to_owned().into()))
                .await
                .map_err(io::Error::other)?,
            Input::Line(Err(_)) => {
                while let Ok(state) = states.try_recv() {
                    ws_send_json(websocket, &link.event(state)).await?;
                }
                break;
            }
            Input::Ping if held.is_some() => {
                let waiting = PageLine {
                    page: PageEvent::Waiting,
                };
                ws_send_json(websocket, &waiting).await?;
            }
            Input::Ping if unanswered_pings >= 2 => break,
            Input::Ping => {
                unanswered_pings += 1;
                websocket
                    .send(Message::Ping(Vec::new().into()))
                    .await
                    .map_err(io::Error::other)?;
            }
        }
        if let Some(line) = held.take() {
            match to_host.try_send(line) {
                Ok(()) => {}
                Err(async_channel::TrySendError::Full(line)) => held = Some(line),
                Err(async_channel::TrySendError::Closed(_)) => {}
            }
        }
    }
    let _ = websocket.close(None).await;
    Ok(())
}
