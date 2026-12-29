use tcode_services::disk_usage::{self, Account};

use super::providers::launch_env_for_profile;
use super::*;

impl AppState {
    pub(super) fn disk_usage_subscribed(&mut self, cx: &mut HostCx) {
        if self.disk_usage.last.is_none() {
            self.measure_disk_usage(cx);
        }
    }

    pub(crate) fn measure_disk_usage(&mut self, cx: &mut HostCx) {
        if self.disk_usage.measuring {
            return;
        }
        self.disk_usage.measuring = true;
        self.emit_disk_usage(cx);
        let settings = self.settings.clone();
        let secrets = self.settings_store.clone();
        let data_dir = self.store.root().to_path_buf();
        let measured = cx.unblock(move || {
            let accounts = ProviderKind::NATIVE
                .into_iter()
                .flat_map(|kind| settings.profiles_for_kind(kind))
                .map(|profile| {
                    let launch_env = account_env(&settings, &secrets, profile.kind, &profile.id)?;
                    Ok(Account {
                        provider: profile.kind,
                        dirs: disk_usage::state_dirs(profile.kind, &launch_env),
                        profile_id: profile.id,
                    })
                })
                .collect::<std::io::Result<Vec<Account>>>()?;
            std::io::Result::Ok(disk_usage::measure(&data_dir, &accounts))
        });
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let measured = measured.await;
            host_cx.enqueue(move |state, cx| {
                state.disk_usage.measuring = false;
                match measured {
                    Ok(usage) => state.disk_usage.last = Some(usage),
                    Err(error) => state.report_error(RuntimeError::External(error.to_string()), cx),
                }
                state.emit_disk_usage(cx);
            });
        });
    }

    fn emit_disk_usage(&self, cx: &mut HostCx) {
        cx.emit_domain(
            Topic::DiskUsage,
            ServerEvent::DiskUsageReplaced(self.disk_usage.clone()),
        );
    }
}

pub(super) fn account_env(
    settings: &Settings,
    secrets: &SettingsStore,
    provider: ProviderKind,
    profile_id: &str,
) -> std::io::Result<LaunchEnv> {
    Ok(launch_env_for_profile(
        settings,
        profile_id,
        secrets.profile_secrets(&Settings::harness_secret_id(provider))?,
        secrets.profile_secrets(profile_id)?,
    ))
}
