using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class ProviderModuleTests
{
    private readonly string root = Path.Combine(AppContext.BaseDirectory, "provider-tests", Guid.NewGuid().ToString("N"));

    [TestCleanup]
    public void Clean()
    {
        if (Directory.Exists(root)) Directory.Delete(root, true);
    }

    [TestMethod]
    public async Task LaunchChecksProfileWorkspaceAndBinaryBeforeAcceptingADelivery()
    {
        await using var host = new HostRuntime(root);
        host.Settings["providers"] = new JsonObject
        {
            ["claude"] = new JsonObject { ["binary_path"] = Path.Combine(root, "missing") },
            ["codex"] = new JsonObject { ["enabled"] = false }
        };
        host.Register(new ProviderModule());
        await host.StartAsync();
        var provider = host.Providers!;
        var events = new List<AgentEvent>();
        async Task Reject(ProviderLaunch launch, string code)
        {
            var error = await Assert.ThrowsExactlyAsync<ProtocolException>(
                () => provider.StartAsync(launch, events.Add, CancellationToken.None));
            Assert.AreEqual(code, error.Code);
        }
        await Reject(new("t", "codex", root), "provider_disabled");
        await Reject(new("t", "claude_code", root, ProfileId: "absent"), "unknown_profile");
        await Reject(new("t", "claude_code", root, ProfileId: "codex"), "invalid_profile");
        await Reject(new("t", "claude_code", Path.Combine(root, "deleted")), "workspace_unavailable");
        await Reject(new("t", "claude_code", root), "missing_cli");
        Assert.IsEmpty(events);
    }

    [TestMethod]
    public async Task SubscriptionRetainsWireVersionAndHidesPrivateAccountData()
    {
        await using var host = new HostRuntime(root);
        host.Settings["acp_agents"] = JsonNode.Parse("""{"local":{"id":"local","name":"Local","launch":{"kind":"custom","command":"/private/tool"}}}""");
        host.Register(new ProviderModule());
        await host.StartAsync();
        var local = await host.InvokeAsync(HostPeer.Local, "subscribe", "providers", new());
        var remote = await host.InvokeAsync(new("participant", SpaceId: "shared"), "subscribe", "providers", new());
        Assert.AreEqual("providers_replaced", local.Text("type"));
        Assert.AreEqual(8, local["content"].Rows("harnesses").Count());
        Assert.Contains("/private/tool", local.ToJsonString());
        Assert.DoesNotContain("/private/tool", remote.ToJsonString());
        Assert.IsEmpty(remote["content"]!.Object("provider_snapshots")!);
    }

    [TestMethod]
    public async Task AnUnavailablePreviousAccountIsARecoverableTransferFailure()
    {
        await using var host = new HostRuntime(root);
        host.Settings["providers"] = new JsonObject
        {
            ["claude"] = new JsonObject { ["binary_path"] = Environment.ProcessPath }
        };
        host.Register(new ProviderModule());
        await host.StartAsync();
        var launch = new ProviderLaunch("thread", "claude_code", root, ResumeId: "before",
            Extras: new JsonObject { ["transfer_from_profile_id"] = "gone" });
        var error = await Assert.ThrowsExactlyAsync<ProtocolException>(
            () => host.Providers!.StartAsync(launch, _ => { }, CancellationToken.None));
        Assert.AreEqual("profile_transfer_failed", error.Code);
    }
}
