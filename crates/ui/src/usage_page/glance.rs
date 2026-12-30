use super::*;
use std::collections::HashMap;
use tcode_core::usage::UsageWindow;

const REREAD_AFTER_SECS: u64 = 10 * 60;
const STALE_AFTER_SECS: u64 = 30 * 60;

pub(crate) struct UsageGlance {
    window_state: Entity<WindowState>,
    hosts: Vec<Entity<WorkspaceStore>>,
    asked_at: HashMap<HostKey, u64>,
    _device: Subscription,
    _hosts: Vec<Subscription>,
}

struct Reading {
    host: HostKey,
    window: UsageWindow,
    stale: bool,
}

impl UsageGlance {
    pub(crate) fn new(window_state: Entity<WindowState>, cx: &mut Context<Self>) -> Self {
        let device = DevicePreferences::entity(cx);
        Self {
            window_state,
            hosts: Vec::new(),
            asked_at: HashMap::new(),
            _device: cx.observe(&device, |_, _, cx| cx.notify()),
            _hosts: Vec::new(),
        }
    }

    pub(crate) fn set_hosts(&mut self, hosts: Vec<Entity<WorkspaceStore>>, cx: &mut Context<Self>) {
        if self.hosts == hosts {
            return;
        }
        self._hosts = hosts
            .iter()
            .map(|store| {
                observe_store_topics(
                    store,
                    &[TopicKind::Providers, TopicKind::Settings, TopicKind::Scope],
                    cx,
                )
            })
            .collect();
        self.hosts = hosts;
        cx.notify();
    }

    fn reread_old_limits(&mut self, cx: &mut Context<Self>) {
        for store in &self.hosts {
            let host = store.read(cx);
            if !host.can_manage_host() || crate::sidebar::host_down(host) {
                continue;
            }
            let profiles = account_profiles(host);
            if profiles.is_empty() {
                continue;
            }
            let now = host.host_now_secs(cx);
            let read_at = profiles
                .iter()
                .filter_map(|profile| Some(host.provider_usage(&profile.id)?.fetched_at))
                .min()
                .unwrap_or_default();
            let asked_at = self.asked_at.get(&host.host_key()).copied();
            if now.saturating_sub(read_at.max(asked_at.unwrap_or_default())) < REREAD_AFTER_SECS {
                continue;
            }
            self.asked_at.insert(host.host_key(), now);
            store.update(cx, |store, _| store.refresh_provider_usage());
        }
    }

    fn tightest(&self, cx: &App) -> Option<Reading> {
        self.hosts
            .iter()
            .map(|store| store.read(cx))
            .filter(|host| !crate::sidebar::host_down(host))
            .flat_map(|host| {
                let now = host.host_now_secs(cx);
                account_profiles(host)
                    .into_iter()
                    .filter_map(|profile| host.provider_usage(&profile.id))
                    .flat_map(move |usage| {
                        let stale = usage.error.is_some()
                            || now.saturating_sub(usage.fetched_at) >= STALE_AFTER_SECS;
                        usage
                            .windows
                            .into_iter()
                            .filter(move |window| window.resets_at.is_none_or(|at| at > now))
                            .map(move |window| Reading {
                                host: host.host_key(),
                                window,
                                stale,
                            })
                    })
            })
            .max_by(|a, b| a.window.used_percent.total_cmp(&b.window.used_percent))
    }
}

impl Render for UsageGlance {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::time::redraw_each_minute("usage-glance-clock", window, cx);
        self.reread_old_limits(cx);
        let Some(Reading {
            host,
            window: limit,
            stale,
        }) = self.tightest(cx)
        else {
            return crate::material::toolbar_icon_button(
                "compact-usage",
                IconName::ChartPie,
                t!("title"),
                true,
            )
            .dbg("compact-usage")
            .click(cx, |this, _, _, cx| {
                this.window_state
                    .update(cx, |state, cx| state.open_usage(cx));
            });
        };
        let label = format!(
            "{} · {} · {}",
            ts!("title"),
            crate::usage::window_label(&limit),
            crate::usage::amount_label(&limit, cx)
        );
        Button::new_dbg("compact-usage")
            .ghost()
            .aria_tooltip(label)
            .with_size(px(crate::material::TOUCH_TARGET))
            .square()
            .touch(true)
            .child(crate::usage::window_ring(&limit, stale, cx))
            .click(cx, move |this, _, _, cx| {
                this.window_state
                    .update(cx, |state, cx| state.open_usage_on(host.clone(), cx));
            })
    }
}
