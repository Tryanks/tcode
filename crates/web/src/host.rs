use tcode_client::ConnectionFailure;
use tcode_client::host::{
    ClientHost, ClientPreferences, DeviceFailure, DeviceIdentity, DroppedFiles, FileFailure,
    HostFuture, LocalGroup, PickedEntry, PickedFile, Transport, persistent_device_id,
};
use tcode_client::page::PageCall;
use tcode_client::pairing::{HostsChange, PairError, PairInvite, PairedHost};
use tcode_client::speech::{
    HostSpeech, MicrophoneRecognizer, MicrophoneRecorder, ModelSpeech, VoiceRecorder,
};
use wasm_bindgen::{JsCast as _, JsValue, closure::Closure};

use crate::machines::Machines;
use crate::transport::Peer;

pub struct WebHost {
    login: Login,
    machines: Machines,
    dropped_files: Option<async_channel::Receiver<DroppedFiles>>,
}

impl WebHost {
    pub(crate) async fn sign_in(
        dropped_files: Option<async_channel::Receiver<DroppedFiles>>,
    ) -> Result<Self, String> {
        let login = Login::saved()?.ok_or("not signed in")?;
        let Some(machines) = Machines::fetch(login.token.clone()).await? else {
            sign_in_again();
            return Err("not signed in".into());
        };
        Ok(Self {
            login,
            machines,
            dropped_files,
        })
    }

    pub(crate) fn connect_own(&self) -> Transport {
        crate::transport::connect(Peer::Own, self.machines.clone(), self.identity())
    }

    fn identity(&self) -> DeviceIdentity {
        DeviceIdentity {
            id: device_id(),
            name: self.device_name(),
            platform: self.device_platform(),
        }
    }
}

struct Login {
    id: String,
    token: String,
}

impl Login {
    fn saved() -> Result<Option<Self>, String> {
        let Some(id) = read_item(LOGIN_KEY).map_err(|error| error.to_string())? else {
            return Ok(None);
        };
        let token = raw_hosts()
            .map_err(|error| error.to_string())?
            .iter()
            .find(|record| record["host_id"].as_str() == Some(&id))
            .and_then(|record| record["token"].as_str())
            .map(str::to_owned);
        Ok(token.map(|token| Self { id, token }))
    }
}

pub(crate) fn sign_in_again() {
    if let Some(storage) = storage() {
        let _ = storage.remove_item(LOGIN_KEY);
    }
    let _ = window().location().reload();
}

pub(crate) fn window() -> web_sys::Window {
    web_sys::window().expect("tcode-web requires a browser window")
}

pub(crate) fn js_error(error: JsValue) -> String {
    error.as_string().unwrap_or_else(|| format!("{error:?}"))
}

fn storage() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}

const LOGIN_KEY: &str = "tcode.last_host";
const HOSTS_KEY: &str = "tcode.hosts";
const LAST_MACHINE_KEY: &str = "tcode.last_machine";
const PREFERENCES_KEY: &str = "tcode.preferences";

fn raw_hosts() -> Result<Vec<serde_json::Value>, FileFailure> {
    match read_item(HOSTS_KEY)? {
        Some(json) => {
            serde_json::from_str(&json).map_err(|error| FileFailure::new(HOSTS_KEY, error))
        }
        None => Ok(Vec::new()),
    }
}

fn preferences() -> Result<ClientPreferences, FileFailure> {
    match read_item(PREFERENCES_KEY)? {
        Some(json) => {
            serde_json::from_str(&json).map_err(|error| FileFailure::new(PREFERENCES_KEY, error))
        }
        None => Ok(ClientPreferences::default()),
    }
}

fn read_item(key: &str) -> Result<Option<String>, FileFailure> {
    let storage = window()
        .local_storage()
        .map_err(|error| FileFailure::new(key, js_error(error)))?
        .ok_or_else(|| FileFailure::new(key, "localStorage unavailable"))?;
    storage
        .get_item(key)
        .map_err(|error| FileFailure::new(key, js_error(error)))
}

fn write_item(key: &str, json: &str) -> Result<(), FileFailure> {
    let storage = storage().ok_or_else(|| FileFailure::new(key, "localStorage unavailable"))?;
    storage
        .set_item(key, json)
        .map_err(|error| FileFailure::new(key, js_error(error)))
}

fn user_agent() -> String {
    window().navigator().user_agent().unwrap_or_default()
}

fn browser_family(user_agent: &str) -> &'static str {
    if user_agent.contains("Edg/") {
        "Edge"
    } else if user_agent.contains("Firefox/") || user_agent.contains("FxiOS/") {
        "Firefox"
    } else if user_agent.contains("Chrome/") || user_agent.contains("CriOS/") {
        "Chrome"
    } else if user_agent.contains("Safari/") {
        "Safari"
    } else {
        "WebKit"
    }
}

