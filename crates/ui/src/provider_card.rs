use crate::scene::Activation;
use crate::ui_prelude::*;
use crate::{
    harness_dialog::HarnessId, harness_dialog::describe, harness_dialog::harness_name,
    harness_dialog::harness_profiles, harness_dialog::set_harness_enabled,
    provider_status::ProviderSnapshot, store::WorkspaceStore, widgets::switch::Switch,
};
use agent::ProviderKind;
use tcode_core::provider_status::{AuthStatus, ProviderProbeDiagnostic, ProviderStatusKind};
use tcode_core::settings::{ResolvedProfile, builtin_provider_color};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trouble {
    NotInstalled,
    Failed,
    SignedOut,
    NeedsAttention,
    Outdated,
}

pub(crate) fn row_summary(
    harness: &HarnessId,
    profiles: &[(ResolvedProfile, Option<ProviderSnapshot>)],
    enabled: bool,
) -> (String, Option<Trouble>) {
    if matches!(harness, HarnessId::Acp(_)) {
        let line = if enabled {
            "ACP".to_owned()
        } else {
            tr_s!("providers.status.disabled")
        };
        return (line, None);
    }
    let builtin = profiles.first().and_then(|(_, snapshot)| snapshot.as_ref());
    let Some(builtin) = builtin.filter(|snapshot| !snapshot.checking && snapshot.status.is_some())
    else {
        return (tr_s!("providers.status.checking"), None);
    };
    let trouble = if !builtin.installed {
        Some(Trouble::NotInstalled)
    } else if builtin.diagnostic == Some(ProviderProbeDiagnostic::FailedCli) {
        Some(Trouble::Failed)
    } else {
        profiles
            .iter()
            .filter_map(|(_, snapshot)| snapshot.as_ref())
            .find_map(|snapshot| match (snapshot.diagnostic, snapshot.status) {
                (Some(ProviderProbeDiagnostic::Unauthenticated), _) => Some(Trouble::SignedOut),
                (
                    Some(
                        ProviderProbeDiagnostic::MissingApiKey
                        | ProviderProbeDiagnostic::SharedCredentials
                        | ProviderProbeDiagnostic::IndeterminateAuth,
                    ),
                    _,
                )
                | (_, Some(ProviderStatusKind::Warning | ProviderStatusKind::Error)) => {
                    Some(Trouble::NeedsAttention)
                }
                _ => None,
            })
            .or_else(|| {
                builtin
                    .supported_from
                    .is_some()
                    .then_some(Trouble::Outdated)
            })
    };
    let line = if !enabled {
        tr_s!("providers.status.disabled")
    } else if profiles.len() > 1 {
        let key = if profiles
            .iter()
            .any(|(profile, _)| profile.is_endpoint_profile())
        {
            "providers.harness.profile_count"
        } else {
            "providers.harness.account_count"
        };
        tr_s!(key, count = profiles.len())
    } else {
        builtin
            .auth
            .as_ref()
            .filter(|auth| auth.status == AuthStatus::Authenticated)
            .and_then(|auth| auth.label.clone())
            .unwrap_or_default()
    };
    (line, trouble)
}

