use super::orchestrate::{McpSlot, TokenRegistry};
use super::*;
use tcode_protocol::TcodePluginStatus;

pub(in crate::app) mod terminal;
mod visualize;

pub(in crate::app) struct HostPlugin {
    pub id: &'static str,
    pub tools: Tools,
}

pub(in crate::app) struct Tools {
    pub server: &'static str,
    pub instructions: &'static str,
    pub descriptions: fn() -> Vec<(String, String)>,
    pub mount: fn(&mut mcp_host::Host) -> Mounted,
}

type Calls = Box<dyn FnOnce(&mut AppState, &mut HostCx) + Send>;
type Tokens = Box<dyn TokenRegistry + Send + Sync>;

pub(in crate::app) struct Mounted {
    pub url: String,
    pub tokens: Tokens,
    pub offered: mcp_host::Offered,
    pub calls: Option<Calls>,
}

pub(in crate::app) const PLUGINS: [HostPlugin; 2] = [visualize::PLUGIN, terminal::PLUGIN];

pub struct PluginSlot {
    id: &'static str,
    slot: McpSlot<Tokens>,
    offered: mcp_host::Offered,
    calls: Option<Calls>,
}

pub(crate) fn mount_all(host: &mut mcp_host::Host) -> Vec<PluginSlot> {
    PLUGINS
        .iter()
        .map(|plugin| {
            let server = (plugin.tools.mount)(host);
            let mut slot = McpSlot::default();
            slot.attach(server.url, server.tokens);
            PluginSlot {
                id: plugin.id,
                slot,
                offered: server.offered,
                calls: server.calls,
            }
        })
        .collect()
}

impl AppState {
    pub(crate) fn attach_tcode_plugins(&mut self, mounted: Vec<PluginSlot>) {
        self.mcp.plugins = mounted;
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
            .filter(|plugin| {
                self.settings.tcode_plugin_enabled(plugin.id)
                    && self.mcp.plugins.iter().any(|slot| slot.id == plugin.id)
                    && meta.provider.caps().mcp_servers
            })
            .map(|plugin| (plugin.id, plugin.tools))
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
            .map(|plugin| (plugin.tools.server, plugin.tools.instructions))
            .collect()
    }

    pub(in crate::app) fn revoke_tcode_plugins(&mut self, session_id: &str) {
        for plugin in &mut self.mcp.plugins {
            plugin.slot.revoke(session_id);
        }
    }
}
