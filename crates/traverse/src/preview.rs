use std::{
    collections::HashMap,
    io,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_lite::io::AsyncWriteExt as _;
use tcode_client::{
    host::{StreamTarget, Tunnel, TunnelOpener},
    pairing::PairedHost,
};
use tokio::{
    io::{AsyncBufRead, AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, BufReader},
    net::{TcpListener, TcpStream},
    task::JoinSet,
};
use url::Url;

use crate::{
    http::{MAX_HEAD_BYTES, Request, read_request, response},
    runtime::runtime,
};

#[derive(Clone)]
pub struct PreviewEndpoint {
    current: Arc<Mutex<PreviewConnection>>,
}

#[derive(Clone)]
struct PreviewConnection {
    host: PairedHost,
    tunnels: Arc<dyn TunnelOpener>,
    retired: async_channel::Receiver<()>,
    _live: async_channel::Sender<()>,
}

impl PreviewConnection {
    fn new(host: &PairedHost, tunnels: Arc<dyn TunnelOpener>) -> Self {
        let (live, retired) = async_channel::bounded(1);
        Self {
            host: host.clone(),
            tunnels,
            retired,
            _live: live,
        }
    }

    async fn tunnel(&self, host: &str, port: u16) -> io::Result<Tunnel> {
        let target = StreamTarget::Tcp {
            host: host.to_owned(),
            port,
        };
        self.tunnels.open(target).await.map_err(|error| {
            let message = match error.kind() {
                io::ErrorKind::NotConnected => format!("Not connected to {}", self.host.name),
                io::ErrorKind::ConnectionRefused => format!(
                    "{} could not connect to {host}:{port}: {error}",
                    self.host.name
                ),
                io::ErrorKind::TimedOut => {
                    format!(
                        "Timed out connecting to {host}:{port} on {}",
                        self.host.name
                    )
                }
                _ => format!("Preview tunnel to {host}:{port} failed: {error}"),
            };
            io::Error::new(error.kind(), message)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyEntry {
    pub origin: String,
}

impl PreviewEndpoint {
    pub fn new(host: &PairedHost, tunnels: Arc<dyn TunnelOpener>) -> Self {
        Self {
            current: Arc::new(Mutex::new(PreviewConnection::new(host, tunnels))),
        }
    }

    pub fn update(&self, host: &PairedHost) -> Result<(), String> {
        let mut current = self.current.lock().unwrap();
        if host.host_id != current.host.host_id {
            return Err("Preview belongs to a different paired machine".into());
        }
        if current.host == *host {
            return Ok(());
        }
        current.retired.close();
        *current = PreviewConnection::new(host, current.tunnels.clone());
        Ok(())
    }

    fn connection(&self) -> PreviewConnection {
        self.current.lock().unwrap().clone()
    }
}

struct Task(tokio::task::JoinHandle<()>);

impl Task {
    fn spawn(future: impl Future<Output = ()> + Send + 'static) -> Self {
        Self(runtime().spawn(future))
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn accept_loop<F, Fut>(listener: TcpListener, host: PreviewEndpoint, serve: F) -> Task
where
    F: Fn(TcpStream, PreviewConnection) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    Task::spawn(async move {
        let mut connections = JoinSet::new();
        while let Ok((socket, _)) = listener.accept().await {
            let connection = host.connection();
            let retired = connection.retired.clone();
            let served = serve(socket, connection);
            connections.spawn(async move {
                tokio::select! {
                    () = served => {}
                    _ = retired.recv() => {}
                }
            });
        }
    })
}

fn into_tokio(listener: std::net::TcpListener) -> io::Result<TcpListener> {
    listener.set_nonblocking(true)?;
    let _guard = runtime().enter();
    TcpListener::from_std(listener)
}

pub struct AttachedPreview {
    live: tcode_client::host::LiveHost,
    endpoint: PreviewEndpoint,
    views: HashMap<String, PreviewView>,
}

struct PreviewView {
    proxy: NativeProxy,
    routes: PreviewRoutes,
}

#[derive(Default, serde::Deserialize)]
pub struct DevicePreviewRequest {
    preview_proxy: Option<ProxyAction>,
    preview_url: Option<String>,
    preview_slot: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(tag = "type", content = "slot", rename_all = "snake_case")]
enum ProxyAction {
    Open(String),
    Close(String),
}

impl DevicePreviewRequest {
    pub fn present(&self) -> bool {
        self.preview_proxy.is_some() || self.preview_url.is_some()
    }

    pub fn respond(
        self,
        attachment: Option<&mut AttachedPreview>,
    ) -> Result<Option<String>, tcode_protocol::ProtocolError> {
        let result = attachment
            .ok_or_else(|| "Remote preview transport unavailable".to_owned())
            .and_then(|preview| {
                if let Some(action) = self.preview_proxy {
                    return preview.proxy(action);
                }
                let url = self.preview_url.ok_or("Missing preview URL")?;
                preview
                    .navigate(&url, self.preview_slot.as_deref())
                    .map(Some)
            });
        result.map_err(|message| tcode_protocol::ProtocolError::new("preview", message))
    }
}

impl AttachedPreview {
    pub fn new(live: tcode_client::host::LiveHost) -> Option<Self> {
        let endpoint = PreviewEndpoint::new(&live.snapshot(), live.tunnels()?);
        Some(Self {
            live,
            views: HashMap::new(),
            endpoint,
        })
    }

    fn proxy(&mut self, action: ProxyAction) -> Result<Option<String>, String> {
        use std::collections::hash_map::Entry;
        match action {
            ProxyAction::Open(slot) => {
                if slot.is_empty() || slot.len() > 128 {
                    return Err("Invalid preview slot".into());
                }
                self.endpoint.update(&self.live.snapshot())?;
                let view = match self.views.entry(slot) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => entry.insert(PreviewView {
                        proxy: NativeProxy::new(self.endpoint.clone())?,
                        routes: PreviewRoutes::new(self.endpoint.clone()),
                    }),
                };
                Ok(Some(view.proxy.origin().to_owned()))
            }
            ProxyAction::Close(slot) => {
                self.views.remove(&slot);
                Ok(None)
            }
        }
    }

    fn navigate(&mut self, logical: &str, slot: Option<&str>) -> Result<String, String> {
        let url = Url::parse(logical).map_err(|e| e.to_string())?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err("Preview requires an HTTP or HTTPS URL".into());
        }
        self.endpoint.update(&self.live.snapshot())?;
        match slot {
            Some(slot) => self
                .views
                .get_mut(slot)
                .ok_or("Preview slot closed")?
                .routes
                .navigate(logical),
            None if !loopback(&url) => Ok(logical.to_owned()),
            None => Err("Open the remote page in Preview first.".to_owned()),
        }
    }
}

struct Route {
    remote: Url,
    port: u16,
    _listeners: Vec<Task>,
}

pub struct PreviewRoutes {
    host: PreviewEndpoint,
    routes: HashMap<String, Route>,
    error: Arc<Mutex<Option<(String, String)>>>,
    current: Option<String>,
    changes: async_channel::Receiver<()>,
    changed: async_channel::Sender<()>,
}

impl PreviewRoutes {
    pub fn new(host: PreviewEndpoint) -> Self {
        let (changed, changes) = async_channel::bounded(1);
        Self {
            changed,
            changes,
            host,
            routes: HashMap::new(),
            error: Arc::new(Mutex::new(None)),
            current: None,
        }
    }

    pub fn navigate(&mut self, intent: &str) -> Result<String, String> {
        *self.error.lock().unwrap() = None;
        self.current = Some(intent.into());
        let result = self.map(intent);
        if let Err(error) = &result {
            *self.error.lock().unwrap() = Some((intent.into(), error.clone()));
        }
        result
    }

    pub fn navigation(&mut self, actual: &str) -> Result<String, String> {
        if self.route_for_actual(actual).is_some() {
            *self.error.lock().unwrap() = None;
            self.current = Some(self.logical_url(actual));
            return Ok(actual.into());
        }
        if actual == "about:blank" {
            return Ok(actual.into());
        }
        self.navigate(actual)
    }

    pub fn current_url(&self) -> Option<&str> {
        self.current.as_deref()
    }

    pub fn logical_url(&self, actual: &str) -> String {
        let Some(route) = self.route_for_actual(actual) else {
            return actual.into();
        };
        let mut url = Url::parse(actual).unwrap();
        let _ = url.set_port(route.remote.port_or_known_default());
        url.into()
    }

    pub fn external_url(&self, logical: &str) -> Option<String> {
        let mut url = Url::parse(logical).ok()?;
        if !loopback(&url) {
            return Some(logical.into());
        }
        let route = self.routes.get(&authority(&url)?)?;
        url.set_port(Some(route.port)).ok()?;
        Some(url.into())
    }

    fn route_for_actual(&self, actual: &str) -> Option<&Route> {
        let url = Url::parse(actual).ok()?;
        self.routes.values().find(|route| {
            url.host() == route.remote.host() && url.port_or_known_default() == Some(route.port)
        })
    }

    fn map(&mut self, intent: &str) -> Result<String, String> {
        let mut url = Url::parse(intent).map_err(|_| "Invalid preview URL")?;
        if !loopback(&url) {
            return Ok(intent.into());
        }
        let destination = authority(&url).ok_or("Missing preview port")?;
        let port = if let Some(route) = self.routes.get(&destination) {
            route.port
        } else {
            let listeners =
                bind_loopback(&url).map_err(|_| "Could not allocate a local preview listener")?;
            let port = listeners[0]
                .local_addr()
                .map_err(|_| "Could not read preview port")?
                .port();
            let mut tasks = Vec::new();
            for listener in listeners {
                let listener =
                    into_tokio(listener).map_err(|_| "Could not start preview listener")?;
                let destination = destination.clone();
                let error = self.error.clone();
                let changed = self.changed.clone();
                tasks.push(accept_loop(
                    listener,
                    self.host.clone(),
                    move |socket, connection| {
                        let destination = destination.clone();
                        let error = error.clone();
                        let changed = changed.clone();
                        async move {
                            if let Err(failure) = forward(socket, &connection, &destination).await {
                                *error.lock().unwrap() = Some((destination, failure.to_string()));
                                let _ = changed.try_send(());
                            }
                        }
                    },
                ));
            }
            self.routes.insert(
                destination,
                Route {
                    remote: url.clone(),
                    port,
                    _listeners: tasks,
                },
            );
            port
        };
        url.set_port(Some(port))
            .map_err(|_| "Invalid preview port")?;
        Ok(url.into())
    }

    pub fn error(&self) -> Option<String> {
        let error = self.error.lock().unwrap();
        let (destination, message) = error.as_ref()?;
        let current = self.current.as_deref()?;
        (destination == current
            || Url::parse(current)
                .ok()
                .and_then(|url| authority(&url))
                .as_ref()
                == Some(destination))
        .then(|| message.clone())
    }

    pub fn changes(&self) -> async_channel::Receiver<()> {
        self.changes.clone()
    }
}

fn authority(url: &Url) -> Option<String> {
    Some(format!(
        "{}:{}",
        url.host_str()?,
        url.port_or_known_default()?
    ))
}

fn loopback(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some_and(|host| {
            host == "localhost"
                || host
                    .trim_matches(['[', ']'])
                    .parse::<IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        })
}

fn bind_loopback(url: &Url) -> io::Result<Vec<std::net::TcpListener>> {
    let host = url.host_str().unwrap();
    if host != "localhost" {
        return Ok(vec![std::net::TcpListener::bind((
            host.trim_matches(['[', ']']),
            0,
        ))?]);
    }
    for _ in 0..8 {
        let v4 = std::net::TcpListener::bind("127.0.0.1:0")?;
        match std::net::TcpListener::bind(("::1", v4.local_addr()?.port())) {
            Ok(v6) => return Ok(vec![v4, v6]),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AddrInUse,
        "Could not reserve localhost preview port",
    ))
}

async fn forward(
    socket: TcpStream,
    connection: &PreviewConnection,
    destination: &str,
) -> io::Result<()> {
    let (host, port) = split_authority(destination)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid preview port"))?;
    let tunnel = connection.tunnel(host, port).await?;
    let (read, write) = socket.into_split();
    let _ = pipe(read, write, tunnel).await;
    Ok(())
}

fn split_authority(authority: &str) -> Option<(&str, u16)> {
    let (host, port) = authority.rsplit_once(':')?;
    Some((host.trim_matches(['[', ']']), port.parse().ok()?))
}

async fn pipe<R, W>(mut browser_read: R, mut browser_write: W, tunnel: Tunnel) -> io::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let Tunnel {
        mut read,
        mut write,
    } = tunnel;
    tokio::try_join!(
        async {
            copy_to_tunnel(&mut browser_read, &mut write, u64::MAX).await?;
            write.close().await
        },
        async {
            copy_from_tunnel(&mut read, &mut browser_write).await?;
            browser_write.shutdown().await
        },
    )
    .map(|_| ())
}

async fn copy_to_tunnel<R, W>(reader: &mut R, writer: &mut W, limit: u64) -> io::Result<()>
where
    R: AsyncRead + Unpin,
    W: futures_lite::AsyncWrite + Unpin,
{
    let mut bytes = [0_u8; 16 * 1024];
    let mut remaining = limit;
    while remaining > 0 {
        let window = bytes
            .len()
            .min(usize::try_from(remaining).unwrap_or(usize::MAX));
        let count = tokio::io::AsyncReadExt::read(reader, &mut bytes[..window]).await?;
        if count == 0 {
            return Ok(());
        }
        remaining -= count as u64;
        futures_lite::AsyncWriteExt::write_all(writer, &bytes[..count]).await?;
    }
    Ok(())
}

async fn copy_from_tunnel<R, W>(reader: &mut R, writer: &mut W) -> io::Result<()>
where
    R: futures_lite::AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut bytes = [0_u8; 16 * 1024];
    loop {
        let count = futures_lite::AsyncReadExt::read(reader, &mut bytes).await?;
        if count == 0 {
            return Ok(());
        }
        tokio::io::AsyncWriteExt::write_all(writer, &bytes[..count]).await?;
    }
}

pub struct NativeProxy {
    origin: String,
    _listener: Task,
}

impl NativeProxy {
    pub fn new(host: PreviewEndpoint) -> Result<Self, String> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let origin = format!(
            "http://{}",
            listener.local_addr().map_err(|e| e.to_string())?
        );
        let listener = into_tokio(listener).map_err(|e| e.to_string())?;
        let task = accept_loop(listener, host, |browser, connection| async move {
            if let Err(error) = proxy(browser, &connection).await {
                log::debug!("preview proxy connection ended: {error}");
            }
        });
        Ok(Self {
            origin,
            _listener: task,
        })
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }

    pub fn entry(&self) -> ProxyEntry {
        ProxyEntry {
            origin: self.origin.clone(),
        }
    }
}

fn hop_by_hop(name: &str, nominated: &str) -> bool {
    matches!(
        name,
        "host"
            | "proxy-authorization"
            | "proxy-connection"
            | "connection"
            | "keep-alive"
            | "trailer"
    ) || (!matches!(name, "content-length" | "transfer-encoding" | "upgrade")
        && nominated
            .split(',')
            .any(|nominee| nominee.trim().eq_ignore_ascii_case(name)))
}

async fn proxy(browser: TcpStream, connection: &PreviewConnection) -> io::Result<()> {
    async fn reject_proxy<W: AsyncWrite + Unpin>(
        write: &mut W,
        status: &str,
        body: &[u8],
        error: io::Error,
    ) -> io::Error {
        let _ = response(write, status, "text/plain", body).await;
        error
    }
    let (browser_read, mut browser_write) = browser.into_split();
    let mut browser_read = BufReader::new(browser_read);
    let request = match read_request(&mut browser_read).await {
        Ok(request) => request,
        Err(error) => {
            return Err(reject_proxy(
                &mut browser_write,
                "400 Bad Request",
                b"malformed request",
                error,
            )
            .await);
        }
    };
    let connect = request.method == "CONNECT";
    let target = if connect {
        Url::parse(&format!("https://{}/", request.path)).ok()
    } else if request.path.starts_with("http://") {
        Url::parse(&request.path).ok()
    } else {
        None
    };
    let target = target.filter(|target| {
        target.host_str().is_some()
            && target.username().is_empty()
            && target.password().is_none()
            && (!connect || (target.path() == "/" && target.query().is_none()))
    });
    let Some(target) = target else {
        return Err(reject_proxy(
            &mut browser_write,
            "400 Bad Request",
            b"expected CONNECT host:port or an absolute-form request",
            io::Error::new(io::ErrorKind::InvalidData, "invalid proxy target"),
        )
        .await);
    };
    let chunked = request.headers.get("transfer-encoding").map(String::as_str);
    let length = request
        .headers
        .get("content-length")
        .map(|value| value.parse::<u64>())
        .transpose()
        .ok()
        .flatten();
    if chunked.is_some_and(|value| !value.eq_ignore_ascii_case("chunked"))
        || (chunked.is_some() && request.headers.contains_key("content-length"))
        || (request.headers.contains_key("content-length") && length.is_none())
    {
        return Err(reject_proxy(
            &mut browser_write,
            "400 Bad Request",
            b"ambiguous request framing",
            io::Error::new(io::ErrorKind::InvalidData, "ambiguous request framing"),
        )
        .await);
    }
    let upgrade = request
        .headers
        .get("upgrade")
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"));
    let host = target.host_str().unwrap().trim_matches(['[', ']']);
    let port = target.port_or_known_default().unwrap();
    let tunnel = match connection.tunnel(host, port).await {
        Ok(tunnel) => tunnel,
        Err(error) => {
            let msg = error.to_string();
            return Err(
                reject_proxy(&mut browser_write, "502 Bad Gateway", msg.as_bytes(), error).await,
            );
        }
    };
    let Tunnel {
        mut read,
        mut write,
    } = tunnel;
    if connect {
        browser_write
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await?;
    } else {
        write
            .write_all(origin_form(&request, &target, upgrade).as_bytes())
            .await?;
    }
    if connect || upgrade {
        return pipe(browser_read, browser_write, Tunnel { read, write }).await;
    }
    tokio::select! {
        result = async {
            upload(&mut browser_read, &mut write, length.unwrap_or(0), chunked.is_some()).await?;
            std::future::pending::<io::Result<()>>().await
        } => result?,
        result = copy_from_tunnel(&mut read, &mut browser_write) => result?,
    }
    browser_write.shutdown().await?;
    let _ = tokio::time::timeout(Duration::from_secs(1), async {
        let mut sink = [0; 1024];
        while browser_read.read(&mut sink).await? != 0 {}
        io::Result::Ok(())
    })
    .await;
    Ok(())
}

fn origin_form(request: &Request, target: &Url, upgrade: bool) -> String {
    let path = &target[url::Position::BeforePath..url::Position::AfterQuery];
    let authority = authority(target).unwrap();
    let connection = if upgrade { "Upgrade" } else { "close" };
    let mut head = format!(
        "{} {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: {connection}\r\n",
        request.method
    );
    let nominated = request
        .headers
        .get("connection")
        .map(String::as_str)
        .unwrap_or_default();
    let mut names: Vec<&String> = request.headers.keys().collect();
    names.sort();
    for name in names {
        if hop_by_hop(name, nominated) {
            continue;
        }
        head.push_str(&format!("{name}: {}\r\n", request.headers[name]));
    }
    head.push_str("\r\n");
    head
}

async fn upload<R, W>(reader: &mut R, writer: &mut W, length: u64, chunked: bool) -> io::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: futures_lite::AsyncWrite + Unpin,
{
    if !chunked {
        return copy_to_tunnel(reader, writer, length).await;
    }
    loop {
        let line = line_read(reader).await?;
        let size = u64::from_str_radix(line.trim().split(';').next().unwrap_or_default(), 16)
            .map_err(io::Error::other)?;
        if size == 0 {
            let mut total = 0;
            loop {
                let trailer = line_read(reader).await?;
                total += trailer.len();
                if total > MAX_HEAD_BYTES {
                    return Err(io::Error::other("trailers too large"));
                }
                if trailer == "\r\n" {
                    break;
                }
            }
            writer.write_all(b"0\r\n\r\n").await?;
            return Ok(());
        }
        writer.write_all(format!("{size:x}\r\n").as_bytes()).await?;
        copy_to_tunnel(reader, writer, size).await?;
        let mut crlf = [0; 2];
        reader.read_exact(&mut crlf).await?;
        if crlf != *b"\r\n" {
            return Err(io::Error::other("invalid chunk terminator"));
        }
        writer.write_all(b"\r\n").await?;
    }
}

async fn line_read(reader: &mut (impl AsyncRead + Unpin)) -> io::Result<String> {
    let mut bytes = Vec::new();
    while bytes.len() < MAX_HEAD_BYTES {
        let mut byte = [0];
        reader.read_exact(&mut byte).await?;
        bytes.push(byte[0]);
        if bytes.ends_with(b"\r\n") {
            return String::from_utf8(bytes).map_err(io::Error::other);
        }
    }
    Err(io::Error::other("proxy body framing line too large"))
}