pub(crate) fn harness_row(
    store: &Model<WorkspaceStore>,
    harness: &HarnessId,
    on_open: impl Fn(&Activation, &mut Surface, &mut ClientUi) + 'static,
    cx: &ClientUi,
) -> Widget {
    let state = store.read(cx);
    let name = harness_name(state, harness);
    let profiles: Vec<(ResolvedProfile, Option<ProviderSnapshot>)> =
        harness_profiles(state, harness)
            .into_iter()
            .map(|profile| {
                let snapshot = state.provider_profile_snapshot(&profile.id);
                (profile, snapshot)
            })
            .collect();
    let (enabled, version, update) = match harness {
        HarnessId::Native(kind) => {
            let versions = state.provider_version_status(*kind);
            (
                profiles.iter().any(|(profile, _)| profile.settings.enabled),
                profiles
                    .first()
                    .and_then(|(_, snapshot)| snapshot.as_ref()?.version.clone())
                    .or_else(|| versions.as_ref().and_then(|v| v.installed.clone())),
                versions.is_some_and(|v| v.update_available),
            )
        }
        HarnessId::Acp(id) => {
            let agent = state.installed_acp_agent(id);
            (
                agent.as_ref().is_some_and(|agent| agent.enabled),
                agent.map(|agent| agent.version).filter(|v| !v.is_empty()),
                describe(state, harness)
                    .is_some_and(|description| description.registry_update.is_some()),
            )
        }
    };
    let (line, trouble) = row_summary(harness, &profiles, enabled);
    let glyph = provider_glyph(harness.kind());
    let key = harness.key();
    let chip = trouble.map(|trouble| {
        use crate::material::StatusTone;
        let (label, tone) = match trouble {
            Trouble::NotInstalled => ("providers.harness.not_installed", StatusTone::Danger),
            Trouble::Failed => ("providers.harness.failed", StatusTone::Danger),
            Trouble::SignedOut => ("providers.harness.signed_out", StatusTone::Warning),
            Trouble::NeedsAttention => ("providers.status.needs_attention", StatusTone::Warning),
            Trouble::Outdated => ("providers.harness.outdated", StatusTone::Warning),
        };
        crate::material::status_chip(tone, tr!(label), cx).fixed()
    });
    let store = store.clone();
    let toggled = harness.clone();
    let body = kids!(crate::material::accessible_clickable(
        hstack(),
        ss!("harness-row-{key}"),
        fuju::Role::Button,
        tr!("providers.configure", name = name.clone()),
        cx,
    )
    .test_id(clone_move!(key => move || format!("harness-row-{key}")))
    .grow_min()
    .gap(12.0)
    .items_center()
    .pointer(), block().fixed().text_body(false, cx).child(glyph), kids!(vstack()
            .grow_min()
            .gap(2.0), kids!(hstack()
                    .min_width(0.0)
                    .gap(8.0)
                    .items_center(), block()
                            .clip_min()
                            .text_title(cx)
                            .child(fade_text(name.clone())), ..version.map(|version| {
                        block()
                            .fixed()
                            .text_meta_mono(false, cx)
                            .child(format!("v{}", version.trim_start_matches('v')))
                    })), if !line.is_empty() => block()
                        .clip_min()
                        .text_secondary(false, cx)
                        .child(fade_text(line))), ..chip, if update => block()
                .id(ss!("harness-update-{key}"))
                .fixed()
                .child(
                    Icon::empty()
                        .path("icons/download.svg")
                        .ink(cx.theme().info_foreground),
                )
                .with_text_tooltip(tr!("providers.update_title")))
    .on_activate(on_open);
    kids!(
        crate::material::group_row(cx),
        body,
        Switch::new(ss!("harness-enable-{key}"))
            .checked(enabled)
            .tooltip(tr!("providers.enable", name = name))
            .on_activate(move |checked: &bool, _, cx| {
                set_harness_enabled(&store, &toggled, *checked, cx)
            })
    )
    .widget()
}

pub fn provider_glyph(provider: ProviderKind) -> Icon {
    let (path, tint) = match provider {
        ProviderKind::ClaudeCode => ("icons/claude.svg", builtin_provider_color(provider)),
        ProviderKind::Codex => ("icons/openai.svg", None),
        ProviderKind::Pi => ("icons/pi.svg", None),
        ProviderKind::OpenCode => ("icons/opencode.svg", None),
        ProviderKind::Cursor => ("icons/cursor.svg", None),
        ProviderKind::Grok => ("icons/grok.svg", None),
        ProviderKind::Antigravity => ("icons/antigravity.svg", None),
        ProviderKind::Acp => ("icons/box.svg", None),
    };
    Icon::empty()
        .path(path)
        .when_some(tint, |icon, tint| icon.ink(fuju::Color::hex(tint)))
}

pub fn profile_glyph(
    store: &WorkspaceStore,
    provider: ProviderKind,
    profile_id: Option<&str>,
) -> Icon {
    if provider == ProviderKind::Acp {
        return provider_glyph(provider);
    }
    let profile_id =
        profile_id.unwrap_or_else(|| tcode_core::settings::Settings::builtin_profile_id(provider));
    provider_glyph(provider).ink(fuju::Color::hex(store.provider_profile_color(profile_id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tcode_core::provider_status::ProviderAuth;

    #[test]
    fn an_older_cli_marks_its_row_unless_something_else_is_wrong() {
        let settings = tcode_core::settings::Settings::default();
        let profile = settings
            .resolved_profile(tcode_core::settings::Settings::builtin_profile_id(
                ProviderKind::Codex,
            ))
            .unwrap();
        let probed = |auth: AuthStatus| ProviderSnapshot {
            checked_at: Some(1),
            installed: true,
            version: Some("0.140.2".into()),
            status: Some(ProviderStatusKind::Ready),
            auth: Some(ProviderAuth {
                status: auth,
                label: None,
                email: None,
            }),
            supported_from: Some("0.148.0".into()),
            ..ProviderSnapshot::default()
        };
        let trouble = |snapshot: ProviderSnapshot| {
            row_summary(
                &HarnessId::Native(ProviderKind::Codex),
                &[(profile.clone(), Some(snapshot))],
                true,
            )
            .1
        };
        assert_eq!(
            trouble(probed(AuthStatus::Authenticated)),
            Some(Trouble::Outdated)
        );
        assert_eq!(
            trouble(ProviderSnapshot {
                diagnostic: Some(ProviderProbeDiagnostic::Unauthenticated),
                ..probed(AuthStatus::Unauthenticated)
            }),
            Some(Trouble::SignedOut)
        );
    }
}
