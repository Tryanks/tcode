//! Services requested by Rust and fulfilled by the connected browser.
//! A browser or file reference is weak. A dropped future cannot prevent
//! a late response from releasing the objects the browser created for it.
use super::{App, Bytes, Modifiers, Point, WINDOW, invalid, modifiers};
use futures_channel::oneshot;
use std::{
    collections::HashMap,
    io,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

mod channel;
mod files;
mod response;
mod transfer;

pub use files::{BrowserFile, FileDrop, FileKind, PickOptions};
pub(super) use response::Response;
use response::{Answer, Partial, Service};
pub use transfer::{FileReader, FileWriter};

const MAX_PENDING: usize = 64;
const MAX_UNITS: usize = 4 * 1024 * 1024;
const CHUNK: usize = 60 * 1024;

fn disconnected() -> io::Error {
    io::ErrorKind::NotConnected.into()
}

fn bad_input() -> io::Error {
    io::ErrorKind::InvalidInput.into()
}

struct Pending {
    service: Service,
    sender: oneshot::Sender<io::Result<Answer>>,
    text: Partial,
}

#[derive(Default)]
struct Queue {
    closed: bool,
    next: i32,
    units: usize,
    out: Vec<Bytes>,
    channel: Option<crate::Addr<Vec<u8>>>,
    posted: usize,
    pending: HashMap<i32, Pending>,
}

pub(super) struct Services {
    queue: Mutex<Queue>,
    wake: Arc<dyn Fn() + Send + Sync>,
    features: AtomicU32,
    drop_enabled: AtomicBool,
}

impl Services {
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Arc<Self> {
        Arc::new(Self {
            queue: Mutex::default(),
            wake,
            features: AtomicU32::new(0),
            drop_enabled: AtomicBool::new(false),
        })
    }

    pub fn address(self: &Arc<Self>) -> Browser {
        Browser(Arc::downgrade(self))
    }

    pub fn set_features(&self, bits: u32) {
        self.features.store(bits, Ordering::Relaxed);
    }

    pub fn drain(&self, messages: &mut Vec<Bytes>) {
        let mut queue = self.queue.lock().unwrap();
        messages.append(&mut queue.out);
        queue.posted = 0;
    }

    pub fn close(&self) {
        let pending = {
            let mut q = self.queue.lock().unwrap();
            q.closed = true;
            q.channel = None;
            q.out.clear();
            std::mem::take(&mut q.pending)
        };
        // Dropping a sender can wake a task on an application executor.
        drop(pending);
    }

    fn notify(&self, message: Bytes) {
        {
            let mut q = self.queue.lock().unwrap();
            if q.closed {
                return;
            }
            q.out.push(message);
        }
        (self.wake)();
    }

    fn start(
        &self,
        mut msg: Bytes,
        service: Service,
    ) -> io::Result<oneshot::Receiver<io::Result<Answer>>> {
        let (sender, receiver) = oneshot::channel();
        {
            let mut q = self.queue.lock().unwrap();
            if q.closed {
                return Err(disconnected());
            }
            if q.pending.len() >= MAX_PENDING {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let id = loop {
                q.next = q.next.checked_add(1).unwrap_or(1);
                if !q.pending.contains_key(&q.next) {
                    break q.next;
                }
            };
            msg.0[1..5].copy_from_slice(&id.to_le_bytes());
            q.pending.insert(
                id,
                Pending {
                    service,
                    sender,
                    text: Partial::default(),
                },
            );
            q.out.push(msg);
        }
        (self.wake)();
        Ok(receiver)
    }

    pub fn answer(self: &Arc<Self>, response: Response) -> io::Result<()> {
        let (pending, value) = {
            let mut q = self.queue.lock().unwrap();
            let id = response.id();
            let Queue { pending, units, .. } = &mut *q;
            let entry = pending.get_mut(&id).ok_or_else(invalid)?;
            let Some(value) = entry.text.join(response, units)? else {
                return Ok(());
            };
            (pending.remove(&id).unwrap(), value)
        };
        let result = value.decode(self.address(), pending.service)?;
        // The receiver may already be gone. Drop any returned leases
        // outside the queue lock, even for an abandoned directory listing.
        let _ = pending.sender.send(result);
        Ok(())
    }
}

/// A thread-safe weak address for one page. Obtain it from
/// [super::Server::start_with] or [super::Session::accept_with].
/// Calls work in a scope task or on the application's executor.
#[derive(Clone)]
pub struct Browser(Weak<Services>);

/// Native File System Access pickers available on the page. The fallback
/// open picker and downloads also work without these APIs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PickerFeatures {
    pub open: bool,
    pub save: bool,
    pub directory: bool,
}

impl Browser {
    fn services(&self) -> io::Result<Arc<Services>> {
        self.0.upgrade().ok_or_else(disconnected)
    }

    async fn ask(&self, message: Bytes, service: Service) -> io::Result<Answer> {
        let response = self.services()?.start(message, service)?;
        response.await.map_err(|_| disconnected())?
    }

    /// Initially empty until the page reports its capabilities.
    pub fn pickers(&self) -> PickerFeatures {
        let bits = self
            .0
            .upgrade()
            .map_or(0, |s| s.features.load(Ordering::Relaxed));
        PickerFeatures {
            open: bits & 1 != 0,
            save: bits & 2 != 0,
            directory: bits & 4 != 0,
        }
    }

    /// Ask the browser to open a web link during a user gesture.
    /// The browser can decline, for example if activation has expired.
    pub async fn open_url(&self, url: &str) -> io::Result<bool> {
        if url.len() > 65_536
            || url.chars().any(|c| c.is_whitespace() || c.is_control())
            || !url.split_once("://").is_some_and(|(scheme, rest)| {
                (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
                    && !rest.is_empty()
            })
        {
            return Err(bad_input());
        }
        let mut msg = Bytes::message(42, 0);
        msg.text(url);
        let Answer::Opened(ok) = self.ask(msg, Service::Uri).await? else {
            return Err(invalid());
        };
        Ok(ok)
    }
}

struct Lease {
    page: Browser,
    id: i32,
    writer: bool,
}
impl Lease {
    fn request(&self, tag: u8) -> Bytes {
        let mut m = Bytes::message(tag, 0);
        m.int(self.id);
        m
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if self.id == 0 {
            return;
        }
        if let Ok(s) = self.page.services() {
            let msg = if self.writer {
                let mut abort = self.request(50);
                abort.byte(1);
                abort
            } else {
                Bytes::message(47, self.id)
            };
            s.notify(msg);
        }
    }
}

#[cfg(test)]
mod tests;
