using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class ProfileCheckTests
{
    [TestMethod]
    public void ProviderLabelsExposeOnlyThePublicAccountSummary()
    {
        var status = AccountStatus.Claude(JsonNode.Parse("""
            {"loggedIn":true,"authMethod":"claude_ai","subscriptionType":"pro","email":"a@example.org"}
            """)!.AsObject(), "Max 20x");
        Assert.AreEqual("Claude Max 20x Subscription", status.Text("label"));
        Assert.AreEqual("a@example.org", status.Text("email"));
        var account = AccountStatus.Codex(JsonNode.Parse("""
            {"account":{"type":"chatgpt","email":"b@example.org","planType":"pro_5x"}}
            """)!.AsObject());
        Assert.AreEqual("ChatGPT Pro 5x Subscription", account.Text("label"));
        Assert.AreEqual("Unauthenticated", AccountStatus.Codex(new JsonObject { ["account"] = null }).Text("status"));
        Assert.IsNull(AccountStatus.Codex(new()));
        Assert.AreEqual("a, b, c +1", AccountStatus.Pi(JsonNode.Parse("""
            {"d":{"type":"other"},"a":{"type":"other"},"c":{"type":"other"},"b":{"type":"other"},"ignored":{}}
            """)!.AsObject()).Text("label"));
        Assert.AreEqual("x", AccountStatus.OpenCode("""[{"id":"x","connections":[{}]},{"id":"z","connections":[]}]""").Text("label"));
        Assert.IsNull(AccountStatus.Cursor(new JsonObject { ["status"] = "unauthenticated" }, true));
        Assert.AreEqual("xAI API Key", AccountStatus.Grok("You are using XAI_API_KEY.\nModels").Text("label"));
        var thirdParty = new HarnessProfile(Harness.Get("claude_code"), "other", JsonNode.Parse("""
            {"env":[{"name":"ANTHROPIC_BASE_URL","value":"https://example.org"}]}
            """)!.AsObject(), new(), 0);
        var result = AccountStatus.Probed(thirdParty, "claude", "2.1.141 (Claude Code)", AccountStatus.Summary(false));
        Assert.AreEqual("MissingApiKey", result.Text("diagnostic"));
        Assert.AreEqual("2.1.318", result.Text("supported_from"));
        Assert.AreEqual("2.1.141", result.Text("version"));
    }

    [TestMethod]
    public void LoginParsesSplitDeviceOutputAndRepeatedManualPrompts()
    {
        var codex = new LoginOutput("codex");
        Assert.IsNull(codex.Feed("\u001b[32mOpen https://example.org"));
        Assert.IsNull(codex.Feed("/device\u001b[0m\n  ABC-"));
        var row = codex.Feed("123\n");
        Assert.AreEqual("awaiting_device", row.Text("type"));
        Assert.AreEqual("https://example.org/device", row.Object("content").Text("url"));
        Assert.AreEqual("ABC-123", row.Object("content").Text("code"));
        Assert.IsNull(codex.Feed("ABC-123\n"));
        Assert.DoesNotContain("ABC-123", codex.Failure("", 1));
        var claude = new LoginOutput("claude_code");
        Assert.IsNull(claude.Feed("https://example.org/complete\nPas"));
        Assert.AreEqual("awaiting_code", claude.Feed("te code >").Text("type"));
        Assert.IsNull(claude.Feed("\n"));
        Assert.AreEqual("awaiting_code", claude.Feed("Paste code >").Text("type"));
        Assert.AreEqual("expired", claude.Failure("error\nexpired\n", 1));
        Assert.AreEqual("awaiting_code", new LoginOutput("antigravity").Feed("Please paste the authorization code").Text("type"));
    }

    [TestMethod]
    public async Task MissingToolsAndLoginFailureAreScopedToTheSelectedProfile()
    {
        var root = Path.Combine(AppContext.BaseDirectory, "provider-tests", Guid.NewGuid().ToString("N"));
        try
        {
            await using var host = new HostRuntime(root);
            foreach (var provider in ProviderCapabilities.Native)
                host.Settings.Ensure("providers")[ProviderCapabilities.Key(provider)] =
                    new JsonObject { ["binary_path"] = Path.Combine(root, "missing") };
            host.Settings["profiles"] = JsonNode.Parse("""{"other":{"kind":"codex"}}""");
            host.Register(new ProviderModule());
            await host.StartAsync();
            await host.InvokeAsync(HostPeer.Local, "command", "refresh_provider_status", new());
            var target = new JsonObject { ["profile_id"] = "other" };
            await host.InvokeAsync(HostPeer.Local, "command", "start_provider_login", target);
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(8));
            JsonObject rows;
            while (true)
            {
                var state = (await host.InvokeAsync(HostPeer.Local, "subscribe", "providers", new(), timeout.Token)).Object("content")!;
                rows = state.Object("provider_snapshots")!;
                if (!state.Flag("providers_checking") && rows.Object("other").Object("login").Text("type") == "failed") break;
                await Task.Delay(15, timeout.Token);
            }
            Assert.HasCount(8, rows);
            Assert.IsTrue(rows.All(pair => pair.Value.Text("diagnostic") == "MissingCli"));
            Assert.IsNull(rows.Object("codex").Object("login"));
            await host.InvokeAsync(HostPeer.Local, "command", "cancel_provider_login", target);
            var snapshot = (await host.InvokeAsync(HostPeer.Local, "subscribe", "providers", new())).Object("content");
            Assert.IsNull(snapshot.Object("provider_snapshots").Object("other").Object("login"));
            var guest = (await host.InvokeAsync(new HostPeer("guest", SpaceId: "shared"), "subscribe", "providers", new())).Object("content");
            Assert.IsEmpty(guest.Object("provider_snapshots")!);
        }
        finally { if (Directory.Exists(root)) Directory.Delete(root, true); }
    }
}
