use std::{cell::RefCell, rc::Rc, sync::Arc};

use crate::bridge::Bridge;
use fuju::remote::{Browser, FileDrop, PickOptions};
use tcode_client::{
    ConnectionFailure,
    host::{
        ClientHost, ClientPreferences, DeviceFailure, DroppedFiles, FileFailure, HostFuture,
        LocalGroup, PickedEntry, Transport,
    },
    outbox::{self, Storage, storage_error},
    pairing::{HostsChange, PairError, PairInvite, PairedHost},
    speech::{HostSpeech, MicrophoneRecognizer, MicrophoneRecorder, ModelSpeech, VoiceRecorder},
};
use tcode_protocol::ProtocolError;
use tcode_traverse::browser::{PageHost, PageStorage};

#[derive(serde::Deserialize)]
pub struct Settings {
    pub language: String,
    pub navigation: Option<serde_json::Value>,
    pub secure: bool,
    pub coarse: bool,
    device_id: String,
    device_name: String,
    platform: Option<String>,
    host_id: String,
    preferences: Option<String>,
    last_machine: Option<String>,
}

const PREFERENCES: &str = "tcode.preferences";
const LAST_MACHINE: &str = "tcode.last_machine";

pub struct WebHost {
    connection: PageHost,
    browser: Browser,
    bridge: Bridge,
    storage: PageStorage,
    settings: Settings,
    preferences: RefCell<Result<ClientPreferences, FileFailure>>,
    last: RefCell<Option<String>>,
    drops: async_channel::Receiver<DroppedFiles>,
}

impl WebHost {
    pub fn new(
        ui: &mut fuju::Ui,
        browser: Browser,
        bridge: Bridge,
        connection: PageHost,
        storage: PageStorage,
        mut settings: Settings,
    ) -> Self {
        let (drop_tx, drops) = async_channel::unbounded();
        if let Err(error) = browser.enable_file_drop() {
            log::warn!("Browser drag and drop: {error}");
        }
        ui.root().on_drop(move |cx, drop: &FileDrop, point| {
            let drop = drop.clone();
            let tx = drop_tx.clone();
            cx.task(async move {
                match drop.files().await {
                    Ok(files) => {
                        let entries = tcode_ui::browser_files(files).await;
                        let _ = tx.try_send(DroppedFiles {
                            position: Some((point.x, point.y)),
                            entries,
                        });
                    }
                    Err(error) => log::warn!("Dropped files: {error}"),
                }
            });
            true
        });
        let preferences = settings.preferences.take().map_or_else(
            || Ok(ClientPreferences::default()),
            |value| {
                serde_json::from_str(&value).map_err(|error| FileFailure::new(PREFERENCES, error))
            },
        );
        Self {
            connection,
            browser,
            bridge,
            storage,
            preferences: RefCell::new(preferences),
            last: RefCell::new(settings.last_machine.take()),
            settings,
            drops,
        }
    }
}

impl ClientHost for WebHost {
    fn device_name(&self) -> String {
        self.settings.device_name.clone()
    }
    fn device_id(&self) -> Result<String, FileFailure> {
        Ok(self.settings.device_id.clone())
    }
    fn device_platform(&self) -> Option<String> {
        self.settings.platform.clone()
    }

    fn load_preferences(&self) -> Result<ClientPreferences, FileFailure> {
        self.preferences.borrow().clone()
    }

    fn save_preferences(&self, preferences: &ClientPreferences) -> Result<(), FileFailure> {
        if let Err(error) = &*self.preferences.borrow() {
            return Err(error.clone());
        }
        let json = serde_json::to_string(preferences)
            .map_err(|error| FileFailure::new(PREFERENCES, error))?;
        self.storage
            .write(PREFERENCES, Some(json))
            .map_err(|error| FileFailure::new(PREFERENCES, error))?;
        *self.preferences.borrow_mut() = Ok(preferences.clone());
        Ok(())
    }

    fn outbox_storage(&self, host_id: &str) -> Option<Arc<dyn Storage>> {
        let id = match host_id {
            tcode_client::host::LOCAL_OUTBOX => self.settings.host_id.as_str(),
            other => other,
        };
        Some(Arc::new(WebOutbox {
            storage: self.storage.clone(),
            key: format!("tcode.outbox.{id}"),
        }))
    }

