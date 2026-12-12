using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Tests;

[TestClass]
public sealed class NativeTurnTests
{
    private static JsonNode[] Frames(StringWriter writer) => writer.ToString()
        .Split('\n', StringSplitOptions.RemoveEmptyEntries)
        .Select(line => JsonNode.Parse(line)!).ToArray();

    [TestMethod]
    public async Task CodexResumeStreamsOnceAndNeverConfusesApprovalIdsWithClientRequestIds()
    {
        var request = new AgentRequest(Harness.Codex, ".", "read\nsecond line", SessionId: "t", Model: "model-1");
        using var input = new StringWriter();
        using var output = new StringReader("""
            {"id":1,"result":{"userAgent":"codex"}}
            {"id":2,"result":{"thread":{"id":"t","turns":[{"items":[{"type":"agentMessage","text":"earlier"}]}]}}}
            {"method":"thread/tokenUsage/updated","params":{"threadId":"t","turnId":"previous","tokenUsage":{"last":{"inputTokens":6}}}}
            {"id":3,"result":{"turn":{"id":"turn"}}}
            {"id":1,"method":"item/commandExecution/requestApproval","params":{"threadId":"t","command":"dotnet test"}}
            {"method":"item/agentMessage/delta","params":{"threadId":"other","itemId":"s","delta":"other thread"}}
            {"method":"item/agentMessage/delta","params":{"threadId":"t","itemId":"s","delta":"Hello"}}
            {"method":"item/agentMessage/delta","params":{"threadId":"t","itemId":"s","delta":" world"}}
            {"method":"item/completed","params":{"threadId":"t","item":{"type":"agentMessage","id":"s","text":"Hello world"}}}
            {"method":"item/completed","params":{"threadId":"t","item":{"type":"agentMessage","id":"more","text":"!"}}}
            {"method":"turn/completed","params":{"threadId":"t","turn":{"id":"turn","status":"completed"}}}
            """);
        var turn = new NativeTurn(request, input, output, (description, _) =>
        {
            StringAssert.Contains(description, "dotnet test");
            return Task.FromResult(false);
        });
        var events = await turn.Stream(CancellationToken.None).ToArrayAsync();
        Assert.IsTrue(turn.Completed);
        CollectionAssert.AreEqual(new[]
        {
            new AgentEvent(EventKind.Session, "t"), new AgentEvent(EventKind.Text, "Hello"),
            new AgentEvent(EventKind.Text, " world"), new AgentEvent(EventKind.Text, "!")
        }, events);
        var sent = Frames(input);
        Assert.AreEqual("thread/resume", (string?)sent[2]["method"]);
        Assert.AreEqual(request.SessionId, (string?)sent[2]["params"]?["threadId"]);
        Assert.AreEqual(request.Model, (string?)sent[2]["params"]?["model"]);
        Assert.AreEqual(request.Prompt, (string?)sent[3]["params"]?["input"]?[0]?["text"]);
        Assert.AreEqual(1, (int?)sent[4]["id"]);
        Assert.AreEqual("decline", (string?)sent[4]["result"]?["decision"]);
    }

    [TestMethod]
    public async Task ClaudeForwardsOnlyConfirmedToolInputAndDeduplicatesSnapshots()
    {
        var request = new AgentRequest(Harness.Claude, ".", "hello");
        using var input = new StringWriter();
        using var output = new StringReader("""
            {"type":"system","session_id":"s"}
            {"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"hi"}}}
            {"type":"assistant","message":{"content":[{"type":"text","text":"hi"}]}}
            {"type":"control_request","request_id":"tool","request":{"subtype":"can_use_tool","tool_name":"Read","input":{"file_path":"a.txt"}}}
            {"type":"control_request","request_id":"unexpected","request":{"subtype":"unknown"}}
            {"type":"result","subtype":"success","is_error":false,"result":"hi"}
            """);
        var turn = new NativeTurn(request, input, output, (description, _) =>
        {
            StringAssert.Contains(description, "Read");
            StringAssert.Contains(description, "a.txt");
            return Task.FromResult(true);
        });
        var events = await turn.Stream(CancellationToken.None).ToArrayAsync();
        CollectionAssert.AreEqual(new[]
        {
            new AgentEvent(EventKind.Session, "s"), new AgentEvent(EventKind.Text, "hi")
        }, events);
        var sent = Frames(input);
        Assert.AreEqual("tool", (string?)sent[1]["response"]?["request_id"]);
        Assert.AreEqual("allow", (string?)sent[1]["response"]?["response"]?["behavior"]);
        Assert.AreEqual("a.txt", (string?)sent[1]["response"]?["response"]?["updatedInput"]?["file_path"]);
        Assert.AreEqual("error", (string?)sent[2]["response"]?["subtype"]);
    }

    [TestMethod]
    public async Task PiUsesTheSessionFileAndKeepsTheRetriedTurnAlive()
    {
        var request = new AgentRequest(Harness.Pi, ".", "continue");
        using var input = new StringWriter();
        using var output = new StringReader("""
            {"type":"response","id":"state","success":true,"data":{"sessionId":"s","sessionFile":"s.jsonl"}}
            {"type":"message_end","message":{"role":"assistant","stopReason":"error","errorMessage":"busy"}}
            {"type":"agent_end","willRetry":true}
            {"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"OK"}}
            {"type":"message_end","message":{"role":"assistant","stopReason":"stop","content":[{"type":"text","text":"OK"}]}}
            {"type":"agent_end"}
            """);
        var turn = new NativeTurn(request, input, output, (_, _) => throw new AssertFailedException());
        var events = await turn.Stream(CancellationToken.None).ToArrayAsync();
        CollectionAssert.AreEqual(new[]
        {
            new AgentEvent(EventKind.Session, "s.jsonl"), new AgentEvent(EventKind.Text, "OK")
        }, events);
        Assert.AreEqual(request.Prompt, (string?)Frames(input)[1]["message"]);
    }

    [TestMethod]
    public async Task CodexInterruptAddressesOnlyTheActiveTurn()
    {
        var request = new AgentRequest(Harness.Codex, ".", "hello");
        using var input = new StringWriter();
        using var output = new StringReader("""
            {"id":1,"result":{}}
            {"id":2,"result":{"thread":{"id":"t"}}}
            {"id":3,"result":{"turn":{"id":"active"}}}
            {"method":"turn/started","params":{"threadId":"unrelated","turn":{"id":"not-ours"}}}
            {"method":"item/agentMessage/delta","params":{"threadId":"t","turnId":"active","itemId":"s","delta":"first"}}
            """);
        var turn = new NativeTurn(request, input, output, (_, _) => throw new AssertFailedException());
        await foreach (var item in turn.Stream(CancellationToken.None))
        {
            if (item.Kind != EventKind.Text) continue;
            await turn.InterruptAsync();
            break;
        }
        var sent = Frames(input)[^1];
        Assert.AreEqual("turn/interrupt", (string?)sent["method"]);
        Assert.AreEqual("t", (string?)sent["params"]?["threadId"]);
        Assert.AreEqual("active", (string?)sent["params"]?["turnId"]);
    }

    [TestMethod]
    public async Task AClosedPipeIsNotEquivalentToACompletedTurn()
    {
        using var input = new StringWriter();
        using var output = new StringReader("""{"type":"system","session_id":"session"}""");
        var turn = new NativeTurn(new(Harness.Claude, ".", "test"), input, output, (_, _) => throw new AssertFailedException());
        var events = await turn.Stream(CancellationToken.None).ToArrayAsync();
        Assert.AreEqual(EventKind.Session, events.Single().Kind);
        Assert.IsFalse(turn.Completed);
    }
}
