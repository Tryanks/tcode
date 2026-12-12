use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};
use tcode_client::host::{ClientHost, LiveHost, MachineEditor, MachinePath};
use tcode_protocol::ProtocolError;
use tcode_traverse::native_host::{NativeClientHost, default_device_name};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    Info,
    Open {
        path: String,
        language: Option<String>,
        #[serde(default)]
        dismiss: bool,
    },
}

pub struct Editor {
    client: NativeClientHost,
    remote: Option<(LiveHost, tcode_editor::ZedRemote)>,
}

impl Editor {
    pub fn new(data_dir: PathBuf, remote: Option<LiveHost>) -> Self {
        let client = NativeClientHost::new(data_dir.clone(), default_device_name());
        Self {
            client,
            remote: remote.map(|host| {
                let editor =
                    tcode_editor::ZedRemote::for_machine(data_dir, &host.snapshot().host_id);
                (host, editor)
            }),
        }
    }

    pub async fn act(&self, action: Action) -> Result<Value, ProtocolError> {
        let result = match action {
            Action::Info => self.info(),
            Action::Open {
                path,
                language,
                dismiss,
            } => {
                tcode_editor::set_language(language.as_deref());
                self.open(path, dismiss).await.map(|()| Value::Null)
            }
        };
        result.map_err(|reason| ProtocolError::new("editor", reason))
    }

    fn info(&self) -> Result<Value, String> {
        let preferences = self.client.load_preferences().map_err(|e| e.to_string())?;
        let dismissed = preferences
            .navigation
            .as_ref()
            .and_then(|n| n["remote_zed_note_dismissed"].as_bool())
            .unwrap_or(false);
        Ok(match &self.remote {
            Some((host, editor)) => {
                json!({"machine":host.snapshot().title(),"settings_file":editor.settings_file(),"dismissed":dismissed})
            }
            None => json!({}),
        })
    }

    async fn open(&self, path: String, dismiss: bool) -> Result<(), String> {
        let Some((host, editor)) = &self.remote else {
            return tcode_services::desktop::open_in_zed(Path::new(&path))
                .map_err(|e| e.to_string());
        };
        let tunnels = host
            .tunnels()
            .ok_or_else(|| "Machine is disconnected".to_owned())?;
        if dismiss {
            let mut prefs = self.client.load_preferences().map_err(|e| e.to_string())?;
            prefs.navigation.get_or_insert_with(|| json!({}))["remote_zed_note_dismissed"] =
                json!(true);
            self.client
                .save_preferences(&prefs)
                .map_err(|e| e.to_string())?;
        }
        editor
            .open(MachinePath {
                host_id: host.snapshot().host_id,
                path,
                tunnels,
            })
            .await
    }
}
