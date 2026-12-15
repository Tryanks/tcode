using Microsoft.VisualStudio.TestTools.UnitTesting;
using System.Text.Json.Nodes;
using Tcode.Host.Providers;
using Tcode.Host.Tests.Providers;
using static Tcode.Host.Tests.SessionFixture;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class SessionEventTests
{
    [TestMethod]
    public async Task InvalidCodexFormAnswersRefreshTheSamePendingInputUntilWithdrawn()
    {
        await using var f = new SessionFixture();
        var state = f.Add("form");
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(async () =>
        {
            var events = new List<AgentEvent>();
            var recording = ProviderRecording.Bind("codex", events) with
            {
                Emit = message => { events.Add(message); f.Sessions.Receive(state, message); }
            };
            await using var session = new CodexSession(recording);
            await session.ReceiveAsync(Data("""
                {"method":"mcpServer/elicitation/request","id":41,"params":{"mode":"form","serverName":"deploy",
                 "requestedSchema":{"required":["count"],"properties":{"count":{"type":"integer","title":"Copies"}}}}}
                """));
            foreach (string input in new[] { "two", "2.5" })
            {
                await session.SendAsync(new(SessionVerb.RespondUserInput, new()
                {
                    ["request_id"] = "41", ["answers"] = new JsonObject { ["count"] = input }
                }), default);
                var pending = f.Sessions.Timeline(state).PendingInput;
                Assert.AreEqual("41", (string?)pending?["request_id"]);
                Assert.AreEqual(input, (string?)pending?["questions"]?[0]?["prefill"]);
                Assert.IsFalse(events.Any(e => e.Kind == AgentKind.UserInputResolved));
            }
            Assert.AreEqual(2, events.Count(e => e.Kind == AgentKind.Warning));
            await session.ReceiveAsync(Data("""{"method":"serverRequest/resolved","params":{"requestId":41}}"""));
            Assert.IsNull(f.Sessions.Timeline(state).PendingInput);
            Assert.AreEqual(1, events.Count(e => e.Kind == AgentKind.UserInputResolved));
        });
        Assert.IsNull(SessionTimeline.Fold(state.Records).PendingInput);
    }

    [TestMethod]
    public async Task ProviderInitiatedQuestionRepliesAreSettledExactlyOnceWithoutCreatingUserQueueItems()
    {
        await using var f = new SessionFixture();
        var state = f.Add("thread");
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(() =>
        {
            f.Sessions.Receive(state, new(AgentKind.TurnStarted, new() { ["turn_id"] = "turn" }));
            foreach (var accepted in new[] { true, false })
            {
                var id = accepted ? "codex-question-reply-a" : "codex-question-reply-b";
                f.Sessions.Receive(state, new(AgentKind.SteerRequested,
                    new() { ["request_id"] = id, ["text"] = "Choose the first", ["attachments"] = new JsonArray() }));
                var decision = new AgentEvent(accepted ? AgentKind.SteerAccepted : AgentKind.SteerRejected,
                    new() { ["request_id"] = id });
                f.Sessions.Receive(state, decision);
                f.Sessions.Receive(state, decision);
            }
        });
        var restored = SessionTimeline.Fold(state.Records);
        Assert.IsTrue(restored.Last("codex-question-reply-a")!.Accepted);
        Assert.IsNull(restored.Last("codex-question-reply-b"));
        Assert.AreEqual(5, restored.Count);
        Assert.IsEmpty(state.Extras["queue"]!.AsArray());
    }

    [TestMethod]
    public async Task FirstDeltasAndToolSubjectsReachTheIndexWithoutRepeatingEachToken()
    {
        await using var f = new SessionFixture();
        var state = f.Add("thread");
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(async () =>
        {
            var updated = new List<JsonObject>();
            var call = new HostCall(HostPeer.Local, "index", new());
            using var subscription = f.Host.Subscribe(call, updated.Add);
            await f.Host.InvokeCoreAsync("subscribe", call);
            void Emit(AgentKind kind, string data) => f.Sessions.Receive(state, new(kind, Data(data)));
            JsonNode? Latest() => state.Status["activity"]?["latest_activity"];
            Emit(AgentKind.TurnStarted, """{"turn_id":"one"}""");
            Emit(AgentKind.Delta, """{"kind":"reasoning_text","item_id":"one","text":"first"}""");
            Assert.AreEqual("thinking", (string?)Latest()?["type"]);
            int count = updated.Count;
            for (int i = 0; i < 50; i++)
                Emit(AgentKind.Delta, """{"kind":"reasoning_text","item_id":"one","text":"more"}""");
            Assert.AreEqual(count, updated.Count);
            Emit(AgentKind.Delta, """{"kind":"assistant_text","item_id":"two","text":"first"}""");
            Assert.AreEqual("writing", (string?)Latest()?["type"]);
            Assert.IsGreaterThan(count, updated.Count);
            Emit(AgentKind.ItemStarted, """
                {"id":"read","content":{"kind":"tool_call","status":"in_progress","name":"read","family":{"type":"read","path":"docs/help.md"}}}
                """);
            Assert.AreEqual("read", (string?)Latest()?["type"]);
            Assert.AreEqual("docs/help.md", (string?)Latest()?["content"]?["path"]);
            Emit(AgentKind.ItemUpdated, """
                {"id":"read","content":{"kind":"tool_call","status":"in_progress","name":"lookup","family":{"type":"search","pattern":"first  result"},"input":{"limit":5}}}
                """);
            Assert.AreEqual("first result", (string?)Latest()?["content"]?["target"]);
            string icon = string.Concat(Enumerable.Repeat("😺", 160));
            var details = Data("""
                {"id":"read","content":{"kind":"tool_call","status":"in_progress","name":"review","input":{"limit":10}}}
                """);
            details["content"]!["input"]!["subject"] = icon + "extra";
            f.Sessions.Receive(state, new(AgentKind.ItemUpdated, details));
            Assert.AreEqual(icon, (string?)Latest()?["content"]?["target"]);
            Emit(AgentKind.TurnCompleted, """{"turn_id":"one","status":"completed","usage":null}""");
            Assert.IsNull(Latest());
        });
    }

    [TestMethod]
    public async Task AWatchCannotDuplicateAQueuedOrPendingWakeOrResubmitAfterWithdrawal()
    {
        await using var f = new SessionFixture();
        var state = f.Add("review");
        state.Extras["queue_held"] = true;
        var key = Data("""{"host":"example.invalid","repository":"owner/project","number":17}""");
        await f.Host.StartAsync();
        Task Deliver() => f.Host.OnHostAsync(() => f.Sessions.SendWakeAsync(state, "notice", "Review changed", key, default));
        await Deliver();
        await Deliver();
        var queued = (await f.Topic("session_status", state.Id))["queued_messages"]!.AsArray().Single();
        Assert.AreEqual(false, (bool?)queued?["editable"]);
        Assert.AreEqual("notice", (string?)queued?["delivery_key"]);
        await Assert.ThrowsAsync<ProtocolException>(() => f.Command("drop_queued", state.Id, """{"id":1}"""));
        await f.Host.OnHostAsync(() =>
        {
            var queue = state.Extras["queue"]!.AsArray();
            var pending = queue.Single();
            queue.Clear();
            state.Extras["pending_steers"]!["notice"] = pending;
            f.Host.Append(state, new(AgentKind.SteerRequested, new()
            {
                ["request_id"] = "notice", ["text"] = "Review changed", ["attachments"] = new JsonArray()
            }));
        });
        await Deliver();
        Assert.IsEmpty(state.Extras["queue"]!.AsArray());
        await f.Host.OnHostAsync(() =>
        {
            f.Sessions.DiscardWakes(state, key);
            f.Sessions.Receive(state, new(AgentKind.SteerRejected, new() { ["request_id"] = "notice" }));
        });
        Assert.IsEmpty(state.Extras["queue"]!.AsArray());
        Assert.IsNull(f.Sessions.Timeline(state).Last("notice"));
        Assert.IsEmpty(state.Extras["pending_steers"]!.AsObject());
    }

    [TestMethod]
    public async Task AFinishedControlReportSurvivesAMissingToolReceiptAndIsOnlyDeliveredOnce()
    {
        await using var f = new SessionFixture();
        var lead = f.Add("lead");
        lead.Extras["queue_held"] = true;
        var child = f.Add("child");
        child.Meta["parent_session_id"] = lead.Id;
        child.Meta["expectation"] = Data("""{"state":"expected","opened_at":0}""");
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(() =>
        {
            f.Sessions.Receive(child, new(AgentKind.TurnStarted, Data("""{"turn_id":"run"}""")));
            f.Sessions.Receive(child, new(AgentKind.ItemCompleted, Data("""
                {"id":"report","content":{"kind":"tool_call","name":"mcp__tcode_control__report_result",
                    "status":"failed","input":{"text":"Tests passed"},"output":"Missing receipt"}}
                """)));
            var end = new AgentEvent(AgentKind.TurnCompleted, Data("""{"turn_id":"run","status":"completed","usage":null}"""));
            f.Sessions.Receive(child, end);
            f.Sessions.Receive(child, end);
        });
        var delivered = lead.Extras["queue"]!.AsArray().Single()!;
        Assert.AreEqual("reported", (string?)child.Meta["expectation"]?["state"]);
        Assert.AreEqual("report", (string?)child.Meta["expectation"]?["delivered_item"]);
        StringAssert.Contains((string)delivered["text"]!, "Tests passed");
        Assert.AreEqual(1, delivered["reports"]!.AsArray().Count);
    }

    [TestMethod]
    public async Task AnExpiredLimitCannotStartAnotherAutomaticTurn()
    {
        await using var f = new SessionFixture();
        var state = f.Add("old-reset", "claude_code");
        f.Host.Settings["resume_on_limit_reset"] = true;
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(() =>
        {
            f.Sessions.Receive(state, new(AgentKind.Error, new() { ["message"] = "expired limit" }));
            f.Sessions.Receive(state, new(AgentKind.UsageLimitReached, new() { ["resets_at"] = Wire.Now / 1000 - 1 }));
            Assert.AreEqual(0, state.Extras["queue"]?.AsArray().Count ?? 0);
        });
    }

    [TestMethod]
    public async Task AProfileReceivesOneLimitNoticeAndEachThreadKeepsItsOwnResumeDeadline()
    {
        await using var f = new SessionFixture();
        f.Host.Settings["resume_on_limit_reset"] = true;
        var first = f.Add("first", "claude_code");
        var second = f.Add("second", "claude_code");
        var other = f.Add("other", "claude_code");
        other.Meta["profile_id"] = "work";
        var deadline = Wire.Now / 1000 + 1200;
        List<JsonObject> events = [];
        f.Host.Topic("runtime_events", _ => (JsonObject?)null);
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(() =>
        {
            _ = f.Host.Subscribe(new HostCall(HostPeer.Local, "runtime_events", new()), events.Add);
            first.Extras["turn_space"] = "project";
            foreach (var state in new[] { first, first, second, other })
            {
                f.Sessions.Receive(state, new(AgentKind.Error, new() { ["message"] = "usage limit" }));
                f.Sessions.Receive(state, new(AgentKind.UsageLimitReached, new() { ["resets_at"] = deadline }));
            }
        });
        Assert.AreEqual(2, events.Count(e => (string?)e["content"]?["content"]?["type"] == "usage_limit_reached"));
        foreach (var state in new[] { first, second, other })
        {
            var scheduled = state.Extras["queue"]!.AsArray().Single();
            Assert.AreEqual("server", (string?)scheduled?["origin"]);
            Assert.AreEqual("Continue from where you left off.", (string?)scheduled?["text"]);
            Assert.AreEqual(deadline, (long?)f.Sessions.Timeline(state).Entries[^1].Event["limit_resets_at"]);
            var status = await f.Topic("session_status", state.Id);
            Assert.AreEqual(deadline, (long?)status["queued_messages"]?[0]?["fire_at_unix_secs"]);
            Assert.AreEqual(deadline, (long?)status["activity"]?["wakes"]?["scheduled_at"]);
        }
        Assert.AreEqual("project", (string?)first.Extras["queue"]?[0]?["space"]);
        Assert.AreEqual(true, (bool?)(await f.Topic("session_status", first.Id))["queued_messages"]?[0]?["space_held"]);
    }

    [TestMethod]
    public async Task NativeRetryHoldsTheNextSendUntilTheRetryEnds()
    {
        await using var f = new SessionFixture();
        var state = f.Add("busy");
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(() =>
        {
            f.Sessions.Receive(state, new(AgentKind.TurnStarted, Data("""{"turn_id":"one"}""")));
            f.Sessions.Receive(state, new(AgentKind.TurnRetry, Data("""{"retry":{"turn_id":"one","retry_at":9999999999}}""")));
            f.Sessions.Receive(state, new(AgentKind.TurnCompleted, Data("""{"turn_id":"one","status":"failed","usage":null}""")));
        });
        var stale = await Assert.ThrowsAsync<ProtocolException>(() => f.Command("retry_turn", state.Id, """{"turn_id":"different"}"""));
        StringAssert.Contains(stale.Message, "can no longer be retried");
        await f.Command("send_turn", state.Id, """{"text":"follow-up","attachment_paths":[]}""");
        var status = await f.Topic("session_status", state.Id);
        Assert.AreEqual(false, (bool?)status["activity"]?["turn_running"]);
        Assert.AreEqual(true, (bool?)status["activity"]?["working"]);
        Assert.AreEqual("follow-up", (string?)status["queued_messages"]?[0]?["text"]);
        Assert.IsFalse(state.Records.Any(row => (string?)row["event"]?["type"] == "provider_start_failed"));
        await f.Host.OnHostAsync(() => f.Sessions.Receive(state, new(AgentKind.TurnRetry, new() { ["retry"] = null })));
        await f.WaitUntil(() => state.Records.Any(row => (string?)row["event"]?["type"] == "provider_start_failed"));
        Assert.IsNull(f.Sessions.Timeline(state).Retry);
        Assert.AreEqual(1, state.Extras["queue"]!.AsArray().Count);
        Assert.AreEqual(true, (bool?)state.Extras["queue_stranded"]);
    }

    [TestMethod]
    public async Task BackgroundListReplacesInferredItemsAndRetainsEndedMarkersUntilCompletion()
    {
        await using var f = new SessionFixture();
        var state = f.Add("tasks", "claude_code");
        await f.Host.StartAsync();
        Task Receive(AgentKind kind, string fields) => f.Host.OnHostAsync(() => f.Sessions.Receive(state, new(kind, Data(fields))));
        async Task<JsonObject> TaskRow()
            => (await f.Topic("session_status", state.Id))["background_tasks"]!.AsArray().Single()!.AsObject();

        await Receive(AgentKind.TurnStarted, """{"turn_id":"a"}""");
        await Receive(AgentKind.ItemStarted, """{"id":"shell","content":{"kind":"command_execution","status":"in_progress","command":"build","output":""}}""");
        await Receive(AgentKind.ItemBackgrounded, """{"item_id":"shell"}""");
        Assert.AreEqual(false, (bool?)(await TaskRow())["listed"]);
        await Receive(AgentKind.BackgroundTasksChanged, """{"count":1}""");
        await Receive(AgentKind.BackgroundTaskList, """{"tasks":[{"id":"process","name":"build","kind":"command","item_id":"shell","started_at":99}]}""");
        var listing = await TaskRow();
        Assert.AreEqual(true, (bool?)listing["listed"]);
        Assert.AreEqual("process", (string?)listing["task"]?["id"]);
        await Receive(AgentKind.TurnCompleted, """{"turn_id":"a","status":"completed","usage":null}""");
        Assert.AreEqual(1, (int?)(await f.Topic("session_status", state.Id))["activity"]?["background"]?["tasks"]);
        await Receive(AgentKind.BackgroundTaskList, """{"tasks":[]}""");
        Assert.AreEqual(true, (bool?)(await TaskRow())["ended"]);
        await Receive(AgentKind.ItemCompleted, """{"id":"shell","content":{"kind":"command_execution","status":"completed","command":"build","output":"ok"}}""");
        await Receive(AgentKind.BackgroundTasksChanged, """{"count":0}""");
        Assert.IsEmpty((await f.Topic("session_status", state.Id))["background_tasks"]!.AsArray());
        Assert.AreEqual("ok", (string?)f.Sessions.Timeline(state).Last("shell")?.Content["output"]);
    }

    [TestMethod]
    public async Task CompactionInvalidatesOnlyTheContextSampleAndPlanAndGoalRemainVisible()
    {
        await using var f = new SessionFixture();
        var state = f.Add("planning");
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(() =>
        {
            void Event(AgentKind kind, string fields) => f.Sessions.Receive(state, new(kind, Data(fields)));
            Event(AgentKind.TurnStarted, """{"turn_id":"a"}""");
            Event(AgentKind.GoalUpdated, """{"goal":{"objective":"Resolve conflicts","status":"active"}}""");
            Event(AgentKind.PlanUpdated, """{"steps":[{"step":"Rebase","status":"in_progress"}],"explanation":"Check branches"}""");
            Event(AgentKind.TokenUsage, """{"freshness":"current","context_window":120000,"total_processed_tokens":42}""");
            Event(AgentKind.TurnCompleted, """{"turn_id":"a","status":"completed","usage":{"freshness":"current","used_tokens":45,"turn_processed_tokens":5}}""");
            Event(AgentKind.ContextCompacted, """{"in_progress":true}""");
            Event(AgentKind.ContextCompacted, """{"in_progress":true}""");
            Event(AgentKind.ContextCompacted, """{"in_progress":false}""");
        });
        var timeline = f.Sessions.Timeline(state);
        Assert.AreEqual(2, timeline.Entries.Count(e => e.Kind == "context_compacted"));
        Assert.AreEqual(45L, (long?)timeline.Current?.Usage?["used_tokens"]);
        Assert.AreEqual(47L, (long?)timeline.Current?.Usage?["total_processed_tokens"]);
        var status = await f.Topic("session_status", state.Id);
        Assert.AreEqual("awaiting_observation", (string?)status["usage"]?["freshness"]);
        Assert.AreEqual(47L, (long?)status["usage"]?["total_processed_tokens"]);
        Assert.IsNull(status["usage"]?["used_tokens"]);
        Assert.AreEqual(120000L, (long?)status["context_window"]);
        Assert.AreEqual("Resolve conflicts", (string?)status["goal"]?["objective"]);
        var plan = await f.Topic("session_plan", state.Id);
        Assert.AreEqual("Check branches", (string?)plan["explanation"]);
        Assert.AreEqual("Rebase", (string?)plan["steps"]?[0]?["step"]);
    }
}
