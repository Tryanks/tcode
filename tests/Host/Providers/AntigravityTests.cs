using System.Text.Json.Nodes;
using Microsoft.Data.Sqlite;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class AntigravityTests
{
    private readonly string root = Directory.CreateDirectory(Path.Combine(AppContext.BaseDirectory,
        "provider-tests", Guid.NewGuid().ToString("N"))).FullName;

    [TestCleanup]
    public void Clean() => Directory.Delete(root, true);

    [TestMethod]
    public async Task LazyMcpUsesTheSameServerAndArgumentsForApprovalStreamingAndCompletion()
    {
        var events = new List<AgentEvent>();
        await using var agy = new AntigravitySession(ProviderRecording.Bind("antigravity", events));
        var start = JsonNode.Parse("""
            {"sessionUpdate":"tool_call","toolCallId":"c","kind":"execute","title":"MCP Tool visualize",
             "rawInput":{"ServerName":"tcode_visualize","ToolName":"visualize","Arguments":{"title":"Trip","html":"<b>West</b>"}}}
            """)!.AsObject();
        agy.ReceiveNotification("session/update", new JsonObject { ["sessionId"] = "trip", ["update"] = start });
        agy.ReceiveNotification("session/update", JsonNode.Parse("""
            {"sessionId":"trip","update":{"sessionUpdate":"tool_call_update","toolCallId":"c","status":"completed",
             "rawOutput":{"rendered":true,"title":"Trip"}}}
            """)!.AsObject());
        var chart = events.Single(e => e.Kind == AgentKind.ItemCompleted).Fields["content"]!;
        Assert.AreEqual("tool_call", chart.Text("kind"));
        Assert.AreEqual("tcode_visualize/visualize", chart.Text("name"));
        Assert.AreEqual("<b>West</b>", chart["input"].Text("html"));
        var opened = events.Single(e => e.Kind == AgentKind.ItemStarted).Fields["content"]!;
        Assert.IsTrue(JsonNode.DeepEquals(opened["input"], chart["input"]));
        var approval = agy.PermissionKind(start);
        Assert.AreEqual("tool_use", approval.Text("kind"));
        Assert.AreEqual(chart.Text("name"), approval.Text("name"));
        Assert.IsTrue(JsonNode.DeepEquals(chart["input"], approval["input"]));
        Assert.IsNotNull(start["rawInput"]!["Arguments"]);
        start["title"] = "Run echo";
        start["rawInput"]!["command"] = "echo hello";
        var shell = agy.PermissionKind(start);
        Assert.AreEqual("exec_command", shell.Text("kind"));
        Assert.AreEqual("echo hello", shell.Text("command"));
    }

    [TestMethod]
    public void AppendAndPerSessionToolsAreNegotiatedWithoutDuplicatingLaunchFlags()
    {
        CollectionAssert.AreEqual(new[] { "acp", "--process-per-session", "--dangerously-skip-permissions" },
            AntigravitySession.LaunchArgs(true, true, ["--dangerously-skip-permissions"]).ToArray());
        CollectionAssert.AreEqual(new[] { "acp" }, AntigravitySession.LaunchArgs(false, false, []).ToArray());
        Assert.IsNull(AntigravitySession.AppendMeta(new(), "hidden"));
        var eager = AntigravitySession.AppendMeta(new(), "hidden", ["tcode_control", "tcode_visualize"]);
        Assert.IsTrue(JsonNode.DeepEquals(eager, JsonNode.Parse(
            """{"antigravity":{"eagerMcpServers":["tcode_control","tcode_visualize"]}}""")));
        var capabilities = JsonNode.Parse("""{"_meta":{"antigravity":{"systemPrompt":{"append":true}}}}""")!.AsObject();
        Assert.AreEqual("visible", AntigravitySession.AppendMeta(capabilities, "visible")
            .Object("antigravity").Object("systemPrompt").Text("append"));
        Assert.AreEqual("tool-set/read", AntigravitySession.McpName("Run mcp_tool_set_read", ["tool", "tool-set"]));
        Assert.IsNull(AntigravitySession.McpName("Run mcp_tool_set_read", ["unknown"]));
        Assert.AreEqual("gemini-3.5-flash-lite", AntigravityRecord.Model("gemini-3.5-flash-lite-high"));
    }

    [TestMethod]
    public async Task LocalConversationStateDistinguishesBackgroundCommandsPlannerAndErrors()
    {
        Assert.IsNull(await AntigravityRecord.ReadAsync(root, "child", default));
        var source = Path.Combine(Directory.CreateDirectory(Path.Combine(root, "conversations")).FullName, "child.db");
        using var db = new SqliteConnection(new SqliteConnectionStringBuilder { DataSource = source, Pooling = false }.ToString());
        db.Open();
        using var command = db.CreateCommand();
        command.CommandText = """
            CREATE TABLE steps(idx INTEGER, step_type INTEGER, status INTEGER);
            INSERT INTO steps VALUES(1,2,6), (2,10,8), (3,17,1);
            """;
        command.ExecuteNonQuery();
        var record = await AntigravityRecord.ReadAsync(root, "child", default);
        Assert.IsNotNull(record);
        Assert.AreEqual(3, record.Index);
        Assert.IsTrue(record.Error && record.Generating);
        Assert.IsTrue(record.Running.SetEquals([1L]));
        command.CommandText = "UPDATE steps SET status=1; INSERT INTO steps VALUES(4,10,1)";
        command.ExecuteNonQuery();
        var complete = await AntigravityRecord.ReadAsync(root, "child", default);
        Assert.IsTrue(complete is { Index: 4, Error: false, Generating: false, Running.Count: 0 });
    }

    [TestMethod]
    public async Task SubagentMetadataHonorsDescriptorOrderAndKeepsPartialTranscriptRowsForTheNextPoll()
    {
        var path = Directory.CreateDirectory(Path.Combine(root, "brain", "parent", ".system_generated", "subagents")).FullName;
        await File.WriteAllTextAsync(Path.Combine(path, "b.json"), """{"conversationId":"child-b","spawnStepIndex":1}""");
        await File.WriteAllTextAsync(Path.Combine(path, "a.json"), """{"conversationId":"child-a","spawnStepIndex":2}""");
        await File.WriteAllTextAsync(Path.Combine(path, "bad.json"), """{"conversationId":"../escape"}""");
        var children = await AntigravityRecord.DescriptorsAsync(root, "parent", default);
        CollectionAssert.AreEqual(new[] { "child-b", "child-a" }, children.Select(row => row.Text("conversationId")).ToArray());
        Assert.AreEqual("child-b", AntigravitySession.SpawnAck("launched {\"conversationId\":\"child-b\"}").Text("conversationId"));
        Assert.IsNull(AntigravitySession.SpawnAck("{\"conversationId\":\"../escape\"}"));
        var tail = new TranscriptReader { Path = AntigravityRecord.Transcript(root, "child-b") };
        Directory.CreateDirectory(Path.GetDirectoryName(tail.Path)!);
        await File.WriteAllTextAsync(tail.Path, "{\"step_index\":0}\n{\"step_index\":");
        Assert.AreEqual(0, (await tail.ReadAsync(null, default)).Single().Number("step_index"));
        await File.AppendAllTextAsync(tail.Path, "1}\n");
        Assert.AreEqual(1, (await tail.ReadAsync(null, default)).Single().Number("step_index"));
        Assert.IsEmpty(await tail.ReadAsync(null, default));
        Assert.AreEqual(("parent", "one\ntwo"), AntigravitySession.SystemMessage(
            "<SYSTEM_MESSAGE>[Message] sender=parent content=one\ntwo</SYSTEM_MESSAGE>"));
        var input = AntigravitySession.Decode(new JsonObject { ["Path"] = "\"hello.txt\"", ["StartLine"] = "1" });
        Assert.AreEqual("hello.txt", input.Text("Path"));
        Assert.AreEqual(1, input.Number("StartLine"));
    }

    [TestMethod]
    public async Task ProactiveTotalsStartAfterThePreviousTurnAndImageReadsRequireActualImageBytes()
    {
        var steps = JsonNode.Parse("""
            [{"step_index":1,"type":"PLANNER_RESPONSE","input_tokens":12345},
             {"step_index":2,"type":"PLANNER_RESPONSE","input_tokens":50,"cache_read_tokens":30,"output_tokens":7},
             {"step_index":3,"type":"TOOL_RESPONSE","input_tokens":200},
             {"step_index":4,"type":"PLANNER_RESPONSE","input_tokens":10,"output_tokens":2}]
            """)!.AsArray().OfType<JsonObject>();
        var usage = AntigravityRecord.ProactiveUsage(steps, 1, new JsonObject { ["context_window"] = 4096 });
        Assert.AreEqual(4096, usage.Number("context_window"));
        Assert.AreEqual(99, usage.Number("turn_processed_tokens"));
        Assert.AreEqual(30, usage.Number("cached_input_tokens"));
        var path = Path.Combine(root, "pixel.png");
        await File.WriteAllTextAsync(path, "not an image");
        Assert.IsNull(await ProviderContent.ImageAsync(path, "image/png", default));
        var data = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aJDYAAAAASUVORK5CYII=";
        await File.WriteAllBytesAsync(path, Convert.FromBase64String(data));
        Assert.IsNull(await ProviderContent.ImageAsync(path, "text/plain", default));
        Assert.AreEqual(data, (await ProviderContent.ImageAsync(path, null, default)).Text("data_base64"));
    }
}
