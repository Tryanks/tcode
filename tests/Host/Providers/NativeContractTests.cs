using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class NativeContractTests
{
    [TestMethod]
    public void ActiveGoalResumesWhileAClosedGoalIsOnlyVisibleLive()
    {
        static JsonObject Event(JsonObject status)
        {
            status["condition"] = "measure change";
            status["type"] = "goal_status";
            return new JsonObject { ["type"] = "attachment", ["attachment"] = status };
        }

        var goal = ClaudeSession.FoldGoal(null, Event(new() { ["sentinel"] = true }), false);
        goal = ClaudeSession.FoldGoal(goal, Event(new() { ["reason"] = "waiting" }), false);
        Assert.AreEqual(1L, goal.Number("checks"));
        Assert.AreEqual("active", goal.Text("status"));
        var closed = Event(new() { ["met"] = true, ["iterations"] = 3, ["durationMs"] = 8500 });
        Assert.IsNull(ClaudeSession.FoldGoal(goal, closed, false));
        var live = ClaudeSession.FoldGoal(goal, closed, true);
        Assert.AreEqual("complete", live.Text("status"));
        Assert.AreEqual(3L, live.Number("checks"));
        Assert.AreEqual(8L, live.Number("time_used_secs"));
    }

    [TestMethod]
    public async Task TranscriptResumesAfterCompleteRecordsIncludingCrlfAndMultibyte()
    {
        var file = Path.Combine(AppContext.BaseDirectory, Guid.NewGuid() + ".jsonl");
        try
        {
            var reader = new TranscriptReader { Path = file };
            await File.WriteAllTextAsync(file, "{\"value\":\"漢字\"}\r\n{\"value\":\"in");
            var first = await reader.ReadAsync(null, CancellationToken.None);
            Assert.AreEqual("漢字", first.Single().Text("value"));
            await File.AppendAllTextAsync(file, "complete\"}\n");
            var second = await reader.ReadAsync(null, CancellationToken.None);
            Assert.AreEqual("incomplete", second.Single().Text("value"));
            Assert.IsEmpty(await reader.ReadAsync(null, CancellationToken.None));
            await File.WriteAllTextAsync(file, "{\"value\":\"next\"}\n");
            var next = await reader.ReadAsync(null, CancellationToken.None);
            Assert.AreEqual("next", next.Single().Text("value"));
        }
        finally { File.Delete(file); }
    }

    [TestMethod]
    public void ClaudeCatalogFiltersVersionsAndResolvesEffortWithoutAlteringUnknownModels()
    {
        var catalog = ClaudeModels.Bundled;
        var old = catalog.List(new Version(2, 1, 279));
        Assert.IsFalse(old.Any(entry => entry.Text("id") == "claude-opus-5-5"));
        var current = catalog.List(new Version(2, 1, 284));
        Assert.IsTrue(current.Any(entry => entry.Text("id") == "claude-opus-5-5"));
        var chosen = catalog.Resolve("opus", new JsonArray(Selection("reasoningEffort", "ultracode")));
        Assert.AreEqual("claude-opus-5-5", chosen.Id);
        Assert.AreEqual("xhigh", chosen.Effort);
        Assert.IsTrue(chosen.Flags.Flag("ultracode"));
        Assert.AreEqual("enterprise-x[1m]", catalog.Resolve("enterprise-x[1m]", []).Id);
        var window = current.Single(row => row.Text("id") == "claude-opus-5-5")
            .Rows("options").Single(option => option.Text("id") == "contextWindow");
        Assert.AreEqual("auto", window.Text("default_value"));
        Assert.AreEqual("1M", window.Rows("options").Last().Text("label"));
        Assert.AreEqual(100000L, window.Number("minimum"));
        Assert.AreEqual(400000L, catalog.Resolve("opus", new JsonArray(Selection("contextWindow", 400000))).Flags.Number("autoCompactWindow"));
        Assert.IsNull(CodexApi.Window("999999999999999999m"));
    }

    [TestMethod]
    public void ElicitationPreservesTypedValuesAndLabelsForBothNativeFormats()
    {
        var schema = ParseObject("""
            {"required":["priority"],"properties":{"priority":{"type":"integer"},"extras":{"type":"array",
             "items":{"anyOf":[{"title":"Text","const":"txt"},{"title":"Images","const":"img"}]}},"copy":{"type":"boolean"}}}
            """)!;
        foreach (var codex in new[] { false, true })
        {
            var form = new ProviderForm(new JsonObject { [codex ? "requestedSchema" : "requested_schema"] = schema.Copy() }, codex);
            Assert.AreEqual("decline", form.Answer(new()).Text("action"));
            var result = form.Answer(new()
            {
                ["priority"] = "5", ["extras"] = new JsonArray("Images", "Text"), ["copy"] = codex ? "Yes" : "true"
            }).Object("content");
            Assert.AreEqual(5L, result.Number("priority"));
            Assert.AreEqual("img,txt", string.Join(',', result.Strings("extras")));
            Assert.IsTrue(result.Flag("copy"));
        }
    }

    [TestMethod]
    public void CodexPolicyDistinguishesNamedReadOnlyAndUnsupportedActiveProfiles()
    {
        Assert.AreEqual("dev", CodexApi.Permission("profile:dev", true).Text("permissions"));
        var read = CodexApi.Permission("read_only", true);
        Assert.AreEqual("read_only", CodexApi.EffectivePermission(read));
        Assert.IsFalse(read.Object("sandboxPolicy").Flag("networkAccess"));
        Assert.AreEqual("auto_review", CodexApi.EffectivePermission(CodexApi.Permission("auto_review", true)));
        var unknown = CodexApi.EffectivePermission(new());
        var permissions = CodexApi.Permissions([], unknown);
        Assert.IsNotNull(permissions.Rows("options").Single(option => option.Text("value") == unknown).Text("unavailable"));
    }

    [TestMethod]
    public void ClaudeUsesTheLastExplicitPermissionModeWhenOverriddenOnTheCommandLine()
    {
        Assert.AreEqual("default", ClaudeSession.PermissionMode("default", []));
        Assert.AreEqual("plan", ClaudeSession.PermissionMode("default", ["--permission-mode", "plan"]));
        Assert.AreEqual("auto", ClaudeSession.PermissionMode("default", ["--permission-mode", "plan", "--permission-mode=auto"]));
    }

    [TestMethod]
    public void CodexPreservesHiddenModelEffortsAndExposesOnlyRealWindowPresets()
    {
        var entries = JsonNode.Parse("""
            [{"model":"gpt-6.1-terra","isDefault":true,"defaultReasoningEffort":"high",
              "supportedReasoningEfforts":[{"reasoningEffort":"xhigh"},{"reasoningEffort":"high"}],
              "serviceTiers":[{"id":"special","name":" Fast "}],"defaultServiceTier":"retired"},
             {"model":"hidden","hidden":true,"defaultReasoningEffort":"low"},
             {"model":"local"}]
            """)!.AsArray();
        var cache = JsonNode.Parse("""
            {"models":[{"slug":"gpt-6.1-terra","context_window":400000,"max_context_window":100000},
                       {"slug":"local","max_context_window":1000000}]}
            """)!.AsObject();
        var catalog = new CodexModels(entries, cache);
        Assert.HasCount(2, catalog.Visible);
        Assert.AreEqual("GPT-6.1-Terra", catalog.Visible[0].Text("display_name"));
        var options = catalog.Visible[0].Rows("options").ToDictionary(o => o.Required("id"));
        Assert.AreEqual("Extra High", options["reasoningEffort"].Rows("options").First().Text("label"));
        Assert.AreEqual("fast", options["serviceTier"].Rows("options").Last().Text("speed"));
        Assert.AreEqual("default", options["serviceTier"].Text("default_value"));
        Assert.AreEqual("400k", options["contextWindow"].Rows("options").Single().Text("value"));
        Assert.IsEmpty(catalog.Visible[1].Rows("options").Single().Rows("options").ToList());
        Assert.AreEqual("low", catalog.Effort("hidden", "medium"));
        Assert.AreEqual("high", catalog.Effort("local", null));
        Assert.AreEqual("max", catalog.Effort("local", "max"));
        Assert.AreEqual("xhigh", catalog.Effort(catalog.Default, "xhigh"));
        Assert.AreEqual("high", catalog.Effort(catalog.Default, "max"));
    }

    [TestMethod]
    public async Task CodexReportsInheritedSettingsAndRejectsThemAsNewPermissionRequests()
    {
        var events = new List<AgentEvent>();
        await using var session = new CodexSession(ProviderRecording.Bind("codex", events));
        await session.ReceiveAsync(JsonNode.Parse("""
            {"method":"thread/settings/updated","params":{"threadSettings":{
               "model":"hidden","effort":"high","approvalPolicy":{"granular":{}},"approvalsReviewer":"guardian_subagent",
               "sandboxPolicy":{"type":"externalSandbox"}}}}
            """)!.AsObject());
        var message = events.Single(e => e.Kind == AgentKind.ProviderOptions).Fields;
        var selections = message["selections"]!.AsArray();
        Assert.AreEqual("high", selections.Selected("reasoningEffort"));
        Assert.AreEqual("default", selections.Selected("serviceTier"));
        var current = selections.Selected("permissions");
        var descriptor = message.Rows("descriptors").Single().Rows("options").Single(o => o.Text("value") == current);
        Assert.AreEqual("Inherited permission configuration", descriptor.Text("unavailable"));
        var summary = descriptor.Object("summary");
        Assert.AreEqual("external", summary.Text("sandbox"));
        Assert.AreEqual("granular", summary.Text("approval"));
        Assert.AreEqual("auto_review", summary.Text("reviewer"));
        await Assert.ThrowsExactlyAsync<ProtocolException>(() => session.SendAsync(new(SessionVerb.SetOption,
            new JsonObject { ["id"] = "permissions", ["value"] = current }), default));
    }

    [TestMethod]
    public async Task CodexKeepsCumulativeUsageSeparateAndCancelsDeferredBackgroundReadsOnClose()
    {
        var events = new List<AgentEvent>();
        await using var session = new CodexSession(ProviderRecording.Bind("codex", events));
        await session.ReceiveAsync(JsonNode.Parse("""
            {"method":"turn/started","params":{"turn":{"id":"turn-1"}}}
            """)!.AsObject());
        await session.ReceiveAsync(JsonNode.Parse("""
            {"method":"thread/tokenUsage/updated","params":{"tokenUsage":{"total":{"totalTokens":123},
             "last":{"totalTokens":12,"inputTokens":8,"cachedInputTokens":2,"outputTokens":4},"modelContextWindow":200000}}}
            """)!.AsObject());
        await session.ReceiveAsync(JsonNode.Parse("""
            {"method":"turn/completed","params":{"turn":{"id":"turn-1","status":"completed","durationMs":1000}}}
            """)!.AsObject());
        var usage = events.Single(e => e.Kind == AgentKind.TurnCompleted).Fields.Object("usage");
        Assert.AreEqual(12L, usage.Number("used_tokens"));
        Assert.AreEqual(123L, usage.Number("total_processed_tokens"));
        Assert.AreEqual(1000L, usage.Number("duration_ms"));
        Assert.IsNull(usage.Number("turn_processed_tokens"));
    }
}
