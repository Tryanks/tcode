use crate::ui_prelude::*;
use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;

use gpui::{AnyWindowHandle, WindowOptions};
use tcode_client::host::ClientHost;
use tcode_core::settings::ThemeMode;

use crate::remote::{AttachmentTarget, ClientAttachment};
use crate::shell::{AppShell, ShellSetup, TogglePalette};
use crate::theme;
use crate::window_state::WindowState;

pub const THEME_JSON: &str = include_str!("../../../themes/tcode.json");

pub fn flattened_theme_json() -> String {
    let flattened = THEME_JSON
        .replace("#F2F4F7C7", "#F2F4F7")
        .replace("#15171CC7", "#15171C");
    debug_assert_ne!(flattened, THEME_JSON, "canvas colors moved; update flatten");
    flattened
}

pub fn last_host_target(host: &dyn ClientHost) -> Option<AttachmentTarget> {
    if matches!(
        host.load_preferences()
            .ok()
            .and_then(|preferences| preferences.workspace)
            .and_then(|workspace| workspace.scope),
        Some(tcode_client::host::WorkspaceScope::Empty)
    ) {
        return None;
    }
    let id = host.last_host_id()?;
    host.load_hosts()
        .ok()?
        .into_iter()
        .find(|saved| saved.host_id == id)
        .map(|host| AttachmentTarget::Remote(Box::new(host)))
}

