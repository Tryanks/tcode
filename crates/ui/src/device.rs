use crate::ui_prelude::*;
use std::rc::Rc;

use gpui::{EventEmitter, Global};
use tcode_client::host::{ClientHost, ClientPreferences, FileFailure, WorkspacePreference};
use tcode_core::settings::{Settings, SidebarLayout, ThemeMode};
use tcode_core::usage::UsageWindowKind;

use crate::store::HostKey;

pub(crate) struct DevicePreferences {
    client: Option<Rc<dyn ClientHost>>,
    saved: ClientPreferences,
    unreadable: Option<FileFailure>,
}

pub(crate) enum PreferencesFailure {
    Unreadable(FileFailure),
    Unsaved(FileFailure),
}

impl EventEmitter<PreferencesFailure> for DevicePreferences {}

struct Installed(Entity<DevicePreferences>);

impl Global for Installed {}

impl DevicePreferences {
    pub(crate) fn install(client: Rc<dyn ClientHost>, cx: &mut App) {
        let loaded = client.load_preferences();
        Self::entity(cx).update(cx, |this, cx| {
            this.client = Some(client);
            match loaded {
                Ok(saved) => {
                    this.saved = saved;
                    this.unreadable = None;
                }
                Err(error) => {
                    log::error!("running on default device preferences: {error}");
                    this.saved = ClientPreferences::default();
                    this.unreadable = Some(error.clone());
                    cx.emit(PreferencesFailure::Unreadable(error));
                }
            }
            cx.notify();
        });
    }

    pub(crate) fn entity(cx: &mut App) -> Entity<Self> {
        if let Some(installed) = cx.try_global::<Installed>() {
            return installed.0.clone();
        }
        let entity = cx.new(|_| Self {
            client: None,
            saved: ClientPreferences::default(),
            unreadable: None,
        });
        cx.set_global(Installed(entity.clone()));
        entity
    }

    fn saved(cx: &App) -> Option<&ClientPreferences> {
        Some(&cx.try_global::<Installed>()?.0.read(cx).saved)
    }

    fn update(cx: &mut App, change: impl FnOnce(&mut ClientPreferences)) {
        Self::entity(cx).update(cx, |this, cx| {
            let mut preferences = this.saved.clone();
            change(&mut preferences);
            if preferences == this.saved {
                return;
            }
            if this.unreadable.is_none()
                && let Some(client) = &this.client
                && let Err(error) = client.save_preferences(&preferences)
            {
                log::error!("could not save device preferences: {error}");
                cx.emit(PreferencesFailure::Unsaved(error));
            }
            this.saved = preferences;
            cx.notify();
        });
    }

    pub(crate) fn adopt(host: &Settings, cx: &mut App) -> bool {
        let unset = Self::saved(cx).is_none_or(|saved| {
            saved.appearance.is_none()
                || saved.language.is_none()
                || saved.sidebar_collapsed.is_none()
                || saved.sidebar_layout.is_none()
        });
        if unset {
            Self::update(cx, |saved| {
                saved.appearance.get_or_insert(host.theme_mode);
                saved
                    .language
                    .get_or_insert_with(|| host.language.clone().unwrap_or("system".into()));
                saved
                    .sidebar_collapsed
                    .get_or_insert(host.sidebar_collapsed);
                saved.sidebar_layout.get_or_insert(host.sidebar_layout);
            });
        }
        unset
    }

    pub(crate) fn appearance(cx: &App) -> Option<ThemeMode> {
        Self::saved(cx)?.appearance
    }

    pub(crate) fn theme(cx: &App) -> ThemeMode {
        Self::appearance(cx).unwrap_or_default()
    }

    pub(crate) fn set_theme(mode: ThemeMode, window: &mut Window, cx: &mut App) {
        Self::update(cx, |saved| saved.appearance = Some(mode));
        crate::theme::apply_theme(mode, window, cx);
    }

    pub(crate) fn glass_effect(cx: &App) -> bool {
        !Self::saved(cx).is_some_and(|saved| saved.opaque_background)
    }

    pub(crate) fn set_glass_effect(enabled: bool, cx: &mut App) {
        Self::update(cx, |saved| saved.opaque_background = !enabled);
    }

    pub(crate) fn language(cx: &App) -> Option<String> {
        Self::saved(cx).and_then(language).map(str::to_owned)
    }

    pub(crate) fn set_language(language: Option<&str>, window: &mut Window, cx: &mut App) {
        Self::update(cx, |saved| {
            saved.language = Some(language.unwrap_or("system").to_owned())
        });
        crate::settings::apply_locale(language);
        window.refresh();
    }

    pub(crate) fn sidebar_collapsed(cx: &App) -> bool {
        Self::saved(cx)
            .and_then(|saved| saved.sidebar_collapsed)
            .unwrap_or(false)
    }

    pub(crate) fn toggle_sidebar_collapsed(cx: &mut App) {
        let collapsed = !Self::sidebar_collapsed(cx);
        Self::update(cx, |saved| saved.sidebar_collapsed = Some(collapsed));
    }

