use std::{
    collections::{BTreeSet, HashMap},
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};

use futures_lite::{Stream, stream::Boxed};
use iroh::{
    EndpointAddr, EndpointId, Watcher,
    address_lookup::{AddressLookup, EndpointInfo, Error, Item},
};
use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent, ServiceInfo, TxtProperties};

use crate::runtime::runtime;

pub const SERVICE_TYPE: &str = "_tcode._udp.local.";
pub const DEFAULT_PORT: u16 = 47_420;
pub(crate) const MAX_NAME_BYTES: usize = 64;
const TXT_VERSION: &str = "1";
pub const BROWSE_TIME: Duration = Duration::from_millis(2_500);
fn usable_address(address: IpAddr) -> bool {
    !address.is_loopback()
        && !address.is_unspecified()
        && !address.is_multicast()
        && match address {
            IpAddr::V4(ip) => !ip.is_link_local() && !ip.is_broadcast(),
            IpAddr::V6(ip) => !ip.is_unicast_link_local(),
        }
}

pub(crate) async fn address_change(
    addresses: &mut impl Watcher<Value = EndpointAddr>,
    known: &mut BTreeSet<SocketAddr>,
) -> Option<()> {
    loop {
        let current: BTreeSet<SocketAddr> = addresses
            .updated()
            .await
            .ok()?
            .ip_addrs()
            .copied()
            .collect();
        if current != *known {
            *known = current;
            return Some(());
        }
    }
}

fn instance_label(id: &EndpointId) -> String {
    id.to_string()[..32].to_owned()
}

fn advertised_name(name: &str) -> String {
    let mut name: String = name.trim().chars().filter(|c| !c.is_control()).collect();
    while name.len() > MAX_NAME_BYTES {
        name.pop();
    }
    name
}

fn txt_records(id: &EndpointId, name: &str) -> [(&'static str, String); 3] {
    [
        ("v", TXT_VERSION.into()),
        ("id", id.to_string()),
        ("name", advertised_name(name)),
    ]
}

fn advertised_id(txt: &TxtProperties) -> Option<EndpointId> {
    if txt.get_property_val_str("v") != Some(TXT_VERSION) {
        return None;
    }
    txt.get_property_val_str("id")?.parse().ok()
}

pub(crate) struct Advertisement {
    daemon: ServiceDaemon,
    fullname: String,
    recheck: tokio::task::AbortHandle,
}

impl Advertisement {
    pub(crate) fn start(
        id: &EndpointId,
        name: &str,
        port: u16,
        ipv6: bool,
        mut addresses: impl Watcher<Value = EndpointAddr> + Send + 'static,
    ) -> Result<Self, mdns_sd::Error> {
        let label = instance_label(id);
        let info = ServiceInfo::new(
            SERVICE_TYPE,
            &label,
            &format!("{label}.local."),
            (),
            port,
            &txt_records(id, name)[..],
        )?
        .enable_addr_auto();
        let fullname = info.get_fullname().to_owned();
        let daemon = ServiceDaemon::new()?;
        let configure = || -> Result<(), mdns_sd::Error> {
            daemon.disable_interface(IfKind::LoopbackV4)?;
            daemon.disable_interface(IfKind::LoopbackV6)?;
            if !ipv6 {
                daemon.disable_interface(IfKind::IPv6)?;
            }
            daemon.set_ip_check_interval(0)?;
            daemon.register(info)
        };
        if let Err(error) = configure() {
            let _ = daemon.shutdown();
            return Err(error);
        }
        let checked = daemon.clone();
        let recheck = runtime()
            .spawn(async move {
                let mut known = addresses.get().ip_addrs().copied().collect();
                while address_change(&mut addresses, &mut known).await.is_some() {
                    if checked.set_ip_check_interval(1).is_err() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(1_500)).await;
                    if checked.set_ip_check_interval(0).is_err() {
                        return;
                    }
                }
            })
            .abort_handle();
        Ok(Self {
            daemon,
            fullname,
            recheck,
        })
    }
}

