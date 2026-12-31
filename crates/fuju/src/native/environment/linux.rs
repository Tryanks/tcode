use super::*;
use futures_lite::{StreamExt, future};
use std::collections::HashMap;
use zbus::zvariant::OwnedValue;

pub(super) fn language(app: &mut App) {
    let Some(locale) = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|k| std::env::var(k).ok().filter(|value| !value.is_empty()))
    else {
        return;
    };
    let language = locale.split(['.', '@']).next().unwrap_or("");
    if !matches!(language, "" | "C" | "POSIX") {
        app.set_language(language.replace('_', "-"));
    }
}

const APPEARANCE: &str = "org.freedesktop.appearance";

#[derive(Clone, Copy, Default, PartialEq)]
pub(in crate::native) struct Desktop {
    colors: Option<Option<ColorScheme>>,
    contrast: Option<bool>,
    reduced: Option<bool>,
}

impl Desktop {
    fn set(&mut self, key: &str, value: OwnedValue) {
        let Ok(n) = u32::try_from(value) else { return };
        match key {
            "color-scheme" => {
                self.colors = Some(match n {
                    1 => Some(ColorScheme::Dark),
                    2 => Some(ColorScheme::Light),
                    _ => None,
                })
            }
            "contrast" => self.contrast = Some(n == 1),
            "reduced-motion" => self.reduced = Some(n == 1),
            _ => {}
        }
    }

    pub(in crate::native) fn apply(self, s: &mut Surface) {
        let colors = self.colors.map(|preference| {
            preference
                .or_else(|| s.window.theme().map(host::colors))
                .unwrap_or_default()
        });
        s.spec.app.update_window(|w| {
            if let Some(value) = colors {
                w.preferences.colors = value;
            }
            if let Some(value) = self.contrast {
                w.preferences.high_contrast = value;
            }
            if let Some(value) = self.reduced {
                w.preferences.reduce_motion = value;
            }
        });
    }
}

/// One asynchronous portal subscription per application. Dropping the sender
/// ends the task even while the session bus is unavailable.
pub(in crate::native) struct Portal {
    _stop: async_channel::Sender<()>,
    pub(in crate::native) current: Desktop,
}
impl Portal {
    pub(in crate::native) fn new(proxy: EventLoopProxy<HostEvent>) -> Self {
        let (tx, rx) = async_channel::bounded(1);
        let _ = std::thread::Builder::new()
            .name("fuju-preferences".into())
            .spawn(move || {
                future::block_on(future::or(
                    async {
                        let _ = rx.recv().await;
                    },
                    async {
                        let _ = listen(proxy).await;
                    },
                ));
            });
        Self {
            _stop: tx,
            current: Desktop::default(),
        }
    }
}

async fn listen(proxy: EventLoopProxy<HostEvent>) -> zbus::Result<()> {
    let bus = zbus::Connection::session().await?;
    let settings = zbus::Proxy::new(
        &bus,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    )
    .await?;
    let mut stream = settings
        .receive_signal_with_args("SettingChanged", &[(0, APPEARANCE)])
        .await?;
    type Section = HashMap<String, HashMap<String, OwnedValue>>;
    let mut values: Section = settings.call("ReadAll", &(vec![APPEARANCE],)).await?;
    let mut desktop = Desktop::default();
    for (key, value) in values.remove(APPEARANCE).unwrap_or_default() {
        desktop.set(&key, value);
    }
    let notify = |d| proxy.send_event(HostEvent(Message::Preferences(d))).is_ok();
    if !notify(desktop) {
        return Ok(());
    }
    while let Some(message) = stream.next().await {
        let Ok((_, key, value)) = message.body().deserialize::<(String, String, OwnedValue)>()
        else {
            continue;
        };
        let old = desktop;
        desktop.set(&key, value);
        if old != desktop && !notify(desktop) {
            break;
        }
    }
    Ok(())
}
