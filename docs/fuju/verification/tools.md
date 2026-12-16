# MCP, terminals and preview

[Original behavior and acceptance steps](../tools-map.md) · [Environments and status definitions](README.md) · [Gallery](../../fuju-comparison/README.md)

### T01

**Live exercise** · Five MCP servers share one loopback listener. Computer Use is optional. Thread registrations support suspension, resumption and revocation with distinct errors.

On Debian I ran two Claude Code 2.1.346 processes against one host with a local model endpoint. One sent its turn through a paired iroh guest. Both listed five services on one listener. Removing the guest's Preview, Computer Use and remote Git grants returned 403 on precisely those three lists. Both other lists and all five lists for the local thread stayed accessible. Restoring the grants returned 200. After terminating the guest harness, all five of its registrations returned 401. The local agent finished normally. I checked 40 list responses, tool names and both client requests.

**Limits** · Loopback iroh and local model responses. This checks the registration lifecycle. It does not exercise native desktop input.

Implementation · [McpGateway.cs](../../../src/Host/Tools/Mcp/McpGateway.cs) · [McpBindings.cs](../../../src/Host/Tools/Mcp/McpBindings.cs) · [McpServer.cs](../../../src/Host/Tools/Mcp/McpServer.cs) · [SpacePolicy.cs](../../../src/Host/Remote/SpacePolicy.cs) · [ProviderLifecycle.cs](../../../src/Host/Sessions/ProviderLifecycle.cs)

Checks · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs) · [SpaceSessionTests.cs](../../../tests/Host/Remote/SpaceSessionTests.cs)

### T02

**Live exercise** · Provider and setting gates control registration and instruction delivery. Native Computer Use skips the duplicate service.

I ran Codex CLI 0.172.0-alpha.2 and Claude Code 2.1.346 against local model endpoints on Debian. I matched all tool names and six instruction blocks in each request to the host disclosure. Claude received 57 tools. Codex received 49, with no duplicate Computer Use. I disabled four services and launched each again. Both received exactly the five pull request tools and two instruction blocks. In three more launches I sent only the Preview endpoint to a local service returning HTTP 503. Codex, Claude and pi each finished a turn with the remaining 37 names, omitting all 12 Preview tools. pi also reported the failed server in a warning.

**Limits** · The 503 was deliberate and used a test endpoint injected into the provider launch. The harness processes and other MCP connections were real. The local model returned scripted replies.

Implementation · [McpGateway.cs](../../../src/Host/Tools/Mcp/McpGateway.cs) · [McpBindings.cs](../../../src/Host/Tools/Mcp/McpBindings.cs) · [McpServer.cs](../../../src/Host/Tools/Mcp/McpServer.cs) · [ProviderCapabilities.cs](../../../src/Host/Providers/ProviderCapabilities.cs) · [CodexSession.cs](../../../src/Host/Providers/CodexSession.cs) · [AcpSession.cs](../../../src/Host/Providers/AcpSession.cs) · [PiEvents.cs](../../../src/Host/Providers/PiEvents.cs)

Checks · [McpTests.cs](../../../tests/Host/Tools/McpTests.cs)
