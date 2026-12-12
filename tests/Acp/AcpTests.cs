using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Tests;

[TestClass]
public sealed class AcpTests
{
    private static JsonNode[] Messages(StringWriter input) => input.ToString()
        .Split('\n', StringSplitOptions.RemoveEmptyEntries)
        .Select(line => JsonNode.Parse(line)!).ToArray();

    [TestMethod]
    public async Task ResumeLoadsHistoryWithoutReplayingItAndPreservesNewDeltas()
    {
        using var output = new StringReader("""
            {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"resume":{}},"loadSession":true}}}
            {"jsonrpc":"2.0","id":2,"error":{"code":-32601,"message":"Not supported"}}
            {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"saved","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Past reply"}}}}
            {"jsonrpc":"2.0","id":3,"result":{"configOptions":[{"id":"engine","category":"model","currentValue":"small"}]}}
            {"jsonrpc":"2.0","id":4,"result":{"configOptions":[]}}
            {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"saved","update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"checking"}}}}
            {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"other","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Not ours"}}}}
            {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"saved","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}}}
            {"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"saved","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":" two"}}}}
            {"jsonrpc":"2.0","id":5,"result":{"stopReason":"end_turn"}}
            """);
        using var input = new StringWriter();
        var request = new AgentRequest(Harness.Acp, ".", "line\nnumber two", "saved", "large");
        var client = new AcpSession(output, input, (_, _) => throw new AssertFailedException());
        var events = await client.Run(request, CancellationToken.None).ToArrayAsync();

        var messages = Messages(input);
        CollectionAssert.AreEqual(new[] { "initialize", "session/resume", "session/load", "session/set_config_option", "session/prompt" },
            messages.Select(x => (string?)x["method"]).ToArray());
        Assert.AreEqual("saved", (string?)messages[2]["params"]?["sessionId"]);
        Assert.AreEqual("engine", (string?)messages[3]["params"]?["configId"]);
        Assert.AreEqual("large", (string?)messages[3]["params"]?["value"]);
        Assert.AreEqual(request.Prompt, (string?)messages[4]["params"]?["prompt"]?[0]?["text"]);
        CollectionAssert.AreEqual(new[] {
            new AgentEvent(EventKind.Session, "saved"), new AgentEvent(EventKind.Thinking, "checking"),
            new AgentEvent(EventKind.Text, "ok"), new AgentEvent(EventKind.Text, " two")
        }, events);
    }

    [DataRow(true, "run")]
    [DataRow(false, "skip")]
    [TestMethod]
    public async Task PermissionUsesOnlyOneShotDecisionsAndPreservesRequestId(bool accept, string expected)
    {
        using var output = new StringReader("""
            {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}
            {"jsonrpc":"2.0","id":2,"result":{"sessionId":"s"}}
            {"jsonrpc":"2.0","id":"p1","method":"session/request_permission","params":{"sessionId":"s","toolCall":{"title":"Run test","rawInput":{"command":"dotnet test"}},"options":[{"kind":"allow_always","optionId":"forever"},{"kind":"allow_once","optionId":"run"},{"kind":"reject_once","optionId":"skip"}]}}
            {"jsonrpc":"2.0","id":0,"method":"session/request_permission","params":{"sessionId":"s","toolCall":{"title":"Read files"},"options":[{"kind":"allow_always","optionId":"forever"}]}}
            {"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}
            """);
        using var input = new StringWriter();
        var prompts = new List<string>();
        var client = new AcpSession(output, input, (description, _) =>
        {
            prompts.Add(description);
            return Task.FromResult(accept);
        });

        await client.Run(new AgentRequest(Harness.Grok, ".", "check"), CancellationToken.None).ToArrayAsync();
        var replies = Messages(input);
        Assert.Contains("dotnet test", prompts.Single());
        Assert.AreEqual("p1", (string?)replies[3]["id"]);
        Assert.AreEqual(expected, (string?)replies[3]["result"]?["outcome"]?["optionId"]);
        Assert.AreEqual(0, (int?)replies[4]["id"]);
        Assert.AreEqual("cancelled", (string?)replies[4]["result"]?["outcome"]?["outcome"]);
    }

    [TestMethod]
    public async Task CancellingPendingApprovalInterruptsTheAgentWithoutGrantingPermission()
    {
        using var output = new StringReader("""
            {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}
            {"jsonrpc":"2.0","id":2,"error":{"code":-32000,"message":"Authentication required"}}
            {"jsonrpc":"2.0","id":3,"result":{}}
            {"jsonrpc":"2.0","id":4,"result":{"sessionId":"opened"}}
            {"jsonrpc":"2.0","id":9,"method":"session/request_permission","params":{"sessionId":"opened","toolCall":{"title":"Write"},"options":[{"kind":"allow_once","optionId":"once"}]}}
            """);
        using var input = new StringWriter();
        using var stop = new CancellationTokenSource();
        var client = new AcpSession(output, input, (_, token) =>
        {
            stop.Cancel();
            return Task.FromCanceled<bool>(token);
        });
        await Assert.ThrowsAsync<OperationCanceledException>(async () =>
            await client.Run(new AgentRequest(Harness.Antigravity, ".", "write"), stop.Token).ToArrayAsync());
        var requests = Messages(input);
        Assert.AreEqual("authenticate", (string?)requests[2]["method"]);
        Assert.AreEqual("gemini-api-key", (string?)requests[2]["params"]?["methodId"]);
        Assert.AreEqual("session/cancel", (string?)requests[^1]["method"]);
        Assert.AreEqual("opened", (string?)requests[^1]["params"]?["sessionId"]);
        Assert.IsNull(requests[^1]["id"]);
        Assert.IsFalse(requests.Any(req => req["result"]?["outcome"]?["optionId"] is not null));
    }
}
