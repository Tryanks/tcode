using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class OpenCodeTests
{
    [TestMethod]
    public void NativeModelCatalogKeepsSlashIdsFiltersUnavailableRowsAndIncludesVariants()
    {
        var entries = JsonNode.Parse("""
            {"data":[{"providerID":"acme","id":"small/one","variants":[{"id":"low"},{"id":"high"}]},
             {"providerID":"acme","id":"old","status":"deprecated"},{"providerID":"acme","id":"off","enabled":false},
             {"providerID":"acme","id":"vector","type":"embedding"}]}
            """)!.AsObject();
        var target = OpenCodeSession.Reference("acme/small/one", "high");
        Assert.AreEqual("small/one", target.Text("id"));
        Assert.AreEqual("high", target.Text("variant"));
        var models = OpenCodeSession.Models(entries, target);
        Assert.HasCount(1, models);
        Assert.IsTrue(models[0].Flag("is_default"));
        Assert.AreEqual("acme/small/one", models[0].Text("id"));
        Assert.AreEqual("high", models[0]!.Rows("options").Single().Rows("options").Last().Text("value"));
        var usage = OpenCodeSession.StepUsage(JsonNode.Parse("""
            {"input":110,"output":25,"reasoning":10,"cache":{"read":5,"write":3}}
            """)!.AsObject(), 1000);
        Assert.AreEqual(153L, usage.Number("used_tokens"));
        Assert.AreEqual(35L, usage.Number("output_tokens"));
    }

    [TestMethod]
    public void CommandsSkillsAndAttachmentsUseTheCorrectDeliveryProtocol()
    {
        var commands = JsonNode.Parse("""[{"kind":"command","name":"test"},{"kind":"skill","name":"例"}]""")!.AsArray();
        var fields = JsonNode.Parse("""
            {"text":"/test   subject","attachments":[{"source_path":"doc/a.txt","media_type":"text/plain","data_base64":"eA=="},
            {"source_path":"local.bin","media_type":"application/octet-stream"}]}
            """)!.AsObject();
        var (route, payload) = OpenCodeSession.Prompt(fields, commands, false);
        Assert.AreEqual("command", route);
        Assert.AreEqual("test", payload.Text("name"));
        Assert.AreEqual("subject\n\nlocal.bin", payload.Text("text"));
        Assert.AreEqual("a.txt", payload.Rows("files").Single().Text("name"));
        Assert.AreEqual("data:text/plain;base64,eA==", payload.Rows("files").Single().Text("uri"));
        fields["text"] = "$例 sample";
        var (url, steer) = OpenCodeSession.Prompt(fields, commands, true);
        Assert.AreEqual("prompt", url);
        Assert.AreEqual("steer", steer.Text("delivery"));
        Assert.AreEqual(4L, steer.Rows("skills").Single().Object("mention").Number("end"));
        Assert.AreEqual("prompt", OpenCodeSession.Prompt(new JsonObject { ["text"] = "/unknown" }, commands, false).Route);
    }

    [TestMethod]
    public void RepliesKeepTypedFieldsAndRejectInvisibleAnswers()
    {
        var fields = JsonNode.Parse("""
            [{"key":"ok","type":"boolean"},{"key":"selected","type":"multiselect"},
             {"key":"amount","type":"number"},{"key":"invisible","hidden":true},{"key":"bad","type":"integer"}]
            """)!.AsArray();
        var answers = JsonNode.Parse("""
            {"ok":"true","selected":["a","b"],"amount":"1.25","invisible":"hidden","bad":"two"}
            """)!.AsObject();
        var response = OpenCodeSession.FormAnswer(fields.OfType<JsonObject>(), answers);
        Assert.IsTrue(JsonNode.DeepEquals(response, JsonNode.Parse("""{"ok":true,"selected":["a","b"],"amount":1.25}""")));
        var request = JsonNode.Parse("""{"action":"edit","metadata":{"files":[{"file":"old","status":"deleted","patch":"-before"}]}}""")!.AsObject();
        var approval = OpenCodeSession.ApprovalDetails(request, null, null);
        Assert.AreEqual("file_change", approval.Text("kind"));
        Assert.AreEqual("delete", approval.Rows("changes").Single().Text("kind"));
        Assert.AreEqual("-before", approval.Rows("changes").Single().Text("diff"));
    }

    [TestMethod]
    public void MergePreservesExistingMcpEntriesAndRejectsUnreadableConfigurations()
    {
        var endpoint = new McpEndpoint("work", new Uri("http://localhost:3456/test"), "temporary");
        var merged = OpenCodeServer.MergeConfig("""{"mcp":{"servers":{"native":{"enabled":false}}},"plugins":["local"]}""", [endpoint]);
        Assert.IsFalse(merged["mcp"]!["servers"]!["native"].Flag("enabled", true));
        Assert.AreEqual("Bearer temporary", merged["mcp"]!["servers"]!["work"]!.Object("headers").Text("Authorization"));
        Assert.AreEqual("local", merged.Strings("plugins").Single());
        Assert.ThrowsExactly<ProtocolException>(() => OpenCodeServer.MergeConfig("[null]", [endpoint]));
        Assert.AreEqual("test.agent/read", OpenCodeSession.ToolName("test_agent_read", ["test", "test.agent"]));
    }

    [TestMethod]
    public void FileProjectionKeepsRenamesAndValidatesNumberedReadResults()
    {
        var patch = new JsonObject { ["patchText"] = "*** Update File: old\n*** Move to: fresh\n*** Add File: two" };
        var changes = OpenCodeSession.Changes("patch", patch, null, null);
        Assert.HasCount(2, changes);
        Assert.AreEqual("rename", changes[0].Text("kind"));
        Assert.AreEqual("fresh", changes[0].Text("path"));
        var file = new JsonObject { ["path"] = "/tmp/example" };
        var read = ProviderContent.Tool("read", file, "Read file /tmp/example, lines 3-4\n3: three\n4: four", "completed");
        OpenCodeSession.NormalizeResult(read, "read", file, null);
        Assert.AreEqual(3L, read.Object("family").Number("first_line"));
        Assert.AreEqual("three\nfour", read.Text("output"));
        var malformed = "Read file /tmp/example, lines 3-5\n3: three\n4: four";
        read = ProviderContent.Tool("read", file, malformed, "completed");
        OpenCodeSession.NormalizeResult(read, "read", file, null);
        Assert.AreEqual(malformed, read.Text("output"));
    }
[TestMethod]
    public async Task NamedFilesScheduleTurnDiffsOnlyForTheOwningSession()
    {
        var events = new List<AgentEvent>();
        await using var session = new OpenCodeSession(ProviderRecording.Bind("open_code", events, "owner"));
        OpenCodeSession.FollowUp? Feed(string line) => session.Event(JsonNode.Parse(line)!.AsObject());

        Feed("""{"id":"exec","type":"session.execution.started","data":{"sessionID":"owner"}}""");
        Assert.IsNull(Feed("""{"type":"session.step.ended","data":{"sessionID":"elsewhere","files":["notes.txt"]}}"""));
        Assert.IsNull(Feed("""{"type":"session.step.ended","data":{"sessionID":"owner","files":[],"tokens":{"input":63,"output":4,"cache":{"read":33}}}}"""));
        Assert.AreEqual(OpenCodeSession.FollowUp.Changes, Feed("""
            {"type":"session.step.ended","data":{"sessionID":"owner","tokens":{"input":20,"output":2},"files":["notes.txt"]}}
            """));
        Feed("""{"type":"session.execution.succeeded","data":{"sessionID":"owner"}}""");
        var usage = events.Single(e => e.Kind == AgentKind.TurnCompleted).Fields.Object("usage");
        Assert.AreEqual(22L, usage.Number("used_tokens"));
        Assert.AreEqual(122L, usage.Number("turn_processed_tokens"));
    }

    [TestMethod]
    public async Task BackgroundShellWaitsForTheOutputReaderAfterTheTurnEnds()
    {
        var events = new List<AgentEvent>();
        await using var session = new OpenCodeSession(ProviderRecording.Bind("open_code", events, "owner"));
        OpenCodeSession.FollowUp? Feed(string line) => session.Event(JsonNode.Parse(line)!.AsObject());

        Feed("""{"id":"exec","type":"session.execution.started","data":{"sessionID":"owner"}}""");
        Feed("""{"type":"session.tool.called","data":{"sessionID":"owner","id":"call","assistantMessageID":"m","name":"shell","input":{"command":"make build"}}}""");
        Assert.AreEqual(OpenCodeSession.FollowUp.Shell, Feed("""
            {"type":"session.tool.progress","data":{"sessionID":"owner","id":"call","assistantMessageID":"m","metadata":{"shellID":"sh"}}}
            """));
        Feed("""{"type":"session.tool.success","data":{"sessionID":"owner","id":"call","assistantMessageID":"m","metadata":{"status":"running"}}}""");
        Feed("""{"type":"session.execution.succeeded","data":{"sessionID":"owner"}}""");
        Feed("""{"type":"shell.exited","data":{"id":"sh","exit":2,"status":"exited"}}""");
        Assert.AreEqual("sh", events.First(e => e.Kind == AgentKind.BackgroundTaskList).Fields.Rows("tasks").Single().Text("id"));
        Assert.AreEqual("m:call", events.Single(e => e.Kind == AgentKind.ItemBackgrounded).Fields.Text("item_id"));
        Assert.IsFalse(events.Any(e => e.Kind == AgentKind.ItemCompleted));
        session.ShellOutput("m:call", "built\n");
        session.ShellPollEnded("m:call");
        session.ShellOutput("m:call", "stale");
        var result = events.Single(e => e.Kind == AgentKind.ItemCompleted).Fields.Object("content");
        Assert.AreEqual("built\n", result.Text("output"));
        Assert.AreEqual(2L, result.Number("exit_code"));
        Assert.AreEqual(1, events.Count(e => e.Kind == AgentKind.Delta));
        Assert.AreEqual(1, events.Count(e => e.Kind == AgentKind.TurnCompleted));
    }

    [TestMethod]
    public async Task RejectedCompactionRestoresUsageWithoutACompletionMarker()
    {
        var events = new List<AgentEvent>();
        await using var session = new OpenCodeSession(ProviderRecording.Bind("open_code", events, "owner"));
        session.Event(JsonNode.Parse("""{"type":"session.compaction.started","data":{"sessionID":"owner","reason":"manual"}}""")!.AsObject());
        session.Event(JsonNode.Parse("""
            {"type":"session.compaction.failed","data":{"sessionID":"owner",
             "error":{"type":"compaction.failed","message":"Compaction summary did not match the required template"}}}
            """)!.AsObject());
        var records = new List<JsonObject>
        {
            JsonNode.Parse("""{"event":{"type":"token_usage","freshness":"current","used_tokens":133,"context_window":96000}}""")!.AsObject()
        };
        records.AddRange(events.Select(entry => new JsonObject { ["event"] = entry.ToJson() }));
        var history = SessionTimeline.Fold(records);
        Assert.AreEqual("current", history.Usage.Text("freshness"));
        Assert.AreEqual(133L, history.Usage.Number("used_tokens"));
        Assert.HasCount(1, history.Entries.Where(entry => entry.Kind == "context_compacted"));
        StringAssert.Contains(events.Last().Fields.Text("message"), "required template");
    }

    [TestMethod]
    [DataRow(true)]
    [DataRow(false)]
    public async Task ClearingARevertCannotCompleteTheNextMessageEarly(bool separate)
    {
        var events = new List<AgentEvent>();
        await using var session = new OpenCodeSession(ProviderRecording.Bind("open_code", events, "owner"));
        void Feed(string line) => session.Event(JsonNode.Parse(line)!.AsObject());
        Feed("""{"type":"session.revert.cleared","data":{"sessionID":"owner"}}""");
        Feed("""{"id":"clear","type":"session.execution.started","data":{"sessionID":"owner"}}""");
        if (separate)
        {
            Feed("""{"type":"session.execution.succeeded","data":{"sessionID":"owner"}}""");
            Assert.IsEmpty(events);
        }
        Feed("""{"type":"session.inbox.enqueued","data":{"sessionID":"owner","inboxID":"question","item":{"type":"user"}}}""");
        if (separate) Feed("""{"id":"reply","type":"session.execution.started","data":{"sessionID":"owner"}}""");
        Feed("""{"type":"session.inbox.delivered","data":{"sessionID":"owner","inboxID":"question"}}""");
        Feed("""{"type":"session.text.ended","data":{"sessionID":"owner","assistantMessageID":"reply","text":"Arrival confirmed."}}""");
        Feed("""{"type":"session.execution.succeeded","data":{"sessionID":"owner"}}""");
        CollectionAssert.AreEqual(new[] { AgentKind.TurnStarted, AgentKind.ItemCompleted, AgentKind.TurnCompleted },
            events.Select(e => e.Kind).ToArray());
        Assert.AreEqual(separate ? "reply" : "clear", events.Last().Fields.Text("turn_id"));
    }

    [TestMethod]
    public async Task AQueuedMoveAndChildExecutionDoNotCreateExtraUserTurns()
    {
        var events = new List<AgentEvent>();
        await using var session = new OpenCodeSession(ProviderRecording.Bind("open_code", events, "owner"));
        OpenCodeSession.FollowUp? Feed(string line) => session.Event(JsonNode.Parse(line)!.AsObject());

        Feed("""{"type":"session.inbox.enqueued","data":{"sessionID":"owner","inboxID":"directory","item":{"type":"move"}}}""");
        Feed("""{"id":"move","type":"session.execution.started","data":{"sessionID":"owner"}}""");
        Feed("""{"type":"session.inbox.delivered","data":{"sessionID":"owner","inboxID":"directory"}}""");
        Assert.AreEqual(OpenCodeSession.FollowUp.Directory, Feed("""
            {"type":"session.moved","data":{"sessionID":"owner","location":{"directory":"/work/feature"}}}
            """));
        Feed("""{"type":"session.execution.succeeded","data":{"sessionID":"owner"}}""");
        Assert.IsFalse(events.Any(e => e.Kind == AgentKind.TurnStarted));
        Feed("""{"id":"turn","type":"session.execution.started","data":{"sessionID":"owner"}}""");
        Feed("""{"type":"session.tool.called","data":{"sessionID":"owner","id":"spawn","assistantMessageID":"m","name":"subagent","input":{"agent":"general"}}}""");
        Feed("""{"type":"session.tool.progress","data":{"sessionID":"owner","id":"spawn","assistantMessageID":"m","metadata":{"sessionID":"child"}}}""");
        Feed("""{"id":"inner","type":"session.execution.started","data":{"sessionID":"child"}}""");
        Feed("""{"type":"session.text.ended","data":{"sessionID":"child","assistantMessageID":"reply","text":"KIWI"}}""");
        Feed("""{"type":"session.execution.succeeded","data":{"sessionID":"child"}}""");
        Feed("""
            {"type":"session.tool.success","data":{"sessionID":"owner","id":"spawn","assistantMessageID":"m",
             "content":[{"type":"text","text":"<subagent sessionID=\"child\">\nKIWI\n</subagent>"}]}}
            """);
        Feed("""{"type":"session.execution.succeeded","data":{"sessionID":"owner"}}""");
        var items = events.Where(e => e.Kind == AgentKind.ItemCompleted).Select(e => e.Fields).ToList();
        Assert.AreEqual("m:spawn", items[0].Text("parent_item_id"));
        Assert.AreEqual("KIWI", items[1].Object("content").Text("summary"));
        Assert.AreEqual("turn", events.Single(e => e.Kind == AgentKind.TurnCompleted).Fields.Text("turn_id"));
    }
}