    pub(crate) fn sidebar_layout(cx: &App) -> SidebarLayout {
        Self::saved(cx)
            .and_then(|saved| saved.sidebar_layout)
            .unwrap_or_default()
    }

    pub(crate) fn set_sidebar_layout(layout: SidebarLayout, cx: &mut App) {
        Self::update(cx, |saved| saved.sidebar_layout = Some(layout));
    }

    pub(crate) fn workspace(cx: &App) -> Option<WorkspacePreference> {
        Self::saved(cx)?.workspace.clone()
    }

    pub(crate) fn arrange_workspace(
        cx: &mut App,
        change: impl FnOnce(&mut Option<WorkspacePreference>),
    ) {
        Self::update(cx, |saved| change(&mut saved.workspace));
    }

    pub(crate) fn host_collapsed(host: &HostKey, cx: &App) -> bool {
        Self::saved(cx)
            .and_then(|saved| saved.workspace.as_ref())
            .is_some_and(|workspace| crate::workspace::collapsed(workspace, host.name()))
    }

    pub(crate) fn set_host_collapsed(host: &HostKey, collapsed: bool, cx: &mut App) {
        Self::arrange_workspace(cx, |workspace| {
            crate::workspace::set_collapsed(
                workspace.get_or_insert_with(Default::default),
                host,
                collapsed,
            )
        });
    }

    pub(crate) fn device_name(cx: &App) -> String {
        let this = cx
            .try_global::<Installed>()
            .map(|installed| installed.0.read(cx));
        this.and_then(|this| this.saved.device_name.clone())
            .or_else(|| Some(this?.client.as_ref()?.device_name()))
            .unwrap_or_else(|| tr_s!("app.name"))
    }

    pub(crate) fn device_name_overridden(cx: &App) -> bool {
        Self::saved(cx).is_some_and(|saved| saved.device_name.is_some())
    }

    pub(crate) fn set_device_name(name: Option<String>, cx: &mut App) {
        Self::update(cx, |saved| saved.device_name = name);
    }

    pub(crate) fn remote_attachment_limit_bytes(cx: &App) -> u64 {
        Self::remote_attachment_limit_mib(cx)
            .map_or(tcode_core::attachments::DEFAULT_REMOTE_BYTES, |mib| {
                u64::from(mib) * 1024 * 1024
            })
    }

    pub(crate) fn remote_attachment_limit_mib(cx: &App) -> Option<u32> {
        Self::saved(cx)?.remote_attachment_limit_mib
    }

    pub(crate) fn set_remote_attachment_limit_mib(limit: Option<u32>, cx: &mut App) {
        Self::update(cx, |saved| saved.remote_attachment_limit_mib = limit);
    }

    pub(crate) fn system_notifications(cx: &App) -> bool {
        Self::saved(cx).is_some_and(|saved| saved.system_notifications)
    }

    pub(crate) fn set_system_notifications(enabled: bool, cx: &mut App) {
        Self::update(cx, |saved| saved.system_notifications = enabled);
    }

    pub(crate) fn usage_spent_before_reset_hours(kind: UsageWindowKind, cx: &App) -> u32 {
        let saved = Self::saved(cx);
        match kind {
            UsageWindowKind::FiveHour => saved
                .and_then(|saved| saved.five_hour_usage_spent_before_reset_hours)
                .unwrap_or(1),
            UsageWindowKind::Weekly => saved
                .and_then(|saved| saved.weekly_usage_spent_before_reset_hours)
                .unwrap_or(5),
            UsageWindowKind::Other { .. } => 0,
        }
    }

    pub(crate) fn five_hour_usage_overridden(cx: &App) -> bool {
        Self::saved(cx)
            .is_some_and(|saved| saved.five_hour_usage_spent_before_reset_hours.is_some())
    }

    pub(crate) fn weekly_usage_overridden(cx: &App) -> bool {
        Self::saved(cx).is_some_and(|saved| saved.weekly_usage_spent_before_reset_hours.is_some())
    }

    pub(crate) fn set_five_hour_usage_spent_before_reset_hours(hours: Option<u32>, cx: &mut App) {
        Self::update(cx, |saved| {
            saved.five_hour_usage_spent_before_reset_hours = hours
        });
    }

    pub(crate) fn set_weekly_usage_spent_before_reset_hours(hours: Option<u32>, cx: &mut App) {
        Self::update(cx, |saved| {
            saved.weekly_usage_spent_before_reset_hours = hours
        });
    }

    pub(crate) fn usage_shows_remaining(cx: &App) -> bool {
        Self::saved(cx).is_some_and(|saved| saved.usage_shows_remaining)
    }

    pub(crate) fn set_usage_shows_remaining(remaining: bool, cx: &mut App) {
        Self::update(cx, |saved| saved.usage_shows_remaining = remaining);
    }

    pub(crate) fn tray(cx: &App) -> bool {
        Self::saved(cx).is_some_and(|saved| saved.tray)
    }

    pub(crate) fn set_tray(enabled: bool, cx: &mut App) {
        Self::update(cx, |saved| saved.tray = enabled);
    }

    pub(crate) fn start_in_tray(cx: &App) -> bool {
        Self::saved(cx).is_some_and(|saved| saved.start_in_tray)
    }

