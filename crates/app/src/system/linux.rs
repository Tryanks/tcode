use std::{collections::HashMap, io, path::Path};

use async_channel::{Receiver, Sender};
use futures_lite::{StreamExt as _, future};
use tcode_ui::session::Notification;
use zbus::{Connection, Proxy, Variant};

use super::{Action, Window};

pub(super) struct Integration(Sender<Update>);

enum Update {
    Post(Notification),
    Withdraw(String),
}

impl Integration {
    pub(super) fn install(_: &Window, events: Sender<Action>) -> Self {
        let (updates, incoming) = async_channel::unbounded();
        smol::spawn(async move {
            if let Err(error) = serve(incoming, events).await {
                log::warn!("desktop notifications unavailable: {error}");
            }
        })
        .detach();
        Self(updates)
    }

    pub(super) fn notify(&self, notification: Notification) {
        let _ = self.0.try_send(Update::Post(notification));
    }

    pub(super) fn withdraw(&self, tag: &str) {
        let _ = self.0.try_send(Update::Withdraw(tag.to_owned()));
    }
}

async fn serve(incoming: Receiver<Update>, events: Sender<Action>) -> zbus::Result<()> {
    let bus = Connection::session().await?;
    let service = Proxy::new(
        &bus,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .await?;
    let mut signals = service.receive_all_signals().await?;
    let mut shown = HashMap::<u32, String>::new();
    let mut tokens = HashMap::<u32, String>::new();
    loop {
        let update = future::race(async { incoming.recv().await.ok().map(Ok) }, async {
            signals.next().await.map(Err)
        })
        .await;
        match update {
            Some(Ok(update)) => {
                let tag = match &update {
                    Update::Post(n) => n.tag.as_str(),
                    Update::Withdraw(tag) => tag.as_str(),
                };
                let old = shown.iter().find_map(|(&id, t)| (t == tag).then_some(id));
                if let Some(id) = old {
                    shown.remove(&id);
                    tokens.remove(&id);
                }
                if let Update::Post(n) = update {
                    let body = n
                        .body
                        .replace('&', "&amp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;");
                    let hints = HashMap::from([("desktop-entry", Variant::from(crate::APP_ID))]);
                    let actions = vec!["default", "Open"];
                    let result: zbus::Result<u32> = service
                        .call(
                            "Notify",
                            &(
                                "Tcode",
                                old.unwrap_or(0),
                                "tcode",
                                n.title.as_str(),
                                body,
                                actions,
                                hints,
                                -1_i32,
                            ),
                        )
                        .await;
                    match result {
                        Ok(id) => {
                            shown.insert(id, n.tag.to_string());
                        }
                        Err(error) => log::warn!("could not display notification: {error}"),
                    }
                } else if let Some(id) = old {
                    let _ = service.call_method("CloseNotification", &(id,)).await;
                }
            }
            Some(Err(signal)) => {
                let header = signal.header();
                let body = signal.body();
                match header.member().map(|name| name.as_str()) {
                    Some("ActionInvoked") => {
                        if let Ok((id, "default")) = body.deserialize::<(u32, &str)>()
                            && let Some(tag) = shown.remove(&id)
                        {
                            if let Some(token) = tokens.remove(&id) {
                                crate::tray::provide(token);
                            }
                            let _ = events.try_send(Action::Open(tag));
                        }
                    }
                    Some("ActivationToken") => {
                        if let Ok((id, token)) = body.deserialize::<(u32, String)>()
                            && shown.contains_key(&id)
                        {
                            tokens.insert(id, token);
                        }
                    }
                    Some("NotificationClosed") => {
                        if let Ok((id, _)) = body.deserialize::<(u32, u32)>() {
                            tokens.remove(&id);
                            shown.remove(&id);
                        }
                    }
                    _ => {}
                }
            }
            None => return Ok(()),
        }
    }
}

pub(super) fn reveal(path: &Path) -> io::Result<()> {
    let path = path.to_owned();
    smol::spawn(async move {
        if let Ok(uri) = url::Url::from_file_path(&path)
            && let Ok(bus) = Connection::session().await
            && bus
                .call_method(
                    Some("org.freedesktop.FileManager1"),
                    "/org/freedesktop/FileManager1",
                    Some("org.freedesktop.FileManager1"),
                    "ShowItems",
                    &(vec![uri.as_str()], ""),
                )
                .await
                .is_ok()
        {
            return;
        }
        let _ = open::that_detached(path.parent().unwrap_or(&path));
    })
    .detach();
    Ok(())
}

pub(super) fn bell() {
    use x11rb::{connection::Connection as _, protocol::xproto::ConnectionExt as _};

    smol::spawn(tcode_ui::session::blocking(|| {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() && crate::wayland_blur::bell() {
            return;
        }
        if let Ok((connection, _)) = x11rb::connect(None) {
            let _ = connection.bell(0);
            let _ = connection.flush();
        }
    }))
    .detach();
}
