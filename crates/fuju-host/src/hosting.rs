use std::future::pending;
use std::io;
use std::path::PathBuf;

use async_channel::Receiver;
use smol::future::race;
use tcode_client::HostLink;
use tcode_core::settings::{Settings, TraverseInstance};
use tcode_protocol::{
    ClientPayload, CommandResponse, EventEnvelope, HostMessage, HostingAction, HostingState,
    ProtocolError, Query, QueryResponse, ServerEvent, Subscription, Topic,
};
use tcode_traverse::manifest::ManifestSource;
use tcode_traverse::native_host::default_device_name;
use tcode_traverse::{HostConfig, HostMux, TraverseHost};

pub struct Hosting {
    mux: HostMux,
    data_dir: PathBuf,
    config: Option<(String, Vec<ManifestSource>)>,
    host: Option<TraverseHost>,
    name: String,
    settings: Receiver<EventEnvelope>,
    events: Option<Receiver<HostingState>>,
    following: bool,
}

pub enum Update {
    Settings(Box<Settings>),
    State(Box<HostingState>),
}

impl Hosting {
    pub fn new(mux: HostMux, data_dir: PathBuf, control: &HostLink) -> io::Result<Self> {
        control
            .subscribe(Subscription::new(Topic::Settings))
            .map_err(|e| io::Error::other(e.message))?;
        let initial = tcode_services::settings::SettingsStore::new(data_dir.clone()).try_load()?;
        let mut this = Self {
            mux,
            data_dir,
            config: None,
            host: None,
            name: String::new(),
            settings: control.events(),
            events: None,
            following: false,
        };
        this.configure(&initial);
        Ok(this)
    }

    fn configure(&mut self, settings: &Settings) -> bool {
        let name = settings
            .remote_host_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(default_device_name);
        let renamed = self.name != name;
        self.name = name;
        let config = settings
            .remote_hosting_enabled
            .then(|| {
                let sources = settings
                    .traverse
                    .enabled()
                    .map(|source| match source {
                        TraverseInstance::Official => Ok(ManifestSource::Official),
                        TraverseInstance::Custom { url } => url::Url::parse(url.trim())
                            .ok()
                            .filter(|url| {
                                matches!(url.scheme(), "http" | "https") && url.host_str().is_some()
                            })
                            .map(ManifestSource::Custom)
                            .ok_or("Invalid Traverse URL"),
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok::<_, &str>((self.name.clone(), sources))
            })
            .transpose();
        let config = match config {
            Ok(config) => config,
            Err(reason) => {
                eprintln!("tcode-fuju-host: {reason}");
                return false;
            }
        };
        if config == self.config {
            return renamed;
        }
        self.stop();
        if let Some((host_name, traverse)) = &config {
            match TraverseHost::start(
                self.mux.clone(),
                HostConfig {
                    host_name: host_name.clone(),
                    traverse: traverse.clone(),
                    bind_port: Some(tcode_traverse::lan::DEFAULT_PORT),
                    data_dir: self.data_dir.clone(),
                    pairing_enabled: true,
                },
            ) {
                Ok(host) => {
                    if host.pairing_enabled() {
                        host.new_invitation();
                    }
                    self.events = Some(host.hosting_events());
                    self.host = Some(host);
                }
                Err(error) => {
                    eprintln!("tcode-fuju-host: could not enable remote hosting: {error}");
                    return true;
                }
            }
        }
        self.config = config;
        true
    }

    fn stop(&mut self) {
        self.events = None;
        self.config = None;
        if let Some(host) = self.host.take() {
            host.shutdown();
        }
    }

    fn hosting(&self, action: HostingAction) -> Result<HostingState, ProtocolError> {
        if let Some(host) = &self.host {
            return host.hosting(action);
        }
        if !matches!(action, HostingAction::State) {
            return Err(ProtocolError::new("not_hosting", "Remote hosting is off"));
        }
        let id = tcode_traverse::identity::existing_machine_id(&self.data_dir)
            .map_err(|error| ProtocolError::new("io", error.to_string()))?;
        Ok(HostingState {
            created_space_id: None,
            enabled: false,
            expires_in_secs: 0,
            host_id: id.map(|id| id.to_string()).unwrap_or_default(),
            host_name: self.name.clone(),
            invite: None,
            devices: Vec::new(),
            spaces: Vec::new(),
            traverse: Vec::new(),
            group: None,
        })
    }

    pub fn request(&mut self, id: u64, payload: &ClientPayload) -> Option<HostMessage> {
        Some(match payload {
            ClientPayload::Query(Query::Hosting { action }) => HostMessage::QueryResult {
                id,
                result: self.hosting(action.clone()).map(QueryResponse::Hosting),
            },
            ClientPayload::Subscribe(Subscription {
                topic: Topic::Hosting,
                ..
            }) => {
                self.following = true;
                match self.hosting(HostingAction::State) {
                    Ok(state) => event(Some(id), state),
                    Err(error) => HostMessage::Ack {
                        id,
                        result: Err(error),
                    },
                }
            }
            ClientPayload::Unsubscribe(Subscription {
                topic: Topic::Hosting,
                ..
            }) => {
                self.following = false;
                HostMessage::Ack {
                    id,
                    result: Ok(CommandResponse::Unit),
                }
            }
            _ => return None,
        })
    }

    pub async fn next(&self) -> Update {
        race(
            async {
                while let Ok(envelope) = self.settings.recv().await {
                    if let ServerEvent::SettingsSnapshot(settings)
                    | ServerEvent::SettingsReplaced(settings) = envelope.event
                    {
                        return Update::Settings(Box::new(settings));
                    }
                }
                pending().await
            },
            async {
                if let Some(events) = &self.events
                    && let Ok(state) = events.recv().await
                {
                    return Update::State(Box::new(state));
                }
                pending().await
            },
        )
        .await
    }

    pub fn update(&mut self, update: Update) -> Option<HostMessage> {
        let state = match update {
            Update::State(state) => *state,
            Update::Settings(settings) => {
                if !self.configure(&settings) || !self.following {
                    return None;
                }
                self.hosting(HostingAction::State).ok()?
            }
        };
        self.following.then(|| event(None, state))
    }
}

impl Drop for Hosting {
    fn drop(&mut self) {
        self.stop();
    }
}

fn event(request_id: Option<u64>, state: HostingState) -> HostMessage {
    HostMessage::Event(EventEnvelope {
        request_id,
        topic: Topic::Hosting,
        event: ServerEvent::HostingReplaced(Box::new(state)),
    })
}
