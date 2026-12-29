use super::*;

pub(super) struct Network {
    pub(super) endpoint: Endpoint,
    pub(super) outbound: Mutex<HashMap<String, Connection>>,
    pub(super) tasks: Tasks,
    pub(super) loaders: Vec<ManifestLoader>,
    pub(super) relays: RelayMap,
    manifests: tokio::sync::Mutex<Vec<Option<Arc<Manifest>>>>,
    lookup_checks: Arc<live::LookupChecks>,
    status_changed: Arc<tokio::sync::Notify>,
}

pub(super) struct Running {
    pub(super) network: Arc<Network>,
    router: Router,
    advertisement: Option<lan::Advertisement>,
}

pub(super) struct Exchange {
    _held: tokio::sync::OwnedRwLockReadGuard<()>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartFailure {
    pub kind: io::ErrorKind,
    pub message: String,
}

fn bind_error(error: impl std::error::Error + Send + Sync + 'static) -> io::Error {
    let kind = std::iter::successors(
        Some(&error as &(dyn std::error::Error + 'static)),
        |error| error.source(),
    )
    .find_map(|error| error.downcast_ref::<io::Error>())
    .map_or(io::ErrorKind::Other, io::Error::kind);
    io::Error::new(kind, error)
}

fn bound_port(endpoint: &Endpoint) -> Option<u16> {
    let bound = endpoint.bound_sockets();
    let v4 = bound.iter().find(|addr| addr.is_ipv4());
    let v6 = bound.iter().find(|addr| addr.is_ipv6());
    v4.or(v6).map(|addr| addr.port())
}

fn advertise(endpoint: &Endpoint, host_name: &str) -> Option<lan::Advertisement> {
    let port = bound_port(endpoint)?;
    let ipv6 = endpoint
        .bound_sockets()
        .iter()
        .any(|addr| addr.is_ipv6() && addr.port() == port);
    match lan::Advertisement::start(&endpoint.id(), host_name, port, ipv6, endpoint.watch_addr()) {
        Ok(advertisement) => Some(advertisement),
        Err(error) => {
            log::warn!("not advertising this machine on the LAN: {error}");
            None
        }
    }
}

pub(super) fn invite_traverse(sources: &[ManifestSource]) -> Vec<String> {
    match sources {
        [] => vec![TRAVERSE_OFF.to_owned()],
        [ManifestSource::Official] => Vec::new(),
        sources => sources.iter().map(source_name).collect(),
    }
}

fn source_name(source: &ManifestSource) -> String {
    match source {
        ManifestSource::Official => TRAVERSE_OFFICIAL.to_owned(),
        ManifestSource::Custom(base) => base.to_string(),
    }
}

fn union_relays(manifests: &[Option<Arc<Manifest>>]) -> RelayMap {
    let union = RelayMap::empty();
    for map in manifests
        .iter()
        .flatten()
        .map(|manifest| manifest.relay_map())
    {
        for config in map.relays::<Vec<Arc<_>>>() {
            if !union.contains(&config.url) {
                union.insert(config.url.clone(), config);
            }
        }
    }
    union
}

pub const STATUS_COALESCE: Duration = Duration::from_secs(1);

async fn watch_status(shared: std::sync::Weak<Shared>, network: std::sync::Weak<Network>) {
    let Some((mut report, mut home, changed)) = network.upgrade().map(|network| {
        (
            network.endpoint.net_report(),
            network.endpoint.home_relay_status(),
            network.status_changed.clone(),
        )
    }) else {
        return;
    };
    let mut last = None;
    loop {
        tokio::select! {
            updated = report.updated() => if updated.is_err() { return },
            updated = home.updated() => if updated.is_err() { return },
            () = changed.notified() => {}
        }
        tokio::time::sleep(STATUS_COALESCE).await;
        let (Some(shared), Some(network)) = (shared.upgrade(), network.upgrade()) else {
            return;
        };
        let status = network.traverse_status();
        if last.as_ref() != Some(&status) {
            shared.status_listeners.send(&status);
            last = Some(status);
        }
    }
}

async fn watch_addr(
    shared: std::sync::Weak<Shared>,
    mut addr: impl iroh::Watcher<Value = iroh::EndpointAddr>,
) {
    while addr.updated().await.is_ok() {
        let Some(shared) = shared.upgrade() else {
            return;
        };
        shared.hosting_changed.notify_one();
        if shared.state.lock().unwrap().issues_for_a_group() {
            shared.group_wake.notify_one();
        }
    }
}

pub(super) async fn settle_loop(
    shared: std::sync::Weak<Shared>,
    wake: Arc<tokio::sync::Notify>,
) {
    loop {
        wake.notified().await;
        let Some(shared) = shared.upgrade() else {
            return;
        };
        if let Err(error) = shared.settle().await {
            log::warn!("could not start the machine endpoint: {error}");
        }
    }
}

impl Network {
    async fn start(
        shared: &Arc<Shared>,
        traverse: &[ManifestSource],
    ) -> io::Result<Running> {
        let secret_key = shared.state.lock().unwrap().identity.secret_key().clone();
        let loaders: Vec<ManifestLoader> = traverse
            .iter()
            .map(|source| ManifestLoader::new(source.clone(), &shared.data_dir))
            .collect();
        let startups: Vec<_> = loaders
            .iter()
            .map(|loader| {
                let loader = loader.clone();
                tokio::spawn(async move { loader.startup().await })
            })
            .collect();
        let mut manifests = Vec::with_capacity(startups.len());
        for (startup, loader) in startups.into_iter().zip(&loaders) {
            manifests.push(match startup.await.map_err(io::Error::other)? {
                Ok(manifest) => Some(manifest),
                Err(error) => {
                    log::warn!(
                        "starting without the Traverse manifest from {}: {error}; retrying in the background",
                        loader.source().url()
                    );
                    None
                }
            });
        }
        let relays = union_relays(&manifests);
        let relay_mode = if loaders.is_empty() {
            RelayMode::Disabled
        } else {
            RelayMode::Custom(relays.clone())
        };
        let build = |ipv6: bool| -> io::Result<iroh::endpoint::Builder> {
            let mut builder = Endpoint::builder(presets::Minimal).relay_mode(relay_mode.clone());
            builder = builder
                .secret_key(secret_key.clone())
                .transport_config(wire::transport_config());
            if let Some(port) = shared.bind_port {
                let v4 = std::net::SocketAddr::from((std::net::Ipv4Addr::UNSPECIFIED, port));
                let v6 = std::net::SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, port));
                builder = builder
                    .clear_ip_transports()
                    .bind_addr(v4)
                    .map_err(io::Error::other)?;
                if ipv6 {
                    builder = builder.bind_addr(v6).map_err(io::Error::other)?;
                }
            }
            Ok(builder)
        };
        let endpoint = match build(true)?.bind().await {
            Ok(endpoint) => endpoint,
            Err(error) if shared.bind_port.is_some() => {
                log::debug!("dual-stack bind failed, trying IPv4 only: {error}");
                build(false)?.bind().await.map_err(bind_error)?
            }
            Err(error) => return Err(bind_error(error)),
        };
        let status_changed = Arc::new(tokio::sync::Notify::new());
        let lookup_checks = Arc::new(live::LookupChecks::new(status_changed.clone()));
        live::install_lookups(
            &endpoint,
            manifests.iter().flatten().map(AsRef::as_ref),
            Some(&lookup_checks),
            None,
        );
        let network = Arc::new(Self {
            endpoint: endpoint.clone(),
            outbound: Mutex::new(HashMap::new()),
            tasks: Tasks::new(),
            loaders,
            relays,
            manifests: tokio::sync::Mutex::new(manifests),
            lookup_checks,
            status_changed,
        });
        for (index, loader) in network.loaders.iter().enumerate() {
            let weak = Arc::downgrade(&network);
            network.tasks.spawn(loader.refresh_loop(move |manifest| {
                let network = weak.upgrade();
                async move {
                    let Some(network) = network else {
                        return;
                    };
                    if let Some(manifest) = manifest {
                        network.apply_manifest(index, manifest).await;
                    }
                    network.status_changed.notify_one();
                }
            }));
        }
        network.tasks.spawn(watch_status(
            Arc::downgrade(shared),
            Arc::downgrade(&network),
        ));
        network
            .tasks
            .spawn(watch_addr(Arc::downgrade(shared), endpoint.watch_addr()));
        let served = Served {
            shared: shared.clone(),
            network: network.clone(),
        };
        let router = Router::builder(endpoint)
            .accept(wire::ALPN_PAIR, PairHandler(served.clone()))
            .accept(wire::ALPN_MAIN, MainHandler(served.clone()))
            .accept(ALPN_GROUP, GroupHandler(served))
            .spawn();
        Ok(Running {
            network,
            router,
            advertisement: None,
        })
    }

    async fn apply_manifest(&self, index: usize, manifest: Arc<Manifest>) {
        log::info!("applying a Traverse manifest");
        let mut manifests = self.manifests.lock().await;
        manifests[index] = Some(manifest);
        live::sync_relays(&self.endpoint, &self.relays, &union_relays(&manifests)).await;
        live::install_lookups(
            &self.endpoint,
            manifests.iter().flatten().map(AsRef::as_ref),
            Some(&self.lookup_checks),
            None,
        );
    }

    pub(super) fn traverse_status(&self) -> Vec<TraverseSourceStatus> {
        let report = self.endpoint.net_report().get();
        let latency = |url: &iroh::RelayUrl| {
            report.as_ref().and_then(|report| {
                report
                    .relay_latency
                    .iter()
                    .filter(|(_, relay, _)| *relay == url)
                    .map(|(_, _, latency)| latency)
                    .min()
            })
        };
        let home = self.endpoint.home_relay_status().get();
        self.loaders
            .iter()
            .map(|loader| {
                let (manifest, status) = loader.status();
                let relays = manifest
                    .iter()
                    .flat_map(|manifest| &manifest.relays)
                    .map(|relay| {
                        let url = iroh::RelayUrl::from(relay.url.clone());
                        let home = home.iter().find(|status| status.url() == &url);
                        TraverseRelayStatus {
                            url: relay.url.to_string(),
                            region: relay.region.clone(),
                            latency_ms: latency(&url)
                                .map(|latency| latency.as_millis().min(u32::MAX.into()) as u32),
                            home: home.is_some(),
                            error: home
                                .filter(|status| !status.is_connected())
                                .and_then(|status| status.last_error())
                                .map(ToString::to_string),
                        }
                    })
                    .collect();
                let lookups = manifest
                    .iter()
                    .flat_map(|manifest| manifest.pkarr_urls())
                    .map(|url| self.lookup_checks.status(url))
                    .collect();
                TraverseSourceStatus {
                    source: source_name(loader.source()),
                    manifest: status,
                    relays,
                    lookups,
                }
            })
            .collect()
    }
}

impl Shared {
    pub(super) fn network(&self) -> Option<Arc<Network>> {
        let running = self.running.lock().unwrap();
        running.as_ref().map(|running| running.network.clone())
    }

