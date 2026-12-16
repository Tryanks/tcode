# MCP, terminals and preview

[Original behavior and acceptance steps](../tools-map.md) · [Environments and status definitions](README.md) · [Gallery](../../fuju-comparison/README.md)

### T01

**Live exercise** · Five MCP servers share one loopback listener. Computer Use is optional. Thread registrations support suspension, resumption and revocation with distinct errors.

On Debian I ran two Claude Code 2.1.346 processes against one host with a local model endpoint. One sent its turn through a paired iroh guest. Both listed five services on one listener. Removing the guest's Preview, Computer Use and remote Git grants returned 403 on precisely those three lists. Both other lists and all five lists for the local thread stayed accessible. Restoring the grants returned 200. After terminating the guest harness, all five of its registrations returned 401. The local agent finished normally. I checked 40 list responses, tool names and both client requests.

**Limits** · Loopback iroh and local model responses. This checks the registration lifecycle. It does not exercise native desktop input.

Implementation · [McpGateway.cs](../../../src/Host/Tools/Mcp/McpGateway.cs) · [McpBindings.cs](../../../src/Host/Tools/Mcp/McpBindings.cs) · [McpServer.cs](../../../src/Host/Tools/Mcp/McpServer.cs) · [SpacePolicy.cs](../../../src/Host/Remote/SpacePolicy.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs)

Checks · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs) · [SpaceSessionTests.cs](../../../tests/Host/Remote/SpaceSessionTests.cs)
