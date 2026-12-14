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
}
