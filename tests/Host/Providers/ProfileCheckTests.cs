using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class ProfileCheckTests
{
    [TestMethod]
    public async Task SignInAndUsageStayWithTheChosenHomeAcrossCancellationAndSignOut()
    {
        var root = Directory.CreateTempSubdirectory("tcode-accounts-");
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(55));
        var cancel = timeout.Token;
        try
        {
            await using var host = new HostRuntime(root.FullName);
            string west = root.CreateSubdirectory("West").FullName;
            string east = root.CreateSubdirectory("East").FullName;
            var cli = Path.Combine(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : ""));
            foreach (var provider in ProviderCapabilities.Native)
                host.Settings.Ensure("providers")[ProviderCapabilities.Key(provider)] =
                    new JsonObject { ["binary_path"] = Path.Combine(root.FullName, "missing") };
            host.Settings["provider_update_checks_disabled"] = true;
            host.Settings.Ensure("providers")["claude"] = new JsonObject
            {
                ["home_path"] = west, ["binary_path"] = cli,
                ["shared_env"] = new JsonArray(new JsonObject { ["name"] = "TCODE_FIXTURE_CLAUDE", ["value"] = "yes" })
            };
            host.Settings.Ensure("profiles")["east"] = new JsonObject { ["kind"] = "claude_code", ["home_path"] = east };
            host.Register(new ProviderModule());
            await host.StartAsync();

            Task<JsonObject> Command(string method, string? code = null) => host.InvokeAsync(HostPeer.Local, "command",
                method, new JsonObject { ["profile_id"] = "east", ["code"] = code }, cancel);
            async Task<JsonObject> Read(HostPeer peer) =>
                (await host.InvokeAsync(peer, "subscribe", "providers", new(), cancel)).Object("content")!;
            static JsonObject? East(JsonObject state) => state.Object("provider_snapshots").Object("east");
            async Task<JsonObject> Until(Func<JsonObject, bool> ready)
            {
                while (true)
                {
                    var state = await Read(HostPeer.Local);
                    if (ready(state)) return state;
                    await Task.Delay(30, cancel);
                }
            }
            bool Awaiting(JsonObject state) => East(state).Object("login").Text("type") == "awaiting_code";
            await Command("refresh_provider_status");
            await Until(s => !s.Flag("providers_checking"));
            await Command("start_provider_login");
            var prompt = await Until(Awaiting);
            Assert.AreEqual("https://login.example/rail", East(prompt).Object("login").Object("content").Text("url"));
            await Command("cancel_provider_login");
            var expired = await Assert.ThrowsAsync<ProtocolException>(() => Command("submit_provider_login_code", "coast"));
            Assert.AreEqual("login_expired", expired.Code);

            await Command("start_provider_login");
            await Until(Awaiting);
            await Command("submit_provider_login_code", "coast");
            var signed = await Until(s => East(s).Object("auth").Text("status") == "Authenticated" &&
                s.Object("provider_usage").Object("east").Rows("windows").Any());
            Assert.AreEqual("Claude Team Subscription", East(signed).Object("auth").Text("label"));
            Assert.AreEqual(OperatingSystem.IsMacOS() ? "SharedCredentials" : null, East(signed).Text("diagnostic"));
            var second = await Read(new HostPeer("tablet", DeviceId: "tablet"));
            Assert.AreEqual("coast@example.org", East(second).Object("auth").Text("email"));
            Assert.AreEqual("Unauthenticated", second.Object("provider_snapshots").Object("claude").Object("auth").Text("status"));
            Assert.IsEmpty((await Read(new HostPeer("viewer", ViewOnly: true))).Object("provider_usage")!);
            var usage = signed.Object("provider_usage").Object("east")!;
            Assert.AreEqual("Opus", usage.Rows("windows").Last().Text("scope"));
            Assert.AreEqual(new DateTimeOffset(2027, 5, 20, 13, 0, 0, TimeSpan.Zero).ToUnixTimeSeconds(),
                usage.Rows("windows").First().Number("resets_at"));
            Assert.AreEqual(27d, usage.Rows("windows").First()["used_percent"]!.GetValue<double>());
            await File.WriteAllTextAsync(Path.Combine(east, "five-hour-used"), "48", cancel);
            await Command("refresh_provider_usage");
            var checkedAccounts = await Until(s => s["provider_usage"]?["claude"] != null &&
                s["usage_checking"] is JsonArray { Count: 0 });
            var latest = checkedAccounts.Object("provider_usage").Object("east")!;
            Assert.AreEqual(48d, latest.Rows("windows").First()["used_percent"]!.GetValue<double>());
            await host.InvokeAsync(HostPeer.Local, "command", "update_profile_settings", new()
            {
                ["profile_id"] = "claude",
                ["patch"] = new JsonObject { ["kind"] = "set_enabled", ["value"] = new JsonObject { ["enabled"] = false } }
            }, cancel);
            await File.WriteAllTextAsync(Path.Combine(east, "offline"), "", cancel);
            await Command("refresh_provider_usage");
            var stale = (await Until(s => s.Object("provider_usage").Object("east").Text("error") != null))
                .Object("provider_usage").Object("east")!;
            Assert.IsTrue(JsonNode.DeepEquals(latest["windows"], stale["windows"]));
            Assert.AreEqual(latest.Number("fetched_at"), stale.Number("fetched_at"));
            var refreshed = await Until(s => s["usage_checking"] is JsonArray { Count: 0 });
            Assert.IsNull(refreshed["provider_usage"]?["claude"]);
            await Command("logout_provider");
            await Until(s => East(s).Object("auth").Text("status") == "Unauthenticated");
            var after = await Read(new HostPeer("tablet", DeviceId: "tablet"));
            Assert.IsNull(East(after).Object("auth").Text("email"));
            Assert.IsFalse(after.Object("provider_usage").Object("east").Rows("windows").Any());
        }
        finally { root.Delete(true); }
    }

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
