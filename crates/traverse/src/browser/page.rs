use super::*;
use async_channel::{Receiver, Sender};
use tcode_client::{
    host::Transport,
    page::OwnMachines,
    pairing::{HostsChange, PairedHost},
};

#[derive(Clone, Copy)]
pub struct BrowserApp {
    pub assets: StaticBundle,
    pub max_input: usize,
    pub run: fn(BrowserPage) -> io::Result<()>,
}

pub struct BrowserPage {
    pub host: PageHost,
    pub settings: String,
    pub storage: PageStorage,
    pub incoming: Receiver<Vec<u8>>,
    pub outgoing: Sender<Vec<u8>>,
}

#[derive(Clone)]
pub struct PageHost {
    pub(super) shared: Arc<Shared>,
    token: Arc<str>,
}

impl PageHost {
    pub(super) fn online(&self) -> bool {
        !self.shared.shutdown.is_closed()
            && self.shared.auth.lock().unwrap().token_is_valid(&self.token)
    }

    pub fn machines(&self) -> OwnMachines {
        self.shared.own_machines()
    }

    pub fn changes(&self) -> Receiver<()> {
        self.shared.machines.changes()
    }

    pub fn change(&self, change: HostsChange) -> io::Result<()> {
        if !self.online() {
            return Err(io::ErrorKind::NotConnected.into());
        }
        self.shared.machines.change_hosts(change)
    }

    fn device(&self) -> Result<crate::identity::DeviceIdentity, String> {
        if !self.online() {
            return Err("Browser disconnected".into());
        }
        self.shared.device()
    }

    pub fn connect(&self, host: &PairedHost) -> Transport {
        crate::native_host::connect_with_device(self.device(), host)
    }

    pub fn pair(
        &self,
        invite: tcode_client::pairing::PairInvite,
        address: Option<std::net::IpAddr>,
    ) -> tcode_client::host::HostFuture<'static, Result<PairedHost, crate::PairError>> {
        crate::native_host::pair_with_device(self.device(), invite, address)
    }
    pub fn request_update(
        &self,
        host: &PairedHost,
        request: tcode_protocol::UpdateRequest,
    ) -> tcode_client::host::HostFuture<
        'static,
        Result<tcode_protocol::UpdateReply, tcode_client::ConnectionFailure>,
    > {
        crate::native_host::request_update_with_device(self.device(), host, request)
    }
    pub fn local(&self) -> Transport {
        let connection = self.shared.attach(&self.token, self.shared.policy);
        let (_, state) = async_channel::unbounded();
        Transport {
            to_host: connection.to_host.into(),
            from_host: connection.from_host,
            state,
            originals: Some(Arc::new(self.clone())),
            current_host: None,
        }
    }
}

