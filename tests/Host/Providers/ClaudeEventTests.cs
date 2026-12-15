using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class ClaudeEventTests
{
    private static JsonObject Record(string line) => JsonNode.Parse(line)!.AsObject();

    private static ClaudeSession Replay(List<AgentEvent> events)
        => new(ProviderRecording.Bind("claude_code", events), ClaudeModels.Bundled);

    [TestMethod]
    public async Task OnlyARejectedQuotaFollowedByFailureCanScheduleAResume()
    {
        var events = new List<AgentEvent>();
        await using var session = Replay(events);
        void Limit(string status, long reset = 1_800_000_000) => session.Event(new JsonObject
        {
            ["type"] = "rate_limit_event",
            ["rate_limit_info"] = new JsonObject { ["status"] = status, ["resetsAt"] = reset }
        });
        void Fail() => session.Event(Record("""{"type":"result","is_error":true,"result":"Could not complete the turn"}"""));
        Limit("allowed_warning");
        Fail();
        Limit("rejected");
        Limit("allowed");
        Fail();
        Limit("rejected", -1);
        Fail();
        Limit("rejected", long.MaxValue);
        Fail();
        Limit("rejected");
        session.Event(Record("""{"type":"result","subtype":"success","result":"done"}"""));
        Fail();
        Assert.IsFalse(events.Any(e => e.Kind == AgentKind.UsageLimitReached));
        Limit("rejected");
        Fail();
        Fail();
        var limit = events.Single(e => e.Kind == AgentKind.UsageLimitReached);
        Assert.AreEqual(1_800_000_000L, limit.Fields.Number("resets_at"));
        Assert.AreEqual(AgentKind.Error, events[events.IndexOf(limit) - 1].Kind);
    }

    [TestMethod]
    [DataRow("--deferred-steer", 1)]
    [DataRow("--older-steer", 0)]
    public async Task ResultBeforeQueuedInputDoesNotResubmitAnAcceptedSteer(string mode, int checkpoints)
    {
        var root = Directory.CreateTempSubdirectory();
        try
        {
            var runtime = new ProviderModule();
            await using var host = new HostRuntime(root.FullName).Register(runtime);
            var path = Path.Join(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : ""));
            host.Settings["providers"] = new JsonObject
            {
                ["claude"] = new JsonObject { ["binary_path"] = path, ["launch_args"] = mode, ["home_path"] = root.FullName }
            };
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(15));
            var cancel = timeout.Token;
            await host.OnHostAsync(async () =>
            {
                var events = new List<AgentEvent>();
                var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
                var finished = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
                void Receive(AgentEvent entry)
                {
                    events.Add(entry);
                    if (entry.Kind == AgentKind.TurnCheckpoint) started.TrySetResult();
                    if (events.Count(e => e.Kind == AgentKind.TurnCompleted) == 2) finished.TrySetResult();
                }
                await using var run = await runtime.StartAsync(new("thread", "claude_code", root.FullName), Receive, cancel);
                await run.SendAsync(new(SessionVerb.SendTurn, new() { ["text"] = "Choose a route", ["delivery_id"] = "first" }), cancel);
                await started.Task.WaitAsync(cancel);
                await run.SendAsync(new(SessionVerb.Steer, new() { ["text"] = "Add the platform", ["request_id"] = "later" }), cancel);
                await finished.Task.WaitAsync(cancel);
                Assert.IsFalse(events.Any(e => e.Kind == AgentKind.SteerRejected));
                var accepted = events.Single(e => e.Kind == AgentKind.SteerAccepted);
                Assert.AreEqual("later", accepted.Fields.Text("request_id"));
                Assert.IsTrue(events.IndexOf(accepted) > events.FindIndex(e => e.Kind == AgentKind.TurnCompleted));
                Assert.AreEqual(checkpoints, events.Count(e => e.Kind == AgentKind.SteerCheckpoint));
            });
        }
        finally { root.Delete(true); }
    }

    [TestMethod]
    public async Task AReportedFallbackSurvivesTheOriginalModelOnLaterBlocksOfTheSameMessage()
    {
        var events = new List<AgentEvent>();
        await using var session = Replay(events);
        session.Event(Record("""{"type":"stream_event","event":{"type":"message_start","message":{"id":"msg","model":"claude-fable-5"}}}"""));
        session.Event(Record("""{"type":"assistant","message":{"id":"msg","model":"claude-fable-5","content":[{"type":"text","text":"Before switch."}]}}"""));
        session.Event(Record("""
            {"type":"assistant","message":{"id":"msg","model":"claude-fable-5","content":[
              {"type":"fallback","from":{"model":"claude-fable-5"},"to":{"model":"claude-opus-4-8"}}]}}
            """));
        session.Event(Record("""{"type":"assistant","message":{"id":"msg","model":"claude-fable-5","content":[{"type":"text","text":"After switch."}]}}"""));
        session.Event(Record("""
            {"type":"result","subtype":"success","result":"After switch.","usage":{"output_tokens":8},
             "modelUsage":{"claude-fable-5":{"contextWindow":200000},"claude-opus-4-8[1m]":{"contextWindow":1000000}}}
            """));
        CollectionAssert.AreEqual(new[] { "claude-fable-5", "claude-opus-4-8" },
            events.Where(e => e.Kind == AgentKind.ServedModel).Select(e => e.Fields.Text("model")).ToArray());
        CollectionAssert.AreEqual(new[] { "msg:0", "msg:2" },
            events.Where(e => e.Kind == AgentKind.ItemCompleted).Select(e => e.Fields.Text("id")).ToArray());
        Assert.AreEqual(1_000_000L, events.Single(e => e.Kind == AgentKind.TurnCompleted).Fields.Object("usage").Number("context_window"));
        int finished = events.Count;
        session.ObserveWindow(Record("""{"maxTokens":0}"""));
        session.ObserveWindow(Record("""{"maxTokens":400000}"""));
        session.ObserveWindow(Record("""{"maxTokens":400000}"""));
        var revised = events.Skip(finished).Single();
        Assert.AreEqual(AgentKind.TokenUsage, revised.Kind);
        Assert.AreEqual(400_000L, revised.Fields.Number("context_window"));
        Assert.AreEqual(8L, revised.Fields.Number("turn_processed_tokens"));
        Assert.AreEqual(1_000_000L, events.Single(e => e.Kind == AgentKind.TurnCompleted).Fields.Object("usage").Number("context_window"));
    }

    [TestMethod]
    public async Task RequestContextAndTurnTotalsRemainSeparateOnLateResults()
    {
        var events = new List<AgentEvent>();
        await using var session = Replay(events);
        session.Event(Record("""
            {"type":"stream_event","event":{"type":"message_start","message":{"id":"initial",
              "usage":{"input_tokens":2,"cache_creation_input_tokens":10326,"cache_read_input_tokens":9922}}}}
            """));
        session.Event(Record("""{"type":"stream_event","event":{"type":"message_start","message":{"id":"next","usage":{"input_tokens":364,"cache_read_input_tokens":20400}}}}"""));
        session.Event(Record("""{"type":"stream_event","event":{"type":"message_delta","usage":{"output_tokens":5}}}"""));
        session.Event(Record("""{"type":"assistant","message":{"id":"next","usage":{"output_tokens":1}}}"""));
        session.Event(Record("""{"type":"assistant","message":{"id":"initial","usage":{"input_tokens":2}}}"""));
        session.Event(Record("""{"type":"result","uuid":"background","origin":{"kind":"task-notification"},"num_turns":0}"""));
        Assert.IsFalse(events.Any(e => e.Kind == AgentKind.TurnCompleted));
        session.Event(Record("""{"type":"result","uuid":"end","usage":{"input_tokens":60,"cache_read_input_tokens":62000,"output_tokens":24}}"""));
        session.Event(Record("""{"type":"result","uuid":"end","usage":{}}"""));
        var final = events.Single(e => e.Kind == AgentKind.TurnCompleted).Fields.Object("usage");
        Assert.AreEqual(20250L, events.First(e => e.Kind == AgentKind.TokenUsage).Fields.Number("used_tokens"));
        Assert.AreEqual(20764L, final.Number("used_tokens"));
        Assert.AreEqual(5L, final.Number("output_tokens"));
        Assert.AreEqual(62084L, final.Number("turn_processed_tokens"));
    }

    [TestMethod]
    public async Task NestedChildKeepsScopedCallsAndWaitsForTheBackgroundReport()
    {
        var events = new List<AgentEvent>();
        await using var session = Replay(events);
        session.Event(Record("""{"type":"assistant","message":{"id":"m","content":[{"type":"tool_use","id":"child","name":"Agent","input":{"description":"Find it"}}]}}"""));
        session.Event(Record("""{"type":"system","subtype":"task_started","task_id":"a","tool_use_id":"child","task_type":"local_agent"}"""));
        session.Event(Record("""
            {"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"child","content":"Launching agent"}]},
             "tool_use_result":{"status":"async_launched","agentId":"a"}}
            """));
        session.Event(Record("""{"type":"user","parent_tool_use_id":"child","message":{"content":"look at the file"}}"""));
        session.Event(Record("""
            {"type":"assistant","parent_tool_use_id":"child","message":{"id":"m","model":"claude-sonnet-5-5","content":[
             {"type":"tool_use","id":"read","name":"Read","input":{"file_path":"readme"}}]}}
            """));
        session.Event(Record("""
            {"type":"user","parent_tool_use_id":"child","message":{"content":[{"type":"tool_result","tool_use_id":"read","content":"7\tbody"}]},
             "toolUseResult":{"file":{"content":"body","startLine":7}}}
            """));
        session.Event(Record("""{"type":"system","subtype":"task_updated","task_id":"a","patch":{"status":"completed"}}"""));
        Assert.IsFalse(events.Any(e => e.Kind == AgentKind.ItemCompleted && e.Fields.Text("id") == "child"));
        session.Event(Record("""
            {"type":"system","subtype":"task_notification","task_id":"a","status":"completed","handback":"flagged",
             "summary":"other","handback_report":{"text":"PONG","warning":"warning"}}
            """));
        var done = events.Where(e => e.Kind == AgentKind.ItemCompleted).Select(e => e.Fields).ToList();
        var read = done.Single(item => item.Text("id") == "child:read");
        Assert.AreEqual("child", read.Text("parent_item_id"));
        Assert.AreEqual("body", read.Object("content").Text("output"));
        var child = done.Single(item => item.Text("id") == "child").Object("content");
        Assert.AreEqual("warning\n\nPONG", child.Text("summary"));
        Assert.AreEqual("claude-sonnet-5-5", child.Text("model"));
        Assert.IsNull(ClaudeSession.Handback(Record("""{"handback":"withheld"}"""), "hidden"));
        Assert.IsNull(ClaudeSession.Handback(null, "This agent has not reported yet."));
        Assert.AreEqual("report", ClaudeSession.Handback(Record("""{"handback":"send","handbackReport":{"text":"report"}}"""), "other"));
    }

    [TestMethod]
    public void CommandPatchesPreserveHunksAndChangedPathsWithoutInventingEdits()
    {
        var changes = ClaudeSession.CommandChanges("cmd", Record("""
            {"bashEditDiff":{"files":[
              {"filePath":"a","hunks":[{"oldStart":1,"oldLines":1,"newStart":1,"newLines":2,"lines":[" one","+two"]}]},
              {"filePath":"b","created":true},{"filePath":"c","deleted":true}],"changedFiles":["a","d","d"]}}
            """));
        Assert.AreEqual("cmd", changes.Text("command"));
        var rows = changes.Rows("changes").ToList();
        CollectionAssert.AreEqual(new[] { "modify", "create", "delete", "changed" }, rows.Select(row => row.Text("kind")).ToArray());
        Assert.AreEqual("@@ -1,1 +1,2 @@\n one\n+two", rows[0].Text("diff"));
        Assert.IsNull(rows[3]["diff"]);
        var edit = ClaudeSession.StartContent("Edit", Record("""{"file_path":"f","old_string":"before\n","new_string":"after\n"}"""));
        Assert.AreEqual("-before\n+after", edit.Rows("changes").Single().Text("diff"));
    }
}