fn browser_platform(user_agent: &str) -> Option<&'static str> {
    if user_agent.contains("iPhone") || user_agent.contains("iPad") {
        Some("iOS")
    } else if user_agent.contains("Android") {
        Some("Android")
    } else if user_agent.contains("Mac OS X") {
        Some("macOS")
    } else if user_agent.contains("Windows") {
        Some("Windows")
    } else if user_agent.contains("Linux") {
        Some("Linux")
    } else {
        None
    }
}

fn device_id() -> String {
    let stored = storage().and_then(|storage| storage.get_item("tcode.device_id").ok().flatten());
    persistent_device_id(stored, |id| {
        if let Some(storage) = storage() {
            let _ = storage.set_item("tcode.device_id", id);
        }
    })
}

impl ClientHost for WebHost {
    fn device_name(&self) -> String {
        browser_family(&user_agent()).to_owned()
    }

    fn device_id(&self) -> Result<String, FileFailure> {
        Ok(device_id())
    }

    fn device_platform(&self) -> Option<String> {
        browser_platform(&user_agent()).map(str::to_owned)
    }

    fn load_preferences(&self) -> Result<ClientPreferences, FileFailure> {
        preferences()
    }

    fn save_preferences(&self, preferences: &ClientPreferences) -> Result<(), FileFailure> {
        self::preferences()?;
        let json = serde_json::to_string(preferences)
            .map_err(|error| FileFailure::new(PREFERENCES_KEY, error))?;
        write_item(PREFERENCES_KEY, &json)
    }

    fn outbox_storage(
        &self,
        host_id: &str,
    ) -> Option<std::sync::Arc<dyn tcode_client::outbox::Storage>> {
        let host_id = match host_id {
            tcode_client::host::LOCAL_OUTBOX => &self.login.id,
            host_id => host_id,
        };
        Some(std::sync::Arc::new(WebOutbox(format!(
            "tcode.outbox.{host_id}"
        ))))
    }

    fn load_hosts(&self) -> Result<Vec<PairedHost>, FileFailure> {
        self.machines.hosts()
    }

    fn change_hosts(&self, change: HostsChange) -> Result<(), FileFailure> {
        self.machines.change(change)
    }

    fn saved_hosts_changes(&self) -> Option<async_channel::Receiver<()>> {
        Some(self.machines.watch())
    }

    fn local_machine_name(&self) -> Option<String> {
        self.machines.told(|told| told.name.clone())
    }

    fn local_machine_id(&self) -> Result<Option<String>, FileFailure> {
        Ok(self.machines.told(|told| told.id.clone()))
    }

    fn local_machine_groups(&self) -> Result<Vec<LocalGroup>, FileFailure> {
        Ok(self.machines.told(|told| told.groups.clone()))
    }

    fn last_host_id(&self) -> Option<String> {
        read_item(LAST_MACHINE_KEY).ok().flatten()
    }

    fn set_last_host_id(&self, host_id: Option<&str>) {
        if let Some(storage) = storage() {
            let _ = match host_id {
                Some(id) => storage.set_item(LAST_MACHINE_KEY, id),
                None => storage.remove_item(LAST_MACHINE_KEY),
            };
        }
    }

    fn pair(
        &self,
        invite: PairInvite,
        address: Option<std::net::IpAddr>,
    ) -> HostFuture<'_, Result<PairedHost, PairError>> {
        Box::pin(async move {
            self.machines
                .call(&PageCall::Pair { invite, address })
                .await
                .unwrap_or_else(|error| Err(PairError::Lost(error)))
        })
    }

    fn request_update(
        &self,
        host: &PairedHost,
        request: tcode_protocol::UpdateRequest,
    ) -> HostFuture<'static, Result<tcode_protocol::UpdateReply, ConnectionFailure>> {
        let machines = self.machines.clone();
        let host = Box::new(host.clone());
        Box::pin(async move {
            machines
                .call(&PageCall::Update { host, request })
                .await
                .unwrap_or_else(|error| Err(ConnectionFailure::Unreachable(Some(error))))
        })
    }

    fn connect(&self, host: &PairedHost) -> Transport {
        crate::transport::connect(
            Peer::Machine(Box::new(host.clone())),
            self.machines.clone(),
            self.identity(),
        )
    }

    fn supports_file_picker(&self) -> bool {
        true
    }

    fn pick_files(&self) -> HostFuture<'_, Result<Vec<PickedEntry>, DeviceFailure>> {
        Box::pin(async {
            pick_browser_files().await.map_err(|error| {
                DeviceFailure::Platform(error.as_string().unwrap_or_else(|| format!("{error:?}")))
            })
        })
    }

    fn dropped_files(&self) -> Option<async_channel::Receiver<DroppedFiles>> {
        self.dropped_files.clone()
    }

    fn model_speech(&self, link: &tcode_client::HostLink) -> Option<ModelSpeech> {
        let speech = std::sync::Arc::new(HostSpeech::new(link.clone()));
        let microphone = std::rc::Rc::new(crate::microphone::BrowserMicrophone);
        Some(ModelSpeech {
            recognizer: std::rc::Rc::new(MicrophoneRecognizer::new(microphone, speech.clone())),
            model: speech,
        })
    }

    fn voice_recorder(&self) -> Option<std::rc::Rc<dyn VoiceRecorder>> {
        let recorder = MicrophoneRecorder::new(crate::microphone::BrowserMicrophone);
        Some(std::rc::Rc::new(recorder))
    }

    fn supports_artifact_delivery(&self) -> bool {
        true
    }

    fn deliver_artifact(&self, name: &str, mime: &str, bytes: &[u8]) -> Result<(), String> {
        download(name, mime, bytes)
            .map_err(|error| error.as_string().unwrap_or_else(|| format!("{error:?}")))
    }
}

