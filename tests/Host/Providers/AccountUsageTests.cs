using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class AccountUsageTests
{
    private static JsonObject Parse(string kind, string payload)
        => AccountUsage.Parse(kind, JsonNode.Parse(payload)!.AsObject());

    [TestMethod]
    public void ClaudeUnderstandsBothQuotaFormatsAndKeepsTheLastGoodReading()
    {
        var usage = Parse("claude_code", """
            {"subscription_type":"max","rate_limits_available":true,"rate_limits":{
              "five_hour":{"utilization":12.0,"resets_at":"2026-01-02T03:00:00.000Z"},
              "seven_day":{"utilization":40.0,"resets_at":"2026-01-08T00:00:00.000Z"},
              "seven_day_opus":null,"seven_day_sonnet":{"utilization":5.0,"resets_at":null}}}
            """);
        usage["fetched_at"] = 7;
        var latest = AccountUsage.Combine(Parse("claude_code", """{"rate_limits_available":false}"""), usage);
        Assert.AreEqual("usage not available", latest.Text("error"));
        Assert.AreEqual(7, latest.Number("fetched_at"));
        Assert.AreEqual("max", latest.Text("plan"));
        var windows = latest.Rows("windows").ToArray();
        Assert.HasCount(3, windows);
        Assert.AreEqual(1767322800, windows[0].Number("resets_at"));
        Assert.AreEqual(1767830400, windows[1].Number("resets_at"));
        Assert.AreEqual("Sonnet", windows[2].Text("scope"));
        var grouped = Parse("claude_code", """
            {"rate_limits":{"limits":[
            {"group":"weekly","scope":{"model":{"display_name":"Opus"}},"percent":3},
            {"group":"weekly","percent":1},{"kind":"session","percent":10}]}}
            """);
        var current = grouped.Rows("windows").ToArray();
        Assert.AreEqual("five_hour", current[0].Text("kind"));
        Assert.IsNull(current[1].Text("scope"));
        Assert.AreEqual("Opus", current[2].Text("scope"));
    }

    [TestMethod]
    public void CodexNormalizesWindowOrderAndRetainsNonstandardIntervals()
    {
        var usage = Parse("codex", """
            {"rateLimits":{"planType":"plus","primary":{"usedPercent":30,"windowDurationMins":10080,"resetsAt":1767830400},
            "secondary":{"usedPercent":4,"windowDurationMins":300}}}
            """);
        Assert.AreEqual("plus", usage.Text("plan"));
        Assert.AreEqual("five_hour", usage.Rows("windows").First().Text("kind"));
        Assert.AreEqual("weekly", usage.Rows("windows").Last().Text("kind"));
        var special = Parse("codex", """{"rateLimits":{"primary":{"usedPercent":15,"windowDurationMins":90}}}""");
        Assert.AreEqual(90, special.Rows("windows").Single().Object("kind").Object("other").Number("minutes"));
    }

    [TestMethod]
    public void AntigravityGroupsRetainTheirOwnOrderedWindows()
    {
        var usage = Parse("antigravity", """
            {"status":"SUCCESS","command":{"data":{"groups":[
                {"name":"Gemini Models","buckets":[{"window":"weekly","remaining_fraction":0.75},{"window":"5h","remaining_fraction":0.6}]},
                {"name":"Other models","buckets":[{"window":"weekly","remaining_fraction":0.5},{"window":"5h","remaining_fraction":1.0}]}
            ]}}}
            """);
        var entries = usage.Rows("windows").ToArray();
        Assert.HasCount(4, entries);
        Assert.AreEqual("Gemini Models", entries[1].Text("scope"));
        Assert.AreEqual("Other models", entries[2].Text("scope"));
        CollectionAssert.AreEqual(new[] { 40d, 25d, 0d, 50d }, entries.Select(row => row["used_percent"]!.GetValue<double>()).ToArray());
    }
}