    pub(crate) fn set_start_in_tray(enabled: bool, cx: &mut App) {
        Self::update(cx, |saved| saved.start_in_tray = enabled);
    }

    pub(crate) fn model_dictation(cx: &App) -> bool {
        Self::saved(cx).is_some_and(|saved| saved.model_dictation)
    }

    pub(crate) fn set_model_dictation(enabled: bool, cx: &mut App) {
        Self::update(cx, |saved| saved.model_dictation = enabled);
    }

    pub(crate) fn send_recordings(cx: &App) -> Option<bool> {
        Self::saved(cx)?.send_recordings
    }

    pub(crate) fn set_send_recordings(send: bool, cx: &mut App) {
        Self::update(cx, |saved| saved.send_recordings = Some(send));
    }

    pub(crate) fn right_panel_width(cx: &App) -> Option<u32> {
        Self::saved(cx)?.right_panel_width
    }

    pub(crate) fn set_right_panel_width(width: Option<u32>, cx: &mut App) {
        if Self::right_panel_width(cx) != width {
            Self::update(cx, |saved| saved.right_panel_width = width);
        }
    }

    pub(crate) fn set_window(size: Option<(u32, u32)>, maximized: bool, cx: &mut App) {
        Self::update(cx, |saved| {
            if size.is_some() {
                saved.window_size = size;
            }
            saved.window_maximized = maximized;
        });
    }

    pub(crate) fn stack_note_collapsed(cx: &App) -> bool {
        Self::saved(cx)
            .and_then(|saved| saved.navigation.as_ref())
            .and_then(|navigation| navigation["stack_note_collapsed"].as_bool())
            .unwrap_or(false)
    }

    pub(crate) fn set_stack_note_collapsed(collapsed: bool, cx: &mut App) {
        Self::update(cx, |saved| {
            saved
                .navigation
                .get_or_insert_with(|| serde_json::json!({}))["stack_note_collapsed"] =
                serde_json::json!(collapsed);
        });
    }

    pub(crate) fn remote_zed_note_dismissed(cx: &App) -> bool {
        Self::saved(cx)
            .and_then(|saved| saved.navigation.as_ref())
            .and_then(|navigation| navigation["remote_zed_note_dismissed"].as_bool())
            .unwrap_or(false)
    }

    pub(crate) fn dismiss_remote_zed_note(cx: &mut App) {
        Self::update(cx, |saved| {
            saved
                .navigation
                .get_or_insert_with(|| serde_json::json!({}))["remote_zed_note_dismissed"] =
                serde_json::json!(true);
        });
    }

    pub(crate) fn usage_page(cx: &App) -> Option<serde_json::Value> {
        Self::saved(cx)?
            .navigation
            .as_ref()?
            .get("usage_page")
            .cloned()
    }

    pub(crate) fn set_usage_page(last: serde_json::Value, cx: &mut App) {
        Self::update(cx, |saved| {
            saved
                .navigation
                .get_or_insert_with(|| serde_json::json!({}))["usage_page"] = last;
        });
    }

    pub(crate) fn member_settings(key: &str, cx: &App) -> Option<serde_json::Value> {
        Self::saved(cx)?
            .navigation
            .as_ref()?
            .get("member_settings")?
            .get(key)
            .cloned()
    }

    pub(crate) fn set_member_settings(key: &str, settings: serde_json::Value, cx: &mut App) {
        Self::update(cx, |saved| {
            saved
                .navigation
                .get_or_insert_with(|| serde_json::json!({}))["member_settings"][key] = settings;
        });
    }

    pub(crate) fn navigation(cx: &App) -> Option<serde_json::Value> {
        Self::saved(cx)?.navigation.clone()
    }

    pub(crate) fn save_navigation(snapshot: serde_json::Value, cx: &mut App) {
        Self::update(cx, |saved| {
            let mut navigation = snapshot;
            for kept in [
                "member_settings",
                "stack_note_collapsed",
                "remote_zed_note_dismissed",
                "usage_page",
            ] {
                if let Some(value) = saved
                    .navigation
                    .as_ref()
                    .and_then(|navigation| navigation.get(kept))
                {
                    navigation[kept] = value.clone();
                }
            }
            saved.navigation = Some(navigation);
        });
    }

    pub(crate) fn restore_defaults(window: &mut Window, cx: &mut App) {
        Self::update(cx, |saved| {
            *saved = ClientPreferences {
                appearance: Some(ThemeMode::System),
                language: Some("system".into()),
                navigation: saved.navigation.take(),
                sidebar_collapsed: saved.sidebar_collapsed,
                sidebar_layout: saved.sidebar_layout.take(),
                window_size: saved.window_size,
                window_maximized: saved.window_maximized,
                workspace: saved.workspace.take(),
                ..ClientPreferences::default()
            };
        });
        crate::settings::apply_locale(None);
        crate::theme::apply_theme(ThemeMode::System, window, cx);
        window.refresh();
    }
}

pub(crate) fn language(preferences: &ClientPreferences) -> Option<&str> {
    preferences
        .language
        .as_deref()
        .filter(|language| *language != "system")
}
