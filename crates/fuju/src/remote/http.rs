use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tungstenite::handshake::{
    machine::TryParse,
    server::{Request, create_response, write_response},
};

use super::{Ui, client};

const HEADER_LIMIT: usize = 16 * 1024;
const MAX_CONNECTIONS: usize = 32;

#[derive(Default)]
struct Sessions {
    sockets: HashMap<u64, TcpStream>,
    stopping: bool,
}

struct Registration(Arc<Mutex<Sessions>>, u64);

impl Drop for Registration {
    fn drop(&mut self) {
        self.0.lock().unwrap().sockets.remove(&self.1);
    }
}

pub struct Server {
    address: SocketAddr,
    url: String,
    sessions: Arc<Mutex<Sessions>>,
    listener: Option<JoinHandle<()>>,
}

#[derive(Clone, Default)]
pub struct PageAssets {
    script: Option<Arc<str>>,
    fonts: Vec<crate::Typeface>,
}

impl PageAssets {
    pub fn font(mut self, face: crate::Typeface) -> Self {
        self.fonts.push(face);
        self
    }

    pub fn script(mut self, javascript: impl Into<Arc<str>>) -> Self {
        self.script = Some(javascript.into());
        self
    }
}

impl Server {
    pub fn start(
        addr: impl ToSocketAddrs,
        title: impl Into<String>,
        build: impl Fn(&mut Ui) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        Self::start_with(addr, title, move |ui, _| build(ui))
    }

    pub fn start_with(
        addr: impl ToSocketAddrs,
        title: impl Into<String>,
        build: impl Fn(&mut Ui, super::Browser) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        Self::with_assets(addr, title, PageAssets::default(), build)
    }

    pub fn with_assets(
        addr: impl ToSocketAddrs,
        title: impl Into<String>,
        assets: PageAssets,
        build: impl Fn(&mut Ui, super::Browser) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let socket = TcpListener::bind(addr)?;
        let address = socket.local_addr()?;
        if address.ip().is_unspecified() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "bind an explicit browser-facing IP",
            ));
        }
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
        let token = u128::from_le_bytes(bytes);
        let site = Arc::new(Site::new(
            address,
            title.into(),
            format!("{token:032x}"),
            assets,
        ));
        let url = format!("{}/?t={}", site.origin, site.token);
        let sessions = Arc::new(Mutex::new(Sessions::default()));
        let registry = Arc::clone(&sessions);
        let build = Arc::new(build);
        let listener = thread::Builder::new()
            .name("fuju-http".into())
            .spawn(move || {
                for (id, stream) in socket.incoming().enumerate() {
                    let mut guard = registry.lock().unwrap();
                    if guard.stopping {
                        break;
                    }
                    let Ok(stream) = stream else { break };
                    if guard.sockets.len() >= MAX_CONNECTIONS {
                        continue;
                    }
                    let Ok(copy) = stream.try_clone() else {
                        continue;
                    };
                    guard.sockets.insert(id as u64, copy);
                    drop(guard);
                    let registration = Registration(registry.clone(), id as u64);
                    let build = build.clone();
                    let site = site.clone();
                    let _ = thread::Builder::new()
                        .name("fuju-page".into())
                        .spawn(move || {
                            let _registration = registration;
                            if let Ok(Some(tail)) = site.serve(&stream) {
                                let _ = super::serve_page(
                                    stream,
                                    tail,
                                    &site.title,
                                    &site.fonts,
                                    &*build,
                                );
                            }
                        });
                }
            })?;
        Ok(Self {
            address,
            url,
            sessions,
            listener: Some(listener),
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.address
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let mut guard = self.sessions.lock().unwrap();
        guard.stopping = true;
        for socket in guard.sockets.values() {
            let _ = socket.shutdown(Shutdown::Both);
        }
        drop(guard);
        if TcpStream::connect_timeout(&self.address, Duration::from_secs(1)).is_ok()
            && let Some(listener) = self.listener.take()
        {
            let _ = listener.join();
        }
    }
}

struct Site {
    script: Option<Arc<str>>,
    fonts: Vec<(crate::Typeface, String)>,
    title: String,
    host: String,
    origin: String,
    token: String,
    html: String,
}

impl Site {
    fn new(address: SocketAddr, title: String, token: String, assets: PageAssets) -> Self {
        let host = address.to_string();
        let host = if address.port() == 80 {
            host.trim_end_matches(":80").to_owned()
        } else {
            host
        };
        let origin = format!("http://{host}");
        let html = if assets.script.is_some() {
            client::html_with_script(&title, &token)
        } else {
            client::html(&title, &token)
        }
        .expect("generated hexadecimal token");
        let fonts = assets
            .fonts
            .into_iter()
            .enumerate()
            .map(|(i, f)| (f, format!("font/{i}?t={token}")))
            .collect();
        Self {
            script: assets.script,
            fonts,
            title,
            host,
            origin,
            token,
            html,
        }
    }

    fn serve(&self, mut stream: &TcpStream) -> io::Result<Option<Vec<u8>>> {
        stream.set_read_timeout(Some(Duration::from_secs(8)))?;
        stream.set_write_timeout(Some(Duration::from_secs(8)))?;
        stream.set_nodelay(true)?;
        let mut bytes = [0; HEADER_LIMIT];
        let mut len = 0;
        let (head, req) = loop {
            let n = stream.read(&mut bytes[len..])?;
            if n == 0 {
                return Ok(None);
            }
            len += n;
            if let Some(parsed) = Request::try_parse(&bytes[..len]).map_err(io::Error::other)? {
                break parsed;
            }
        };
        let path = req.uri().path();
        let host = req.headers().get("Host").and_then(|v| v.to_str().ok());
        let origin = req.headers().get("Origin").and_then(|v| v.to_str().ok());
        let token = req.uri().query().and_then(|q| q.strip_prefix("t="));
        if host != Some(&self.host)
            || token != Some(&self.token)
            || (path == "/socket" && origin != Some(&self.origin))
        {
            stream.write_all(
                b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            )?;
            return Ok(None);
        }
        let font = path
            .strip_prefix("/font/")
            .and_then(|index| index.parse::<usize>().ok())
            .and_then(|index| self.fonts.get(index));
        let (ty, data) = match path {
            "/" => ("text/html; charset=utf-8", self.html.as_bytes()),
            "/fuju_domweb.core.js" => ("text/javascript; charset=utf-8", client::CORE.as_bytes()),
            "/fuju_remote.js" => ("text/javascript; charset=utf-8", client::REMOTE.as_bytes()),
            "/application.js" if self.script.is_some() => (
                "text/javascript; charset=utf-8",
                self.script.as_deref().unwrap().as_bytes(),
            ),
            _ if font.is_some() => {
                let bytes = font.unwrap().0.bytes();
                (
                    if bytes.starts_with(b"OTTO") {
                        "font/otf"
                    } else {
                        "font/ttf"
                    },
                    bytes,
                )
            }
            "/socket" => {
                let response = create_response(&req).map_err(io::Error::other)?;
                write_response(stream, &response).map_err(io::Error::other)?;
                return Ok(Some(bytes[head..len].to_vec()));
            }
            _ => {
                stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                )?;
                return Ok(None);
            }
        };
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: {ty}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nConnection: close\r\n\r\n",
            data.len()
        )?;
        stream.write_all(data)?;
        Ok(None)
    }
}