pub(super) async fn run<S: AsyncRead + AsyncWrite + Unpin>(
    socket: &mut WebSocketStream<S>,
    shared: Arc<Shared>,
    token: String,
    app: BrowserApp,
) -> io::Result<()> {
    let host = PageHost {
        shared: shared.clone(),
        token: token.into(),
    };
    let mut changes = shared.devices_changed.subscribe();
    let id = shared.auth.lock().unwrap().host_id;
    ws_send_json(socket, &serde_json::json!({"type":"hello_ok","host_id":id})).await?;
    let Some(Ok(Message::Text(settings))) = tokio::time::timeout(PING_INTERVAL, socket.next())
        .await
        .ok()
        .flatten()
    else {
        return Ok(());
    };
    if !host.online() {
        return Ok(());
    }
    let (storage, mut store) = storage::Channel::new();
    let (input, incoming) = async_channel::bounded(128);
    let (outgoing, output) = async_channel::bounded(8);
    let page = BrowserPage {
        host: host.clone(),
        settings: settings.to_string(),
        storage,
        incoming,
        outgoing,
    };
    std::thread::Builder::new()
        .name("tcode-page".into())
        .spawn(move || {
            if let Err(error) = (app.run)(page) {
                log::warn!("browser page closed: {error}");
            }
        })?;
    let mut missed = 0;
    let mut ping = tokio::time::interval(PING_INTERVAL);
    ping.tick().await;
    loop {
        if !host.online() {
            let _ = ws_send_json(
                socket,
                &serde_json::json!({"type":"hello_rejected","reason":"token"}),
            )
            .await;
            break;
        }
        let message = tokio::select! {
            _=shared.shutdown.recv()=>break,
            _=changes.changed()=>continue,
            _=ping.tick()=>{
                if missed>=2 {break}
                missed+=1;
                Message::Ping(Default::default())
            }
            Ok(request) = store.requests.recv(), if store.available() => Message::Text(store.start(request).into()),
            line=output.recv()=>match line {
                Ok(bytes)=>Message::Binary(bytes.into()),
                Err(_)=>break,
            },
            line = socket.next() => match line {
                Some(Ok(Message::Binary(bytes))) if bytes.len() <= app.max_input => {
                    if input.try_send(bytes.to_vec()).is_err() { break; }
                    continue;
                }
                Some(Ok(Message::Text(text))) if store.complete(&text) => continue,
                Some(Ok(Message::Ping(payload)))=>Message::Pong(payload),
                Some(Ok(Message::Pong(_)))=>{missed=0;continue}
                _=>break,
            },
        };
        tokio::time::timeout(PING_INTERVAL, socket.send(message))
            .await
            .map_err(io::Error::other)?
            .map_err(io::Error::other)?;
    }
    let _ = socket.close(None).await;
    Ok(())
}

impl Shared {
    pub(super) fn attach(
        self: &Arc<Self>,
        token: &str,
        policy: tcode_client::attachment::AttachmentPolicy,
    ) -> crate::Connection {
        let attachment = self.mux.attach(tcode_protocol::Principal::Full, policy);
        let (to_host, commands) = async_channel::bounded::<String>(64);
        let (output, from_host) = async_channel::bounded(1);
        let scope = auth::hex_hash(token.as_bytes());
        let token = token.to_owned();
        let shared = self.clone();
        runtime().spawn(async move{
            let mut following=None;
            let mut changed=shared.devices_changed.subscribe();
            let relay=async {
                loop {
                    let line=tokio::select!{
                        _=shared.shutdown.recv()=>break,
                        _=output.closed()=>break,
                        _=changed.changed()=>{
                            if !shared.auth.lock().unwrap().token_is_valid(&token){break;}
                            continue;
                        }
                        line=commands.recv()=>{
                            let Ok(line)=line else {break};
                            if !shared.auth.lock().unwrap().token_is_valid(&token){break;}
                            let Ok(mut value)=serde_json::from_str::<serde_json::Value>(&line) else {break};
                            if let Some(reply)=answer(&shared,&value,&mut following) {
                                tcode_protocol::encode_line(&reply)
                            } else {
                                if let Some(key)=value.get("key").and_then(serde_json::Value::as_str){
                                    value["key"]=format!("{scope}:{key}").into();
                                }
                                let Ok(line)=tcode_protocol::encode_line(&value) else {break};
                                if attachment.to_host.send(line).await.is_err() {break;}
                                continue;
                            }
                        }
                        line=attachment.from_host.recv()=>{
                            let Ok(line)=line else {break};
                            Ok(line)
                        }
                        ()=Following::changed(&mut following)=>{
                            let Some(follow)=following.as_mut() else {continue};
                            let Ok(state)=shared.hosting(HostingAction::State) else {continue};
                            if crate::host::same_hosting(&follow.last,&state){continue;}
                            follow.last=state.clone();
                            tcode_protocol::encode_line(&crate::host::hosting_event(None,state))
                        }
                    };
                    let Ok(line)=line else{break};
                    if output.send(line).await.is_err(){break}
                }
            };
            tokio::select!{
                ()=relay=>{}
                ()=attachment.to_host.closed()=>{}
            }
            attachment.to_host.close();
        });
        crate::Connection { to_host, from_host }
    }
}
