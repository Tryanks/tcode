using System.Text.Json.Nodes;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ScopedProviderTests
{
    [TestMethod]
    public async Task ScopedChoicesNameAuthorizedAgentsWithoutRevealingCommandsOrOtherAccounts()
    {
        using var profile = new TemporaryProfile();
        await using var host = new HostRuntime(profile.Root);
        host.Settings["acp_agents"] = JsonNode.Parse("""
            {"first":{"name":"Team","launch":{"kind":"custom","command":"/local/program"}},
             "second":{"name":"Private","launch":{"kind":"custom","command":"/private/program"}}}
            """);
        host.Settings["profiles"] = JsonNode.Parse("""{"work":{"kind":"codex","display_name":"Office account"}}""");
        host.Register(new PreferencesModule()).Register(new ProviderModule());
        await host.StartAsync();
        var policy = JsonNode.Parse("""
            {"agents":{"type":"only","content":[
              {"profile_id":"acp","models":{"type":"every"},"acp_agents":["first"]},
              {"profile_id":"work","models":{"type":"every"}}
            ]}}
            """)!.AsObject();
        var view = new HostPeer("guest", "tablet", SpaceId: "dev", Policy: policy);
        var snapshot = await host.InvokeAsync(view, "subscribe", "scope", new());
        var options = snapshot["content"]!["scope"]!["content"]!["providers"]!.AsArray();
        Assert.AreEqual(2, options.Count);
        var acp = options.Single(v => (string?)v!["provider"] == "acp")!;
        Assert.AreEqual("first", (string?)acp["acp_agent_id"]);
        Assert.AreEqual("Team", (string?)acp["name"]);
        Assert.AreEqual("Office account", (string?)options.Single(v => (string?)v!["profile_id"] == "work")!["name"]);
        Assert.DoesNotContain("Private", options.ToJsonString());
        Assert.DoesNotContain("program", options.ToJsonString());
        policy["agents"]!["content"]![0]!.AsObject().Remove("acp_agents");
        var removed = await host.InvokeAsync(view, "subscribe", "scope", new());
        Assert.AreEqual(1, removed["content"]!["scope"]!["content"]!["providers"]!.AsArray().Count);
    }
}