async fn pick_browser_files() -> Result<Vec<PickedEntry>, JsValue> {
    let document = window()
        .document()
        .ok_or_else(|| JsValue::from_str("no document"))?;
    let input: web_sys::HtmlInputElement = document.create_element("input")?.dyn_into()?;
    input.set_type("file");
    input.set_multiple(true);
    let (done, finished) = async_channel::bounded::<()>(1);
    let finish = Closure::<dyn FnMut()>::new(move || {
        let _ = done.try_send(());
    });
    let target: &web_sys::EventTarget = input.as_ref();
    let callback = finish.as_ref().unchecked_ref();
    target.add_event_listener_with_callback("change", callback)?;
    target.add_event_listener_with_callback("cancel", callback)?;
    input.click();
    let _ = finished.recv().await;
    let mut picked = Vec::new();
    let Some(files) = input.files() else {
        return Ok(picked);
    };
    for index in 0..files.length() {
        let Some(file) = files.item(index) else {
            continue;
        };
        picked.push(read_file(file).await);
    }
    Ok(picked)
}

pub(crate) async fn read_file(file: web_sys::File) -> PickedEntry {
    let name = file.name();
    if file.size() > tcode_core::attachments::MAX_UPLOAD_BYTES as f64 {
        return PickedEntry::TooLarge { name };
    }
    match wasm_bindgen_futures::JsFuture::from(file.array_buffer()).await {
        Ok(buffer) => PickedEntry::Bytes(PickedFile {
            name,
            mime: file.type_(),
            bytes: js_sys::Uint8Array::new(&buffer).to_vec(),
        }),
        Err(error) => PickedEntry::Unreadable {
            name,
            error: DeviceFailure::Platform(js_error(error)),
        },
    }
}

fn download(name: &str, mime: &str, bytes: &[u8]) -> Result<(), JsValue> {
    let parts = js_sys::Array::new();
    parts.push(&js_sys::Uint8Array::from(bytes).into());
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let document = window()
        .document()
        .ok_or_else(|| JsValue::from_str("no document"))?;
    let anchor: web_sys::HtmlAnchorElement = document.create_element("a")?.dyn_into()?;
    anchor.set_href(&url);
    anchor.set_download(name);
    anchor.click();
    web_sys::Url::revoke_object_url(&url)?;
    Ok(())
}

struct WebOutbox(String);
impl WebOutbox {
    fn item(&self, key: &str) -> Result<Option<String>, tcode_protocol::ProtocolError> {
        use tcode_client::outbox::storage_error;
        storage()
            .ok_or_else(|| storage_error("localStorage unavailable"))?
            .get_item(key)
            .map_err(|error| storage_error(js_error(error)))
    }
}

impl tcode_client::outbox::Storage for WebOutbox {
    fn load(&self) -> Result<tcode_client::outbox::Restored, tcode_protocol::ProtocolError> {
        match self.item(&self.0)? {
            Some(stored) => tcode_client::outbox::read(stored.as_bytes()),
            None => Ok(tcode_client::outbox::Restored::default()),
        }
    }
    fn set_aside(
        &self,
        unreadable: &[serde_json::Value],
    ) -> Result<(), tcode_protocol::ProtocolError> {
        use tcode_client::outbox::storage_error;
        let aside = format!("{}.unreadable", self.0);
        let earlier = self.item(&aside)?;
        let rows =
            tcode_client::outbox::set_aside(earlier.as_ref().map(String::as_bytes), unreadable)?;
        storage()
            .ok_or_else(|| storage_error("localStorage unavailable"))?
            .set_item(&aside, &String::from_utf8_lossy(&rows))
            .map_err(|error| storage_error(js_error(error)))
    }
    fn save(
        &self,
        entries: &[tcode_client::outbox::Entry],
    ) -> Result<(), tcode_protocol::ProtocolError> {
        let storage = storage()
            .ok_or_else(|| tcode_client::outbox::storage_error("localStorage unavailable"))?;
        let json = serde_json::to_string(entries).map_err(tcode_client::outbox::storage_error)?;
        storage
            .set_item(&self.0, &json)
            .map_err(|error| tcode_client::outbox::storage_error(js_error(error)))
    }
}
