using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
public sealed class ContextWindowTests
{
    [TestMethod]
    public void CustomTokenCountsUseTheProvidersUnitsAndRejectOverflow()
    {
        foreach (var text in new[] { "200", "200k", " 200K ", "200000" })
            Assert.AreEqual((ulong?)200_000, Workspace.ParseContextTokens(JsonValue.Create(text)));
        Assert.AreEqual((ulong?)200, Workspace.ParseContextTokens(JsonValue.Create(200)));
        Assert.AreEqual((ulong?)1_000_000, Workspace.ParseContextTokens(JsonValue.Create("1M")));
        foreach (var text in new[] { "", "-1", "2.3k", "9999999999999999999m" })
            Assert.IsNull(Workspace.ParseContextTokens(JsonValue.Create(text)));
    }

    [TestMethod]
    public void ContextUsageHidesUnobservedTokensAndUsesTheSessionCapacity()
    {
        var status = JsonNode.Parse("""{"context_window":100000,"usage":{"freshness":"current","used_tokens":2345,"context_window":200000}}""")!;
        Assert.AreEqual((2345UL, 100000UL, 2.345), Workspace.ContextUsage(status));
        status["usage"]!["freshness"] = "awaiting_observation";
        var unknown = Workspace.ContextUsage(status);
        Assert.IsNull(unknown.Used);
        Assert.IsNull(unknown.Percent);
        Assert.AreEqual((ulong?)100000, unknown.Capacity);
        status["usage"]!["freshness"] = "last_known";
        status["usage"]!["used_tokens"] = 245000;
        Assert.AreEqual((double?)100, Workspace.ContextUsage(status).Percent);
        status["context_window"] = 0;
        Assert.IsNull(Workspace.ContextUsage(status).Percent);
    }
}
