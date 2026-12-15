using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class PiContractTests
{
    [TestMethod]
    public async Task PiFinishesWithItsCheckpointAndRestoresExplicitThinkingOnBranchSwitch()
    {
        var root = Directory.CreateTempSubdirectory();
        try
        {
            var runtime = new ProviderModule();
            await using var host = new HostRuntime(root.FullName).Register(runtime);
            var path = Path.Join(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : ""));
            host.Settings["providers"] = new JsonObject { ["pi"] = new JsonObject { ["binary_path"] = path } };
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(15));
            var cancel = timeout.Token;
            await host.OnHostAsync(async () =>
            {
                var events = new List<AgentEvent>();
                TaskCompletionSource settled = new(TaskCreationOptions.RunContinuationsAsynchronously);
                void Receive(AgentEvent entry)
                {
                    events.Add(entry);
                    if (entry.Kind == AgentKind.TurnCompleted) settled.TrySetResult();
                }
                string? Level() => events.Last(e => e.Kind == AgentKind.ProviderOptions)
                    .Fields.Rows("selections").Single().Text("value");
                await using var run = await runtime.StartAsync(new("thread", "pi", root.FullName), Receive, cancel);
                Assert.AreEqual("medium", Level());
                await run.SendAsync(new(SessionVerb.SetOption, Selection("reasoningEffort", "high")), cancel);
                for (int n = 1; n <= 2; n++)
                {
                    settled = new(TaskCreationOptions.RunContinuationsAsynchronously);
                    await run.SendAsync(new(SessionVerb.SendTurn, new() { ["text"] = $"Leg {n}", ["delivery_id"] = n }), cancel);
                    await settled.Task.WaitAsync(cancel);
                    var completed = events.Last(e => e.Kind == AgentKind.TurnCompleted);
                    var point = events.TakeWhile(e => e != completed).Last(e => e.Kind == AgentKind.TurnCheckpoint);
                    Assert.AreEqual(completed.Fields.Text("turn_id"), point.Fields.Text("turn_id"));
                    Assert.AreEqual($"note-{n}", point.Fields.Text("checkpoint_id"));
                }
                var fields = new JsonObject { ["mode"] = "conversation", ["checkpoint_id"] = "note-2" };
                await run.SendAsync(new(SessionVerb.Rewind, fields), cancel);
                Assert.AreEqual("high", Level());
                fields["undo_token"] = events.Single(e => e.Kind == AgentKind.RewindCompleted).Fields.Required("undo_token");
                await run.SendAsync(new(SessionVerb.UndoRewind, fields), cancel);
                Assert.AreEqual("high", Level());
                Assert.HasCount(1, events.Where(e => e.Kind == AgentKind.RewindUndone));
                settled = new(TaskCreationOptions.RunContinuationsAsynchronously);
                await run.SendAsync(new(SessionVerb.SendTurn, new() { ["text"] = "Third", ["delivery_id"] = 3 }), cancel);
                await settled.Task.WaitAsync(cancel);
                Assert.IsTrue(events.Any(e => e.Kind == AgentKind.Warning && e.Fields.Text("message") == "Entries unavailable"));
                Assert.HasCount(3, events.Where(e => e.Kind == AgentKind.TurnCompleted));
                Assert.HasCount(2, events.Where(e => e.Kind == AgentKind.TurnCheckpoint));
            });
        }
        finally { root.Delete(true); }
    }

    [TestMethod]
    public async Task RejectedCompactionRestoresUsageInLiveAndReplayedHistory()
    {
        var events = new List<AgentEvent>();
        await using var session = new PiSession(ProviderRecording.Bind("pi", events));
        session.Event(ParseObject("""{"type":"compaction_start","reason":"manual"}""")!);
        session.Event(ParseObject("""{"type":"compaction_end","errorMessage":"Nothing to compact (session too small)"}""")!);
        var records = new List<JsonObject>
        {
            ParseObject("""{"event":{"type":"token_usage","freshness":"current","used_tokens":133,"context_window":128000}}""")!
        };
        records.AddRange(events.Select(entry => new JsonObject { ["event"] = entry.ToJson() }));
        var live = SessionTimeline.Fold(records[..2]);
        Assert.AreEqual("compacting", live.Usage.Text("freshness"));
        live.Apply(records[2]);
        foreach (var history in new[] { live, SessionTimeline.Fold(records) })
        {
            Assert.AreEqual("current", history.Usage.Text("freshness"));
            Assert.AreEqual(133L, history.Usage.Number("used_tokens"));
            Assert.AreEqual(128000L, history.Usage.Number("context_window"));
            Assert.AreEqual("warning", history.Entries.Last().Kind);
            Assert.HasCount(1, history.Entries.Where(entry => entry.Kind == "context_compacted"));
        }
    }

    [TestMethod]
    public void PiFiltersThinkingOptionsByModelAndDoesNotShareTheSelectedLevel()
    {
        var state = ParseObject("""{"model":{"provider":"west","id":"a/b"},"thinkingLevel":"xhigh"}""")!;
        var models = PiSession.Models(state, ParseObject("""
            {"models":[{"provider":"west","id":"a/b","reasoning":true,"thinkingLevelMap":{"off":null,"xhigh":"high"}},
                {"provider":"east","id":"a/b","reasoning":true},{"provider":"east","id":"small","reasoning":false}]}
            """)!);
        Assert.AreEqual("west/a/b", models[0].Text("id"));
        Assert.IsTrue(models[0].Flag("is_default"));
        Assert.IsFalse(models[1].Flag("is_default"));
        var west = models[0].Rows("options").Single();
        Assert.AreEqual("xhigh", west.Text("default_value"));
        Assert.IsFalse(west.Rows("options").Any(level => level.Text("value") is "off" or "max"));
        Assert.IsNull(models[1].Rows("options").Single().Text("default_value"));
        Assert.IsEmpty(models[2].Rows("options"));
    }

    [TestMethod]
    public void PiPromptsPreserveEditorMultilineValuesAndSelectionIds()
    {
        var editor = PiSession.Question(new JsonObject { ["method"] = "editor", ["id"] = "edit", ["prefill"] = "A\nB" });
        Assert.AreEqual("A\nB", editor.Text("prefill"));
        var select = PiSession.Question(new JsonObject { ["method"] = "select", ["id"] = "choice", ["options"] = new JsonArray("A", "B") });
        Assert.AreEqual("choice", select.Text("id"));
        Assert.AreEqual("B", select.Rows("options").Last().Text("label"));
        var input = PiSession.Question(new JsonObject { ["method"] = "input", ["id"] = "q", ["title"] = "Name", ["placeholder"] = "database" });
        Assert.AreEqual("Name (database)", input.Text("question"));
    }
    [TestMethod]
    public async Task PiMatchesStreamingBlocksAcrossRetriesAndCombinesToolAndRequestCosts()
    {
        var events = new List<AgentEvent>();
        await using var session = new PiSession(ProviderRecording.Bind("pi", events));
        void Feed(string line) => session.Event(ParseObject(line)!);

        Feed("""{"type":"agent_start"}""");
        Feed("""{"type":"message_start","message":{"role":"assistant","timestamp":1}}""");
        Feed("""{"type":"message_end","message":{"role":"assistant","timestamp":1,"stopReason":"error","errorMessage":"429"}}""");
        Feed("""{"type":"agent_end","willRetry":true}""");
        Feed("""{"type":"auto_retry_start","attempt":1,"maxAttempts":3,"errorMessage":"429"}""");
        Feed("""{"type":"agent_start"}""");
        Feed("""{"type":"message_start","message":{"role":"assistant","timestamp":1}}""");
        Feed("""{"type":"message_update","assistantMessageEvent":{"type":"thinking_delta","delta":"Checking","contentIndex":0}}""");
        Feed("""
            {"type":"message_end","message":{"role":"assistant","timestamp":1,"content":[{"type":"thinking","thinking":"Checking"}],
              "usage":{"input":12,"output":3,"cacheRead":4,"totalTokens":19,"cost":{"total":0.25}}}}
            """);
        Feed("""{"type":"message_end","message":{"role":"toolResult","usage":{"cost":{"total":0.125}}}}""");
        Feed("""{"type":"message_start","message":{"role":"assistant","timestamp":2}}""");
        Feed("""{"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"PONG","contentIndex":0}}""");
        Feed("""
            {"type":"message_end","message":{"role":"assistant","timestamp":2,"content":[{"type":"text","text":"PONG"}],
              "usage":{"input":20,"output":3,"cacheRead":4,"totalTokens":27,"cost":{"total":0.5}}}}
            """);
        Feed("""{"type":"auto_retry_end","success":true}""");
        Feed("""{"type":"agent_end"}""");
        Feed("""{"type":"agent_settled","aborted":false}""");
        Assert.AreEqual(1, events.Count(e => e.Kind == AgentKind.TurnStarted));
        Assert.AreEqual(1, events.Count(e => e.Kind == AgentKind.RequestRetry));
        Assert.IsFalse(events.Any(e => e.Kind == AgentKind.Error));
        var streamed = events.Where(e => e.Kind == AgentKind.Delta).Select(e => e.Fields.Text("item_id")).ToList();
        CollectionAssert.AreEqual(new[] { "pi-assistant-1-2:0", "pi-assistant-2:0" }, streamed);
        CollectionAssert.AreEqual(streamed, events.Where(e => e.Kind == AgentKind.ItemCompleted).Select(e => e.Fields.Text("id")).ToList());
        var final = events.Single(e => e.Kind == AgentKind.TurnCompleted).Fields;
        Assert.AreEqual("completed", final.Text("status"));
        Assert.AreEqual(27L, final.Object("usage").Number("used_tokens"));
        Assert.AreEqual(46L, final.Object("usage").Number("total_processed_tokens"));
        Assert.AreEqual(0.875, final["usage"]!["cost_usd"]!.GetValue<double>());
    }

    [TestMethod]
    public void PiSeparatesPageNoticesSearchContextAndLoadedTools()
    {
        var read = PiSession.ToolContent("read", ParseObject("""{"path":"src/main.cs","offset":40,"limit":2}"""),
            ParseObject("""{"content":[{"type":"text","text":"Run();\n}\n\n[48 more lines in file. Use offset=42 to continue.]"}]}"""), "completed");
        Assert.AreEqual("Run();\n}", read.Text("output"));
        Assert.AreEqual(40L, read.Object("family").Number("first_line"));
        Assert.AreEqual("[48 more lines in file. Use offset=42 to continue.]", read.Object("family").Text("note"));
        var grep = PiSession.ToolContent("grep", ParseObject("""{"pattern":"TODO","path":"src"}"""),
            ParseObject("""{"content":[{"type":"text","text":"a.cs-2- Run();\na.cs:3: // TODO: one\n\n[100 matches limit reached]"}]}"""), "completed");
        var hit = grep.Object("family").Rows("hits").Single();
        Assert.AreEqual(Path.Combine("src", "a.cs"), hit.Text("path"));
        Assert.AreEqual(3L, hit.Number("line"));
        Assert.AreEqual("// TODO: one", hit.Text("text"));
        var tools = PiSession.ToolContent("tool_search", ParseObject("""{"query":"browser"}"""),
            ParseObject("""{"details":{"loaded":["browser_open"]}}"""), "completed");
        Assert.AreEqual("browser_open", tools.Object("family").Strings("tools").Single());
        var edit = PiSession.ToolContent("write", ParseObject("""{"path":"new.txt","content":"fresh\r\n"}"""), null, "completed");
        Assert.AreEqual("+fresh", edit.Rows("changes").Single().Text("diff"));
    }
}