pub struct ShellOptions {
    pub window: WindowOptions,
    pub title: SharedString,
    pub fonts: Vec<Cow<'static, [u8]>>,
    pub locale_fonts: Vec<(&'static str, String)>,
    pub theme_json: Cow<'static, str>,
    pub activate: bool,
    pub system_locale: Option<String>,
    pub lifecycle: Option<Rc<dyn gpui::Platform>>,
    pub setup: ShellSetup,
}

impl Default for ShellOptions {
    fn default() -> Self {
        Self {
            window: WindowOptions::default(),
            title: tr!("app.name").into(),
            #[cfg(not(any(target_vendor = "apple", target_os = "windows")))]
            fonts: vec![Cow::Borrowed(crate::assets::DM_SANS)],
            #[cfg(any(target_vendor = "apple", target_os = "windows"))]
            fonts: Vec::new(),
            locale_fonts: Vec::new(),
            theme_json: Cow::Borrowed(THEME_JSON),
            activate: false,
            system_locale: None,
            lifecycle: None,
            setup: ShellSetup::default(),
        }
    }
}

#[cfg(any(target_os = "android", target_os = "ios", target_family = "wasm"))]
impl ShellOptions {
    pub fn with_bundled_monospace(mut self) -> Self {
        self.fonts.extend([
            Cow::Borrowed(crate::assets::LILEX_REGULAR),
            Cow::Borrowed(crate::assets::LILEX_BOLD),
            Cow::Borrowed(crate::assets::LILEX_ITALIC),
            Cow::Borrowed(crate::assets::LILEX_BOLD_ITALIC),
        ]);
        #[cfg(target_family = "wasm")]
        self.fonts
            .push(Cow::Borrowed(crate::assets::TERMINAL_SYMBOLS));
        let mut file: serde_json::Value =
            serde_json::from_str(&self.theme_json).expect("the embedded theme is JSON");
        for theme in file["themes"].as_array_mut().into_iter().flatten() {
            theme["mono_font.family"] = "Lilex".into();
        }
        self.theme_json = Cow::Owned(file.to_string());
        self
    }
}

pub fn init_client(cx: &mut App, host: &dyn ClientHost, options: &ShellOptions) {
    struct Initialized;
    impl gpui::Global for Initialized {}
    if cx.has_global::<Initialized>() {
        return;
    }
    cx.set_global(Initialized);
    #[cfg(not(target_family = "wasm"))]
    {
        let mut builder = reqwest::Client::builder().use_rustls_tls();
        if let Some(proxy) = tcode_core::proxy::configured() {
            match reqwest::Proxy::all(proxy.as_str()) {
                Ok(parsed) => builder = builder.proxy(parsed),
                Err(error) => log::error!("could not use network proxy {proxy}: {error}"),
            }
        }
        let client = builder
            .build()
            .expect("failed to initialize image HTTP client");
        cx.set_http_client(std::sync::Arc::new(reqwest_client::ReqwestClient::from(
            client,
        )));
    }
    crate::i18n::set_platform_system_locale(options.system_locale.as_deref());
    let preferences = host.load_preferences().unwrap_or_default();
    crate::i18n::apply_locale(crate::device::language(&preferences));
    cx.text_system()
        .add_fonts(options.fonts.clone())
        .expect("failed to register bundled application fonts");
    crate::i18n::set_locale_fonts(options.locale_fonts.clone(), cx);
    theme::init_with_json(&options.theme_json, cx);
    crate::markdown::init(cx);
    crate::image_viewer::init(cx);
    crate::add_project_dialog::init(cx);
    crate::shortcut::init(cx);
    let palette = crate::shortcut::secondary("secondary-k", TogglePalette, None, cx);
    cx.bind_keys([palette]);
    #[cfg(target_os = "macos")]
    cx.bind_keys([gpui::KeyBinding::new("cmd-q", crate::shell::Quit, None)]);
}

pub fn open_client_window<V: Render>(
    cx: &mut App,
    options: WindowOptions,
    title: SharedString,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> AnyWindowHandle {
    #[cfg(target_os = "macos")]
    let window_background = options.window_background;
    let window = cx
        .open_window(options, move |window, cx| {
            window.set_window_title(&title);
            theme::sync_system_appearance(Some(window), cx);
            window
                .observe_window_appearance(|window, cx| {
                    if crate::device::DevicePreferences::theme(cx) == ThemeMode::System {
                        crate::theme::apply_theme(ThemeMode::System, window, cx);
                    }
                })
                .detach();
            let view = build(window, cx);
            cx.new(|cx| gpui_base::Root::new(view, window, cx))
        })
        .expect("failed to open the tcode window");
    #[cfg(target_os = "macos")]
    if window_background == gpui::WindowBackgroundAppearance::Transparent {
        use crate::theme::ActiveTheme as _;
        let _ = window.update(cx, |_, window, cx| {
            crate::macos_backdrop::install(window, cx);
            theme::change_mode(cx.theme().mode, Some(window), cx);
        });
    }
    window.into()
}

pub fn run_shell(
    cx: &mut App,
    host: Rc<dyn ClientHost>,
    options: ShellOptions,
) -> (AnyWindowHandle, Entity<AppShell>) {
    init_client(cx, host.as_ref(), &options);
    if options.activate {
        cx.activate(true);
    }

    let title = options.title;
    let has_local = options.setup.local.is_some();
    let mut setup = options.setup;
    setup.restore_navigation |= gpui_base::is_mobile();
    let setup = Rc::new(RefCell::new(Some(setup)));
    let mounted: Rc<RefCell<Option<Entity<AppShell>>>> = Rc::new(RefCell::new(None));
    cx.set_global(ClientAttachment::new(
        host,
        has_local,
        crate::shell::request_host,
    ));
    let captured = mounted.clone();
    let window = open_client_window(cx, options.window, title, move |window, cx| {
        let window_state = cx.new(|_| WindowState::default());
        let shell = cx.new(|cx| {
            AppShell::new(
                window_state,
                setup.borrow_mut().take().unwrap_or_default(),
                window,
                cx,
            )
        });
        *captured.borrow_mut() = Some(shell.clone());
        shell
    });
    let shell = mounted
        .borrow_mut()
        .take()
        .expect("the shell is built while the window opens");
    crate::shell::set_back_target(window, &shell, cx);
    if let Some(wakes) = options.lifecycle.as_deref().map(lifecycle_wakes) {
        let shell = shell.downgrade();
        cx.spawn(async move |cx| {
            while let Ok(wake) = wakes.recv().await {
                if shell
                    .update(cx, |shell, _| shell.wake_connection(wake))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    let _ = window.update(cx, |_, window, _| {
        if options.activate {
            window.activate_window();
        }
    });
    (window, shell)
}

fn lifecycle_wakes(
    platform: &dyn gpui::Platform,
) -> async_channel::Receiver<tcode_client::recovery::Wake> {
    let (sender, receiver) = async_channel::unbounded();
    let mut away = false;
    platform.on_app_lifecycle(Box::new(move |phase| {
        if let Some(wake) = lifecycle_wake(&mut away, phase) {
            let _ = sender.try_send(wake);
        }
    }));
    receiver
}

fn lifecycle_wake(
    away: &mut bool,
    phase: gpui::AppLifecyclePhase,
) -> Option<tcode_client::recovery::Wake> {
    use tcode_client::recovery::Wake;
    match phase {
        gpui::AppLifecyclePhase::Background => {
            (!std::mem::replace(away, true)).then_some(Wake::Park)
        }
        gpui::AppLifecyclePhase::Foreground | gpui::AppLifecyclePhase::Active => {
            std::mem::take(away).then_some(Wake::Reconnect)
        }
        gpui::AppLifecyclePhase::Inactive | gpui::AppLifecyclePhase::Disconnected => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaving_parks_the_link_once_and_the_return_reconnects_it_once() {
        use gpui::AppLifecyclePhase as Phase;
        use tcode_client::recovery::Wake;
        let mut away = false;
        assert_eq!(lifecycle_wake(&mut away, Phase::Active), None);
        assert_eq!(lifecycle_wake(&mut away, Phase::Inactive), None);
        assert_eq!(
            lifecycle_wake(&mut away, Phase::Background),
            Some(Wake::Park)
        );
        assert_eq!(lifecycle_wake(&mut away, Phase::Background), None);
        assert_eq!(
            lifecycle_wake(&mut away, Phase::Foreground),
            Some(Wake::Reconnect)
        );
        assert_eq!(lifecycle_wake(&mut away, Phase::Active), None);
    }
}