impl Drop for Advertisement {
    fn drop(&mut self) {
        self.recheck.abort();
        if let Ok(done) = self.daemon.unregister(&self.fullname) {
            let _ = done.recv_timeout(Duration::from_secs(1));
        }
        let _ = self.daemon.shutdown();
    }
}

#[derive(Clone)]
pub enum Browse {
    DnsSd,
    System(Arc<SystemBrowser>),
    Off,
}

#[derive(Clone)]
pub struct LanOptions {
    pub browse: Browse,
    pub multicast_lock: Option<Arc<dyn Fn(bool) + Send + Sync>>,
}

impl Default for LanOptions {
    fn default() -> Self {
        Self {
            browse: Browse::DnsSd,
            multicast_lock: None,
        }
    }
}

impl std::fmt::Debug for LanOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let browse = match self.browse {
            Browse::DnsSd => "dns-sd",
            Browse::System(_) => "system",
            Browse::Off => "off",
        };
        f.debug_struct("LanOptions")
            .field("browse", &browse)
            .finish_non_exhaustive()
    }
}

pub struct SystemBrowser {
    start: Box<dyn Fn(u64) + Send + Sync>,
    stop: Box<dyn Fn(u64) + Send + Sync>,
    pending: Mutex<HashMap<u64, async_channel::Sender<Found>>>,
    next: AtomicU64,
}

type Found = (EndpointId, Vec<SocketAddr>);

impl SystemBrowser {
    pub fn new(
        start: impl Fn(u64) + Send + Sync + 'static,
        stop: impl Fn(u64) + Send + Sync + 'static,
    ) -> Self {
        Self {
            start: Box::new(start),
            stop: Box::new(stop),
            pending: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
        }
    }

    pub fn found(&self, request: u64, id: &str, addrs: impl IntoIterator<Item = SocketAddr>) {
        let Ok(id) = id.parse::<EndpointId>() else {
            return;
        };
        let addrs: Vec<_> = addrs
            .into_iter()
            .filter(|addr| usable_address(addr.ip()))
            .collect();
        let sender = self.pending.lock().unwrap().get(&request).cloned();
        if let Some(sender) = sender
            && !addrs.is_empty()
        {
            let _ = sender.try_send((id, addrs));
        }
    }

    fn begin(self: &Arc<Self>) -> (BrowseRequest, async_channel::Receiver<Found>) {
        let request = self.next.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = async_channel::bounded(64);
        self.pending.lock().unwrap().insert(request, sender);
        (self.start)(request);
        (
            BrowseRequest {
                browser: self.clone(),
                request,
            },
            receiver,
        )
    }

    fn end(&self, request: u64) {
        self.pending.lock().unwrap().remove(&request);
        (self.stop)(request);
    }
}

struct BrowseRequest {
    browser: Arc<SystemBrowser>,
    request: u64,
}

impl Drop for BrowseRequest {
    fn drop(&mut self) {
        self.browser.end(self.request);
    }
}

#[derive(Clone)]
pub struct LanLookup {
    inner: Arc<Inner>,
}

type SavedAddrs = dyn Fn(EndpointId) -> Vec<SocketAddr> + Send + Sync;

struct Inner {
    saved: Box<SavedAddrs>,
    options: LanOptions,
    active: Mutex<HashMap<EndpointId, Vec<tokio::task::AbortHandle>>>,
}

impl std::fmt::Debug for LanLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LanLookup")
            .field("options", &self.inner.options)
            .finish()
    }
}

impl LanLookup {
    pub fn new(
        saved: impl Fn(EndpointId) -> Vec<SocketAddr> + Send + Sync + 'static,
        options: LanOptions,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                saved: Box::new(saved),
                options,
                active: Mutex::new(HashMap::new()),
            }),
        }
    }

    pub fn connected(&self, id: EndpointId) {
        if let Some(resolves) = self.inner.active.lock().unwrap().remove(&id) {
            for resolve in resolves {
                resolve.abort();
            }
        }
    }
}