    fn load_hosts(&self) -> Result<Vec<PairedHost>, FileFailure> {
        self.connection.machines().hosts
    }

    fn change_hosts(&self, change: HostsChange) -> Result<(), FileFailure> {
        self.connection
            .change(change)
            .map_err(|error| FileFailure::new("hosts.json", error))
    }

    fn saved_hosts_changes(&self) -> Option<async_channel::Receiver<()>> {
        Some(self.connection.changes())
    }

    fn local_machine_name(&self) -> Option<String> {
        self.connection.machines().name
    }
    fn local_machine_id(&self) -> Result<Option<String>, FileFailure> {
        Ok(self.connection.machines().id)
    }
    fn local_machine_groups(&self) -> Result<Vec<LocalGroup>, FileFailure> {
        Ok(self.connection.machines().groups)
    }

    fn last_host_id(&self) -> Option<String> {
        self.last.borrow().clone()
    }

    fn set_last_host_id(&self, host_id: Option<&str>) {
        if self.last.borrow().as_deref() == host_id {
            return;
        }
        let id = host_id.map(str::to_owned);
        if let Err(error) = self.storage.write(LAST_MACHINE, id.clone()) {
            log::warn!("Could not save the last machine: {error}");
            return;
        }
        self.last.replace(id);
    }

    fn pair(
        &self,
        invite: PairInvite,
        address: Option<std::net::IpAddr>,
    ) -> HostFuture<'_, Result<PairedHost, PairError>> {
        self.connection.pair(invite, address)
    }

    fn connect(&self, host: &PairedHost) -> Transport {
        self.connection.connect(host)
    }

    fn request_update(
        &self,
        host: &PairedHost,
        request: tcode_protocol::UpdateRequest,
    ) -> HostFuture<'static, Result<tcode_protocol::UpdateReply, ConnectionFailure>> {
        self.connection.request_update(host, request)
    }

    fn supports_file_picker(&self) -> bool {
        true
    }
    fn pick_files(&self) -> HostFuture<'_, Result<Vec<PickedEntry>, DeviceFailure>> {
        Box::pin(async move {
            let files = self
                .browser
                .pick_files(&PickOptions {
                    multiple: true,
                    ..Default::default()
                })
                .await
                .map_err(|error| DeviceFailure::Platform(error.to_string()))?;
            Ok(tcode_ui::browser_files(files).await)
        })
    }
    fn dropped_files(&self) -> Option<async_channel::Receiver<DroppedFiles>> {
        Some(self.drops.clone())
    }

    fn model_speech(&self, link: &tcode_client::HostLink) -> Option<ModelSpeech> {
        let speech = Arc::new(HostSpeech::new(link.clone()));
        Some(ModelSpeech {
            recognizer: Rc::new(MicrophoneRecognizer::new(
                Rc::new(self.bridge.clone()),
                speech.clone(),
            )),
            model: speech,
        })
    }

    fn voice_recorder(&self) -> Option<Rc<dyn VoiceRecorder>> {
        Some(Rc::new(MicrophoneRecorder::new(self.bridge.clone())))
    }
}

struct WebOutbox {
    storage: PageStorage,
    key: String,
}

impl Storage for WebOutbox {
    fn load(&self) -> Result<outbox::Restored, ProtocolError> {
        match self.storage.read(&self.key).map_err(storage_error)? {
            Some(value) => outbox::read(value.as_bytes()),
            None => Ok(Default::default()),
        }
    }

    fn set_aside(&self, unreadable: &[serde_json::Value]) -> Result<(), ProtocolError> {
        let key = format!("{}.unreadable", self.key);
        let earlier = self.storage.read(&key).map_err(storage_error)?;
        let bytes = outbox::set_aside(earlier.as_deref().map(str::as_bytes), unreadable)?;
        self.storage
            .write(&key, Some(String::from_utf8(bytes).map_err(storage_error)?))
            .map_err(storage_error)
    }

    fn save(&self, entries: &[outbox::Entry]) -> Result<(), ProtocolError> {
        let json = serde_json::to_string(entries).map_err(storage_error)?;
        self.storage
            .write(&self.key, Some(json))
            .map_err(storage_error)
    }
}