    pub(super) fn snapshot(&self) -> EndpointAddrSnapshot {
        let network = self.network();
        let endpoint = network.as_ref().map(|network| &network.endpoint);
        EndpointAddrSnapshot {
            id: self.id.clone(),
            relay: endpoint.and_then(|endpoint| {
                endpoint.addr().relay_urls().next().map(ToString::to_string)
            }),
            port: endpoint
                .and_then(bound_port)
                .or(self.bind_port)
                .unwrap_or_default(),
        }
    }

    pub(super) fn exchange(&self) -> Option<Exchange> {
        let _held = self.exchanges.clone().try_read_owned().ok()?;
        Some(Exchange { _held })
    }

    async fn start(self: &Arc<Self>) -> io::Result<()> {
        if self.closed.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "this machine is shutting down",
            ));
        }
        if self.network().is_none() {
            let traverse = self.traverse.lock().unwrap().clone();
            let started = Network::start(self, &traverse).await;
            *self.start_failure.lock().unwrap() =
                started.as_ref().err().map(|error| StartFailure {
                    kind: error.kind(),
                    message: error.to_string(),
                });
            let running = started?;
            if let Some(link) = self.mux.machine_link() {
                running.network.tasks.spawn(machines::serve_link(
                    Arc::downgrade(self),
                    Arc::downgrade(&running.network),
                    link.serve(),
                ));
            }
            running.network.tasks.spawn(groups::group_sync_loop(
                Arc::downgrade(self),
                Arc::downgrade(&running.network),
                self.group_wake.clone(),
            ));
            *self.running.lock().unwrap() = Some(running);
            self.group_wake.notify_one();
            self.hosting_changed.notify_one();
        }
        Ok(())
    }

    async fn advertise(&self) {
        let wanted = self.state.lock().unwrap().expects_visitors();
        let network = {
            let running = self.running.lock().unwrap();
            let Some(running) = &*running else {
                return;
            };
            if wanted == running.advertisement.is_some() {
                return;
            }
            running.network.clone()
        };
        let next = wanted
            .then(|| {
                let name = self.host_name();
                advertise(&network.endpoint, &name)
            })
            .flatten();
        let previous = self
            .running
            .lock()
            .unwrap()
            .as_mut()
            .and_then(|running| std::mem::replace(&mut running.advertisement, next));
        withdraw(previous).await;
    }

    async fn stop(&self) {
        let Some(running) = self.running.lock().unwrap().take() else {
            return;
        };
        withdraw(running.advertisement).await;
        let _ = running.router.shutdown().await;
        running.network.tasks.end().await;
        self.hosting_changed.notify_one();
    }

    fn needed(&self) -> bool {
        !self.closed.load(Ordering::Acquire) && self.state.lock().unwrap().needs_endpoint()
    }

    pub(super) async fn settle(self: &Arc<Self>) -> io::Result<()> {
        let _turn = self.lifecycle.lock().await;
        if !self.needed() {
            let _idle = self.exchanges.write().await;
            if !self.needed() {
                self.stop().await;
                *self.start_failure.lock().unwrap() = None;
                return Ok(());
            }
        }
        self.start().await?;
        self.advertise().await;
        Ok(())
    }

    pub(super) fn begin(self: &Arc<Self>) -> io::Result<(Arc<Network>, Exchange)> {
        run_blocking(async {
            let _turn = self.lifecycle.lock().await;
            self.start().await?;
            let exchange = Exchange {
                _held: self.exchanges.clone().read_owned().await,
            };
            let network = self
                .network()
                .ok_or_else(|| io::Error::other("the machine endpoint stopped"))?;
            Ok((network, exchange))
        })
    }

    pub(super) async fn reconfigure(
        self: &Arc<Self>,
        host_name: String,
        traverse: Vec<ManifestSource>,
    ) -> io::Result<()> {
        {
            let _turn = self.lifecycle.lock().await;
            self.stop().await;
            *self.traverse.lock().unwrap() = traverse;
            let mut state = self.state.lock().unwrap();
            self.change(&mut state, |identity| {
                identity.host_name = host_name;
                Ok(())
            })?;
        }
        self.settle().await
    }

    pub(super) async fn close(&self) {
        self.closed.store(true, Ordering::Release);
        let _turn = self.lifecycle.lock().await;
        self.stop().await;
        self.tasks.end().await;
    }

    pub(super) fn abandon(&self) {
        self.closed.store(true, Ordering::Release);
        self.running.lock().unwrap().take();
    }
}

async fn withdraw(advertisement: Option<lan::Advertisement>) {
    if let Some(advertisement) = advertisement {
        let _ = tokio::task::spawn_blocking(move || drop(advertisement)).await;
    }
}