impl AddressLookup for LanLookup {
    fn resolve(&self, id: EndpointId) -> Option<Boxed<Result<Item, Error>>> {
        let (sender, receiver) = async_channel::bounded(16);
        let resolve = tokio::spawn(self.inner.clone().run(id, sender)).abort_handle();
        self.inner
            .active
            .lock()
            .unwrap()
            .entry(id)
            .or_default()
            .push(resolve.clone());
        Some(Box::pin(Resolving {
            receiver: Box::pin(receiver),
            _stop: Stop {
                resolve,
                inner: self.inner.clone(),
                id,
            },
        }))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Arrivals(tokio::sync::broadcast::Sender<EndpointAddr>);

impl Arrivals {
    pub(crate) fn new() -> Self {
        Self(tokio::sync::broadcast::Sender::new(64))
    }

    pub(crate) fn subscribe(&self) -> tokio::sync::broadcast::Receiver<EndpointAddr> {
        self.0.subscribe()
    }

    pub(crate) fn announcing<L: AddressLookup>(&self, lookup: L) -> Announcing<L> {
        Announcing {
            lookup,
            arrivals: self.clone(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Announcing<L> {
    lookup: L,
    arrivals: Arrivals,
}

impl<L: AddressLookup> AddressLookup for Announcing<L> {
    fn resolve(&self, id: EndpointId) -> Option<Boxed<Result<Item, Error>>> {
        let arrivals = self.arrivals.clone();
        let found = self.lookup.resolve(id)?;
        Some(Box::pin(futures_lite::StreamExt::map(found, move |item| {
            if let Ok(item) = &item {
                let _ = arrivals.0.send(item.to_endpoint_addr());
            }
            item
        })))
    }
}

struct Resolving {
    receiver: Pin<Box<async_channel::Receiver<Item>>>,
    _stop: Stop,
}

impl Stream for Resolving {
    type Item = Result<Item, Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.receiver
            .as_mut()
            .poll_next(cx)
            .map(|item| item.map(Ok))
    }
}

struct Stop {
    resolve: tokio::task::AbortHandle,
    inner: Arc<Inner>,
    id: EndpointId,
}

impl Drop for Stop {
    fn drop(&mut self) {
        self.resolve.abort();
        let mut active = self.inner.active.lock().unwrap();
        if let Some(resolves) = active.get_mut(&self.id) {
            resolves.retain(|resolve| resolve.id() != self.resolve.id());
            if resolves.is_empty() {
                active.remove(&self.id);
            }
        }
    }
}

fn item(id: EndpointId, provenance: &'static str, addrs: Vec<SocketAddr>) -> Item {
    Item::new(EndpointInfo::new(id).with_ip_addrs(addrs), provenance, None)
}

impl Inner {
    async fn run(self: Arc<Self>, id: EndpointId, sender: async_channel::Sender<Item>) {
        let saved = (self.saved)(id);
        if !saved.is_empty() && sender.send(item(id, "lan-saved", saved)).await.is_err() {
            return;
        }
        self.browse(id, &sender).await;
    }

    async fn browse(&self, id: EndpointId, sender: &async_channel::Sender<Item>) {
        if matches!(self.options.browse, Browse::Off) {
            return;
        }
        let _lock = self
            .options
            .multicast_lock
            .clone()
            .map(MulticastLock::acquire);
        match &self.options.browse {
            Browse::DnsSd => browse_dns_sd(id, sender).await,
            Browse::System(browser) => {
                let (_request, results) = browser.begin();
                browse_stream(id, sender, || async { results.recv().await.ok() }).await;
            }
            Browse::Off => {}
        }
    }
}

async fn browse_stream<Fut>(
    id: EndpointId,
    sender: &async_channel::Sender<Item>,
    mut next_batch: impl FnMut() -> Fut,
) where
    Fut: std::future::Future<Output = Option<(EndpointId, Vec<SocketAddr>)>>,
{
    let deadline = tokio::time::Instant::now() + BROWSE_TIME;
    let mut seen: Vec<SocketAddr> = Vec::new();
    loop {
        let batch = tokio::select! {
            batch = next_batch() => batch,
            _ = tokio::time::sleep_until(deadline) => None,
        };
        let Some((claimed, addrs)) = batch else {
            break;
        };
        if claimed != id {
            continue;
        }
        let fresh: Vec<_> = addrs
            .into_iter()
            .filter(|addr| !seen.contains(addr))
            .collect();
        if fresh.is_empty() {
            continue;
        }
        seen.extend(fresh.iter().copied());
        if sender.send(item(id, "lan-dns-sd", fresh)).await.is_err() {
            break;
        }
    }
}

struct MulticastLock(Arc<dyn Fn(bool) + Send + Sync>);

impl MulticastLock {
    fn acquire(lock: Arc<dyn Fn(bool) + Send + Sync>) -> Self {
        lock(true);
        Self(lock)
    }
}

impl Drop for MulticastLock {
    fn drop(&mut self) {
        (self.0)(false);
    }
}

async fn browse_dns_sd(id: EndpointId, sender: &async_channel::Sender<Item>) {
    let daemon = match ServiceDaemon::new() {
        Ok(daemon) => Browsing(daemon),
        Err(error) => {
            log::debug!("DNS-SD unavailable: {error}");
            return;
        }
    };
    let events = match daemon.0.browse(SERVICE_TYPE) {
        Ok(events) => events,
        Err(error) => {
            log::debug!("DNS-SD browse failed: {error}");
            return;
        }
    };
    browse_stream(id, sender, || async {
        while let Ok(event) = events.recv_async().await {
            let ServiceEvent::ServiceResolved(info) = event else {
                continue;
            };
            if advertised_id(info.get_properties()) != Some(id) || info.get_port() == 0 {
                continue;
            }
            let fresh: Vec<_> = info
                .get_addresses()
                .iter()
                .map(|scoped| SocketAddr::new(scoped.to_ip_addr(), info.get_port()))
                .filter(|addr| usable_address(addr.ip()))
                .collect();
            if !fresh.is_empty() {
                log::debug!("DNS-SD found {} at {fresh:?}", id.fmt_short());
                return Some((id, fresh));
            }
        }
        None
    })
    .await;
}

struct Browsing(ServiceDaemon);

impl Drop for Browsing {
    fn drop(&mut self) {
        let _ = self.0.stop_browse(SERVICE_TYPE);
        let _ = self.0.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn txt_carries_the_full_id_and_a_bounded_name_and_parses_only_its_own_version() {
        let id = iroh::SecretKey::from_bytes(&[7; 32]).public();
        let long = "é".repeat(40);
        let records = txt_records(&id, &format!("  D\x07esk {long}\n "));
        assert_eq!(records[0], ("v", "1".into()));
        assert_eq!(records[1], ("id", id.to_string()));
        let name = &records[2].1;
        assert!(name.len() <= MAX_NAME_BYTES);
        assert!(name.starts_with("Desk é"));
        assert!(instance_label(&id).len() <= 63);

        let txt = |records: &[(&str, &str)]| {
            ServiceInfo::new(SERVICE_TYPE, "x", "x.local.", (), 1, records)
                .unwrap()
                .get_properties()
                .clone()
        };
        let hex = id.to_string();
        assert_eq!(
            advertised_id(&txt(&[("v", "1"), ("id", &hex), ("name", "Desk")])),
            Some(id)
        );
        assert_eq!(advertised_id(&txt(&[("v", "2"), ("id", &hex)])), None);
        assert_eq!(advertised_id(&txt(&[("id", &hex)])), None);
        assert_eq!(advertised_id(&txt(&[("v", "1"), ("id", "not hex")])), None);
    }
}
