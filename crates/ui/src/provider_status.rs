use crate::ui_prelude::*;
pub use tcode_core::provider_status::ProviderSnapshot;
use tcode_core::provider_status::{AuthStatus, ProviderAuth, ProviderProbeDiagnostic};
use tcode_protocol::HarnessDescription;

pub fn signed_in_account(snapshot: &ProviderSnapshot) -> Option<&ProviderAuth> {
    snapshot.auth.as_ref().filter(|auth| {
        auth.status == AuthStatus::Authenticated
            && auth
                .email
                .as_deref()
                .is_some_and(|email| !email.trim().is_empty())
    })
}

pub fn redact_email(email: &str) -> String {
    let Some((local, domain)) = email.split_once('@') else {
        return "•".repeat(email.chars().count().max(1));
    };
    let head: String = local.chars().take(1).collect();
    let local_mask = "•".repeat(local.chars().count().saturating_sub(1).max(1));
    let domain_mask = match domain.rsplit_once('.') {
        Some((name, tld)) => format!("{}.{tld}", "•".repeat(name.chars().count().max(1))),
        None => "•".repeat(domain.chars().count().max(1)),
    };
    format!("{head}{local_mask}@{domain_mask}")
}

pub fn outdated_detail(name: &str, snapshot: &ProviderSnapshot) -> Option<String> {
    let supported = snapshot.supported_from.as_deref()?;
    Some(tr_s!(
        "providers.harness.outdated_detail",
        name = name,
        version = snapshot.version.as_deref().unwrap_or_default(),
        supported = supported
    ))
}

pub fn snapshot_detail(description: &HarnessDescription, snapshot: &ProviderSnapshot) -> String {
    if let Some(message) = snapshot
        .message
        .as_deref()
        .map(str::trim)
        .filter(|message| !message.is_empty())
    {
        return message.to_owned();
    }
    let binary = description.binary_name.clone().unwrap_or_default();
    let t = |key: &str| tr_s!(key);
    match snapshot.diagnostic {
        Some(ProviderProbeDiagnostic::MissingCli) => {
            tr_s!("providers.probe.missing", binary = binary)
        }
        Some(ProviderProbeDiagnostic::FailedCli) => {
            tr_s!("providers.probe.failed_run", binary = binary)
        }
        Some(ProviderProbeDiagnostic::Unauthenticated) if description.account_login => {
            t("providers.probe.signed_out_here")
        }
        Some(ProviderProbeDiagnostic::Unauthenticated) => match &description.sign_in_command {
            Some(command) => {
                tr_s!("providers.probe.signed_out_command", command = command)
            }
            None => tr_s!("providers.probe.signed_out_provider", binary = binary),
        },
        Some(ProviderProbeDiagnostic::IndeterminateAuth) => {
            tr_s!("providers.probe.indeterminate_auth", binary = binary)
        }
        Some(ProviderProbeDiagnostic::SharedCredentials) => {
            t("providers.status.shared_credentials")
        }
        Some(ProviderProbeDiagnostic::MissingApiKey) => tr_s!(
            "providers.probe.missing_key",
            variable = description
                .endpoint
                .as_ref()
                .map(|endpoint| endpoint.key_env.clone())
                .unwrap_or_default()
        ),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_details_follow_the_harness_description() {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        crate::set_locale(crate::LANGUAGE_ENGLISH);
        let failed = ProviderSnapshot {
            diagnostic: Some(ProviderProbeDiagnostic::FailedCli),
            message: Some(" exit status: 1: Error: Cannot find module ".into()),
            ..ProviderSnapshot::default()
        };
        assert_eq!(
            snapshot_detail(
                &HarnessDescription::native(agent::ProviderKind::Pi),
                &failed
            ),
            "exit status: 1: Error: Cannot find module",
            "what the CLI printed is shown as it printed it"
        );
    }

    #[test]
    fn redacts_email_but_keeps_shape() {
        for (email, expected) in [
            ("developer@example.com", "d••••••••@•••••••.com"),
            ("张三@例子.com", "张•@••.com"),
            ("a@localhost", "a•@•••••••••"),
            ("@", "•@•"),
            ("invalid", "•••••••"),
            ("", "•"),
        ] {
            assert_eq!(redact_email(email), expected, "{email}");
        }
    }
}
