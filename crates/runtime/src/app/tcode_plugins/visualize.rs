use super::{HostPlugin, Mounted, Tools};
use tcode_core::plugin::VISUALIZE;

pub(super) const PLUGIN: HostPlugin = HostPlugin {
    id: VISUALIZE,
    tools: Some(Tools {
        server: agent::McpRegistration::SERVER_NAME_VISUALIZE,
        instructions: visualize_mcp::INSTRUCTIONS,
        descriptions: visualize_mcp::tool_descriptions,
        mount,
    }),
    held: None,
    thread_ended: None,
};

fn mount(host: &mut mcp_host::Host) -> Mounted {
    let server = visualize_mcp::start(host);
    Mounted {
        id: VISUALIZE,
        url: server.url,
        tokens: Box::new(server.tokens),
        offered: server.offered,
        calls: None,
    }
}
