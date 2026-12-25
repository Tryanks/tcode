use super::orchestrate::{McpSlot, TokenRegistry};
use super::*;
use tcode_protocol::{BackgroundTaskStatus, TcodePluginStatus};

pub(in crate::app) mod terminal;
mod visualize;

pub(in crate::app) struct HostPlugin {
    pub id: &'static str,
    pub tools: Option<Tools>,
    pub held: Option<Held>,
    pub thread_ended: Option<fn(&mut AppState, &str, &mut HostCx)>,
}

pub(in crate::app) struct Tools {
    pub server: &'static str,
    pub instructions: &'static str,
    pub descriptions: fn() -> Vec<(String, String)>,
    pub mount: fn(&mut mcp_host::Host) -> Mounted,
}

type Calls = Box<dyn FnOnce(&mut AppState, &mut HostCx) + Send>;
type Tokens = Box<dyn TokenRegistry + Send + Sync>;

pub struct Mounted {
    pub(in crate::app) id: &'static str,
    pub(in crate::app) url: String,
    pub(in crate::app) tokens: Tokens,
    pub(in crate::app) offered: mcp_host::Offered,
    pub(in crate::app) calls: Option<Calls>,
}

pub(in crate::app) struct Held {
    pub count: fn(&SessionMeta) -> usize,
    pub rows: fn(&AppState, &SessionMeta) -> Vec<BackgroundTaskStatus>,
    pub stop: fn(&mut AppState, &str, Option<&str>, &HostCx) -> bool,
}

pub(in crate::app) const PLUGINS: [HostPlugin; 2] = [visualize::PLUGIN, terminal::PLUGIN];

pub(in crate::app) struct PluginSlot {
    id: &'static str,
    slot: McpSlot<Tokens>,
    offered: mcp_host::Offered,
    calls: Option<Calls>,
}

pub(crate) fn mount_all(host: &mut mcp_host::Host) -> Vec<Mounted> {
    PLUGINS
        .iter()
        .filter_map(|plugin| plugin.tools.as_ref())
        .map(|tools| (tools.mount)(host))
        .collect()
}

impl ActiveSession {
    pub(in crate::app) fn held_work(&self) -> usize {
        held().map(|held| (held.count)(&self.meta)).sum()
    }
}

fn held() -> impl Iterator<Item = Held> {
    PLUGINS.into_iter().filter_map(|plugin| plugin.held)
}

impl AppState {
    pub(in crate::app) fn held_rows(&self, meta: &SessionMeta) -> Vec<BackgroundTaskStatus> {
        held().flat_map(|held| (held.rows)(self, meta)).collect()
    }

    pub(in crate::app) fn stop_held_work(
        &mut self,
        thread_id: &str,
        task_id: Option<&str>,
        cx: &HostCx,
    ) -> bool {
        let mut stopped = false;
        for held in held() {
            stopped |= (held.stop)(self, thread_id, task_id, cx);
        }
        stopped
    }

    pub(in crate::app) fn end_held_work(&mut self, thread_id: &str, cx: &mut HostCx) {
        for ended in PLUGINS.into_iter().filter_map(|plugin| plugin.thread_ended) {
            ended(self, thread_id, cx);
        }
    }

    pub(crate) fn attach_tcode_plugins(&mut self, mounted: Vec<Mounted>) {
        for server in mounted {
            let mut slot = McpSlot::default();
            slot.attach(server.url, server.tokens);
            self.mcp.plugins.push(PluginSlot {
                id: server.id,
                slot,
                offered: server.offered,
                calls: server.calls,
            });
        }
        self.refresh_tcode_plugins_offered();
    }

    pub(in crate::app) fn start_tcode_plugin_calls(&mut self, cx: &mut HostCx) {
        let calls: Vec<Calls> = self
            .mcp
            .plugins
            .iter_mut()
            .filter_map(|slot| slot.calls.take())
            .collect();
        for start in calls {
            start(self, cx);
        }
    }

    pub(in crate::app) fn tcode_plugin_states(&self) -> Vec<TcodePluginStatus> {
        PLUGINS
            .iter()
            .map(|plugin| TcodePluginStatus {
                id: plugin.id.to_owned(),
                on: self.settings.tcode_plugin_enabled(plugin.id),
            })
            .collect()
    }

    pub(in crate::app) fn tcode_plugin_offered(&self, id: &str, meta: &SessionMeta) -> bool {
        self.settings.tcode_plugin_enabled(id)
            && self
                .mcp
                .plugins
                .iter()
                .any(|plugin| plugin.id == id && plugin.slot.url.is_some())
            && meta.provider.caps().mcp_servers
    }

    pub(in crate::app) fn refresh_tcode_plugins_offered(&self) {
        for plugin in &self.mcp.plugins {
            plugin
                .offered
                .set(self.settings.tcode_plugin_enabled(plugin.id));
        }
    }

    pub(in crate::app) fn register_tcode_plugins(
        &mut self,
        meta: &SessionMeta,
    ) -> Vec<agent::McpRegistration> {
        self.offered_tcode_plugin_tools(meta)
            .into_iter()
            .filter_map(|(id, tools)| {
                self.mcp
                    .plugins
                    .iter_mut()
                    .find(|plugin| plugin.id == id)?
                    .slot
                    .register(tools.server, &meta.id)
            })
            .collect()
    }

    pub(in crate::app) fn offered_tcode_plugin_tools(
        &self,
        meta: &SessionMeta,
    ) -> Vec<(&'static str, Tools)> {
        PLUGINS
            .into_iter()
            .filter(|plugin| self.tcode_plugin_offered(plugin.id, meta))
            .filter_map(|plugin| Some((plugin.id, plugin.tools?)))
            .collect()
    }

    pub(in crate::app) fn registered_tcode_plugin_instructions(
        &self,
        session_id: &str,
    ) -> Vec<(&'static str, &'static str)> {
        PLUGINS
            .into_iter()
            .filter(|plugin| {
                self.mcp.plugins.iter().any(|slot| {
                    slot.id == plugin.id && slot.slot.registrations.contains_key(session_id)
                })
            })
            .filter_map(|plugin| plugin.tools)
            .map(|tools| (tools.server, tools.instructions))
            .collect()
    }

    pub(in crate::app) fn revoke_tcode_plugins(&mut self, session_id: &str) {
        for plugin in &mut self.mcp.plugins {
            plugin.slot.revoke(session_id);
        }
    }
}
