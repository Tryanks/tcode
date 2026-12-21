using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class CursorEventTests
{
    [TestMethod]
    public async Task CursorKeepsEachChildsTextAndToolsUnderItsOwnTask()
    {
        var events = new List<AgentEvent>();
        await using var cursor = new CursorSession(ProviderRecording.Bind("cursor", events));
        void Feed(string session, string record)
            => cursor.ReceiveNotification("session/update", new JsonObject { ["sessionId"] = session, ["update"] = ParseObject(record) });
        Feed("root", """
            {"sessionUpdate":"tool_call","toolCallId":"task","title":"Survey","kind":"other","status":"pending",
             "rawInput":{"_toolName":"task","description":"Survey the schema","subagentType":"explore"}}
            """);
        Feed("root", """
            {"sessionUpdate":"subagent_spawned","subagentSessionId":"child","name":"explore","task":"List every table.",
             "_meta":{"cursor":{"toolCallId":"task","model":"composer-1"}}}
            """);
        Feed("root", """{"sessionUpdate":"tool_call_update","toolCallId":"task","status":"completed","rawOutput":{"isBackground":true}}""");
        Assert.AreEqual("task", events.Single(e => e.Kind == AgentKind.ItemBackgrounded).Fields.Text("item_id"));
        Assert.IsFalse(events.Any(e => e.Kind == AgentKind.ItemCompleted));
        Feed("child", """{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Looking at "}}""");
        Feed("child", """{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"the migrations."}}""");
        Feed("child", """{"sessionUpdate":"tool_call","toolCallId":"shell","kind":"execute","rawInput":{"command":"ls migrations"}}""");
        Feed("child", """{"sessionUpdate":"tool_call_update","toolCallId":"shell","status":"completed","rawOutput":{"exitCode":0,"stdout":"0001_init.sql\n"}}""");
        Feed("child", """{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"One table."}}""");
        Feed("root", """{"sessionUpdate":"subagent_state_update","subagentSessionId":"child","state":"completed"}""");
        var finished = events.Where(e => e.Kind == AgentKind.ItemCompleted).Select(e => e.Fields).ToArray();
        Assert.HasCount(4, finished);
        Assert.IsFalse(events.Any(e => e.Kind == AgentKind.Delta));
        Assert.IsTrue(finished.Take(3).All(item => item.Text("parent_item_id") == "task" &&
            item.Text("id")!.StartsWith("child/", StringComparison.Ordinal)));
        Assert.AreEqual("Looking at the migrations.", finished[0].Object("content").Text("text"));
        Assert.AreEqual("child/shell", finished[1].Text("id"));
        Assert.AreEqual("0001_init.sql\n", finished[1].Object("content").Text("output"));
        Assert.AreEqual("One table.", finished[2].Object("content").Text("text"));
        Assert.AreEqual("completed", finished[3].Object("content").Text("status"));
        Assert.AreEqual("composer-1", finished[3].Object("content").Text("model"));
        Assert.AreEqual("Survey the schema", finished[3].Object("content").Text("description"));
    }

    [TestMethod]
    public async Task ToolFailuresAndDeclinedMcpRequestsAreDistinctFromCursorRunErrors()
    {
        var events = new List<AgentEvent>();
        await using var cursor = new CursorSession(ProviderRecording.Bind("cursor", events));
        void Feed(string record)
            => cursor.ReceiveNotification("session/update", new JsonObject { ["sessionId"] = "owner", ["update"] = ParseObject(record) });
        Feed("""{"sessionUpdate":"tool_call","toolCallId":"shell","kind":"execute","rawInput":{"command":"dotnet build"}}""");
        Feed("""{"sessionUpdate":"tool_call_update","toolCallId":"shell","status":"completed","rawOutput":{"exitCode":101,"stderr":"error"}}""");
        Feed("""
            {"sessionUpdate":"tool_call","toolCallId":"mcp","kind":"other","status":"pending",
             "rawInput":{"providerIdentifier":"docs","toolName":"fetch","args":{"query":"build"}}}
            """);
        Feed("""{"sessionUpdate":"tool_call_update","toolCallId":"mcp","status":"completed","rawOutput":{"rejected":true}}""");
        Feed("""{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Build log said Error: unknown option."}}""");
        var finished = events.Where(e => e.Kind == AgentKind.ItemCompleted).Select(e => e.Fields.Object("content")).ToArray();
        Assert.AreEqual(101L, finished[0].Number("exit_code"));
        Assert.AreEqual("failed", finished[0].Text("status"));
        Assert.AreEqual("docs/fetch", finished[1].Text("name"));
        Assert.AreEqual("declined", finished[1].Text("status"));
        Assert.AreEqual("build", finished[1].Object("input").Text("query"));
        Assert.IsFalse(cursor.FailedInStream);
        Feed("""{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"\n\nError: ConnectError: upstream connect error"}}""");
        Assert.IsTrue(cursor.FailedInStream);
        Assert.IsFalse(events.Any(e => e.Kind == AgentKind.Error));
    }

    [TestMethod]
    public async Task CursorModelIdsAndIncrementalTodosUseTheNativeWireValues()
    {
        var models = CursorSession.Catalog(ParseObject("""{"models":[{"value":"composer-1","name":"Composer 1"},{"value":"gpt-5","name":"GPT-5"}]}""")!);
        Assert.AreEqual("composer-1", models[0].Text("id"));
        Assert.AreEqual("GPT-5", models[1].Text("display_name"));
        await using var cursor = new CursorSession(ProviderRecording.Bind("cursor", []));
        cursor.UpdateTodos(ParseObject("""
            {"todos":[{"id":"first","content":"Migrate","status":"in_progress"},{"id":"second","content":"Wire"},
                      {"id":"third","content":"Drop"}]}
            """)!);
        var remaining = cursor.UpdateTodos(ParseObject("""
            {"merge":true,"todos":[{"id":"first","content":"Migrate","status":"completed"},
                                  {"id":"third","content":"Drop","status":"cancelled"}]}
            """)!);
        Assert.HasCount(2, remaining);
        Assert.AreEqual("completed", remaining[0].Text("status"));
        Assert.AreEqual("Wire", remaining[1].Text("step"));
    }
}
