use crate::ui_prelude::*;
use std::borrow::Cow;
use std::rc::Rc;

use tcode_client::host::ClientHost;
use tcode_core::settings::ThemeMode;

use crate::remote::ClientAttachment;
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

pub struct ShellOptions {
    pub title: SmolStr,
    pub theme_json: Cow<'static, str>,
    pub glass: bool,
    pub system_locale: Option<String>,
    pub setup: ShellSetup,
}

impl Default for ShellOptions {
    fn default() -> Self {
        Self {
            title: tr!("app.name").into(),
            theme_json: Cow::Borrowed(THEME_JSON),
            glass: false,
            system_locale: None,
            setup: ShellSetup::default(),
        }
    }
}

impl ShellOptions {
    pub fn with_bundled_monospace(mut self) -> Self {
        let mut file: serde_json::Value =
            serde_json::from_str(&self.theme_json).expect("the embedded theme is JSON");
        for theme in file["themes"].as_array_mut().into_iter().flatten() {
            theme["mono_font.family"] = "Lilex".into();
        }
        self.theme_json = Cow::Owned(file.to_string());
        self
    }
}

pub fn init_client(cx: &mut ClientUi, host: &dyn ClientHost, options: &ShellOptions) {
    crate::i18n::set_platform_system_locale(options.system_locale.as_deref());
    let preferences = host.load_preferences().unwrap_or_default();
    crate::i18n::apply_locale(crate::device::language(&preferences));
    theme::init_with_json(&options.theme_json, cx);
    crate::markdown::init(cx);
    crate::image_viewer::init(cx);
    crate::add_project_dialog::init(cx);
    crate::shortcut::init(cx);
    let palette = crate::shortcut::secondary("secondary-k", TogglePalette, None, cx);
    cx.bind_keys([palette]);
    if cx.apple_keys() && !cx.is_browser() {
        cx.bind_keys([crate::scene::Shortcut::new(
            "cmd-q",
            crate::shell::Quit,
            None,
        )]);
    }
}

pub fn open_client_window<V: Component>(
    ui: &mut fuju::Ui,
    page: &crate::session::Page,
    title: &str,
    build: impl FnOnce(&mut Surface, &mut ClientUi) -> Model<V>,
) -> Model<V> {
    let (view, root) = page.update(|window, cx| {
        window.set_title(title);
        theme::sync_system_appearance(Some(window), cx);
        let view = build(window, cx);
        let root = cx.model(|cx| crate::overlay::Root::new(view.clone(), window, cx));
        (view, root)
    });
    let surface = page.clone();
    let info = ui.window().info();
    let mut current = ui.peek(|rx| info.get(rx).preferences.colors);
    ui.effect(
        move |rx| info.get(rx).preferences.colors,
        move |cx, colors| {
            if current == colors {
                return;
            }
            current = colors;
            surface.event(cx, |window, cx| {
                if crate::device::DevicePreferences::theme(cx) == ThemeMode::System {
                    crate::theme::apply_theme(ThemeMode::System, window, cx);
                }
            });
        },
    );
    page.bind_commands(ui);
    root.mount(ui, page);
    #[cfg(all(
        preview_backend,
        not(any(target_os = "windows", target_os = "android"))
    ))]
    page.update(|_, cx| {
        if !cx.is_browser() {
            crate::preview_panel::document::mount(ui, cx)
        }
    });
    view
}

pub fn run_shell(
    ui: &mut fuju::Ui,
    page: &crate::session::Page,
    host: Rc<dyn ClientHost>,
    options: ShellOptions,
) -> Model<AppShell> {
    page.update(|_, cx| {
        init_client(cx, host.as_ref(), &options);
        cx.set_global(ClientAttachment::new(
            host,
            options.setup.local.is_some(),
            crate::shell::request_host,
        ));
    });
    let shell = open_client_window(ui, page, &options.title, move |window, cx| {
        let mut setup = options.setup;
        setup.restore_navigation |= crate::window_seam::is_mobile(cx);
        let state = cx.model(|_| WindowState::for_window(options.glass));
        let shell = cx.model(|cx| AppShell::new(state, setup, window, cx));
        crate::shell::set_back_target(&shell, cx);
        shell
    });
    let mut away = false;
    let surface = page.clone();
    let target = shell.downgrade();
    let info = ui.window().info();
    ui.effect(
        move |rx| info.get(rx).suspended,
        move |cx, suspended| {
            if let Some(wake) = lifecycle_wake(&mut away, suspended) {
                surface.event(cx, |_, cx| {
                    let _ = target.update(cx, |shell, _| shell.wake_connection(wake));
                });
            }
        },
    );
    shell
}

fn lifecycle_wake(away: &mut bool, suspended: bool) -> Option<tcode_client::recovery::Wake> {
    use tcode_client::recovery::Wake;
    let changed = std::mem::replace(away, suspended) != suspended;
    changed.then_some(if suspended {
        Wake::Park
    } else {
        Wake::Reconnect
    })
}

#[test]
fn leaving_parks_the_link_once_and_the_return_reconnects_it_once() {
    use tcode_client::recovery::Wake;
    let mut away = false;
    for (away_now, expected) in [
        (false, None),
        (false, None),
        (true, Some(Wake::Park)),
        (true, None),
        (false, Some(Wake::Reconnect)),
        (false, None),
    ] {
        assert_eq!(lifecycle_wake(&mut away, away_now), expected);
    }
}
