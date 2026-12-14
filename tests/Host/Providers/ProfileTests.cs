using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class ProfileTests
{
    private readonly string root = Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, "provider-tests", Guid.NewGuid().ToString("N")));

    [TestCleanup]
    public void Clean()
    {
        if (Directory.Exists(root)) Directory.Delete(root, true);
    }

    [TestMethod]
    public async Task CreatingAProfileWithSharedEndpointSettingsKeepsTheProfileAndSkipsAccountLogin()
    {
        await using var host = new HostRuntime(root);
        host.Settings.Ensure("providers")["codex"] = JsonNode.Parse("""
            {"shared_env":[{"name":"OPENAI_BASE_URL","value":"https://example.org/v1"}]}
            """);
        host.Settings["providers"]!["codex"]!["binary_path"] = Path.Combine(root, "unavailable");
        host.Register(new ProviderModule());
        await host.StartAsync();
        var response = await host.InvokeAsync(HostPeer.Local, "command", "create_account_profile",
            new JsonObject { ["provider"] = "codex", ["name"] = "Alternate" });
        Assert.AreEqual("profile_id", response.Text("type"));
        Assert.AreEqual("alternate", response.Text("content"));
        var home = host.Settings.Object("profiles").Object("alternate").Text("home_path");
        Assert.IsTrue(Directory.Exists(home));
        var denied = await Assert.ThrowsExactlyAsync<ProtocolException>(() =>
            host.InvokeAsync(HostPeer.Local, "command", "start_provider_login", new JsonObject { ["profile_id"] = "alternate" }));
        Assert.AreEqual("no_account_login", denied.Code);
        await host.InvokeAsync(HostPeer.Local, "command", "delete_profile", new JsonObject { ["profile_id"] = "alternate" });
        Assert.IsFalse(Directory.Exists(home));
    }

    [TestMethod]
    public async Task ThirdPartyClaudeInheritsOnlyConfigurationAndDoesNotReplaceTheBuiltin()
    {
        await using var host = new HostRuntime(root);
        var original = Directory.CreateDirectory(Path.Combine(root, "original")).FullName;
        await File.WriteAllTextAsync(Path.Combine(original, "settings.json"),
            """{"apiKeyHelper":"ignored","env":{"ANTHROPIC_API_KEY":"native","VAR":"kept"}}""");
        await File.WriteAllTextAsync(Path.Combine(original, "CLAUDE.md"), "inherited");
        await File.WriteAllTextAsync(Path.Combine(original, ".credentials.json"), "{}");
        host.Settings["providers"] = new JsonObject
        {
            ["claude"] = new JsonObject { ["home_path"] = original, ["launch_args"] = "--name 'a b' --quiet" }
        };
        var profiles = new HarnessProfiles(host);
        profiles.Register();
        await host.InvokeAsync(HostPeer.Local, "command", "create_third_party_profile", JsonNode.Parse("""
            {"provider":"claude_code","name":"Claude","base_url":"https://models.example","api_key":"test-key","model":"local","inherit_config":true}
            """)!.AsObject());
        var profile = profiles.Resolve("claude-2");
        var command = await profiles.CommandAsync(profile, root, true);
        Assert.IsFalse(profile.AccountAvailable);
        Assert.AreEqual("test-key", command.Environment["ANTHROPIC_API_KEY"]);
        Assert.AreEqual("local", command.Environment["ANTHROPIC_MODEL"]);
        Assert.AreEqual("a b", command.Arguments[1]);
        Assert.DoesNotContain("test-key", host.Settings.ToJsonString());
        var home = command.Environment["CLAUDE_CONFIG_DIR"];
        Assert.AreNotEqual(original, home);
        Assert.IsFalse(File.Exists(Path.Combine(home, ".credentials.json")));
        Assert.AreEqual("inherited", await File.ReadAllTextAsync(Path.Combine(home, "CLAUDE.md")));
        var settings = JsonNode.Parse(await File.ReadAllTextAsync(Path.Combine(home, "settings.json")))!;
        Assert.IsTrue(JsonNode.DeepEquals(JsonNode.Parse("""{"env":{"VAR":"kept"}}"""), settings));
        await host.InvokeAsync(HostPeer.Local, "command", "delete_profile", new JsonObject { ["profile_id"] = "claude-2" });
        Assert.IsFalse(Directory.Exists(home));
        Assert.IsTrue(Directory.Exists(original));
        Assert.IsNull((await host.ReadSecretsAsync())["claude-2"]);
    }

    [TestMethod]
    public async Task LegacyAcpRowsAndAccountSecretsStayScopedAcrossChanges()
    {
        await using var host = new HostRuntime(root);
        host.Settings = JsonNode.Parse("""
            {"acp_agents":{"custom:one":{"id":"custom:one","name":"One","launch":{"kind":"custom","command":"local","args":["--stdio"]},"env":[["MODEL","one"]]}},
            "profiles":{"second":{"kind":"codex","env":[{"name":"SHARED","value":"private"}]}},
            "providers":{"codex":{"shared_env":[{"name":"SHARED","sensitive":true}]}}}
            """)!.AsObject();
        var profiles = new HarnessProfiles(host);
        profiles.Register();
        var initial = profiles.Resolve("codex");
        var acp = profiles.Acp("custom:one");
        await host.InvokeAsync(HostPeer.Local, "command", "set_profile_secret",
            new JsonObject { ["profile_id"] = "harness:codex", ["name"] = "SHARED", ["value"] = "shared" });
        Assert.IsFalse(profiles.Current(initial));
        Assert.IsTrue(profiles.Current(acp));
        Assert.AreEqual("one", (await profiles.CommandAsync(acp, root, true)).Environment["MODEL"]);
        Assert.AreEqual("shared", (await profiles.CommandAsync(profiles.Resolve("codex"), root)).Environment["SHARED"]);
        Assert.AreEqual("private", (await profiles.CommandAsync(profiles.Resolve("second"), root)).Environment["SHARED"]);
        await host.InvokeAsync(HostPeer.Local, "command", "update_profile_settings", JsonNode.Parse("""
            {"profile_id":"second","patch":{"kind":"set_harness_enabled","value":{"enabled":false}}}
            """)!.AsObject());
        Assert.IsFalse(profiles.Resolve("codex").Enabled);
        Assert.IsFalse(profiles.Resolve("second").Enabled);
        Assert.IsTrue(profiles.Resolve("claude").Enabled);
    }

    [TestMethod]
    public async Task DamagedSecretsAreReportedWithoutOverwritingTheOriginal()
    {
        await using var host = new HostRuntime(root);
        var profiles = new HarnessProfiles(host);
        profiles.Register();
        var path = Path.Combine(root, "secrets.json");
        await File.WriteAllTextAsync(path, "{\"codex\":");
        await Assert.ThrowsExactlyAsync<ProtocolException>(() => host.InvokeAsync(HostPeer.Local, "command", "set_profile_secret",
            new JsonObject { ["profile_id"] = "codex", ["name"] = "SETTING", ["value"] = "test" }));
        Assert.IsNotNull(profiles.SecretsUnreadable);
        Assert.AreEqual("{\"codex\":", await File.ReadAllTextAsync(path));
    }

    [TestMethod]
    public async Task NativeMcpProjectionOnlyExposesExecutableAndRemoteOrigin()
    {
        await using var host = new HostRuntime(root);
        host.Settings["providers"] = new JsonObject { ["codex"] = new JsonObject { ["home_path"] = root } };
        var profiles = new HarnessProfiles(host);
        profiles.Register();
        var profile = profiles.Resolve("codex");
        await File.WriteAllTextAsync(Path.Combine(root, "config.toml"), """
            [mcp_servers."local.name"]
            command = "local"
            args = ["--token=private"]
            [mcp_servers."local.name".env]
            SECRET = "private"
            [mcp_servers.remote]
            url = "https://user:private@host.example:8443/mcp?q=private"
            enabled = false
            """);
        var list = await NativeMcp.ListAsync(profile, await profiles.CommandAsync(profile, root), default);
        Assert.AreEqual(2, list.Count);
        Assert.AreEqual("local.name", list[0].Text("name"));
        Assert.AreEqual("local", list[0].Text("target"));
        Assert.AreEqual("https://host.example:8443", list[1].Text("target"));
        Assert.IsFalse(list[1].Flag("enabled", true));
        Assert.DoesNotContain("private", list.ToJsonString());
    }

    [TestMethod]
    public async Task NativeMcpDistinguishesAnUnconfiguredAccountFromMalformedOrUnsupportedConfiguration()
    {
        await using var host = new HostRuntime(root);
        host.Settings["providers"] = new JsonObject
        {
            ["codex"] = new JsonObject { ["home_path"] = root },
            ["claude"] = new JsonObject { ["home_path"] = root }
        };
        host.Register(new ProviderModule());
        await host.StartAsync();
        Task<JsonObject> List(string id) => host.InvokeAsync(HostPeer.Local, "query", "native_mcp_servers",
            new JsonObject { ["profile_id"] = id });
        Assert.IsEmpty((await List("codex"))["content"]!.AsArray());
        await File.WriteAllTextAsync(Path.Combine(root, "config.toml"), "[mcp_servers.remote]\nurl = \"must-not-appear-in-diagnostics");
        await File.WriteAllTextAsync(Path.Combine(root, ".claude.json"), "{\"mcpServers\":{\"must-not-appear-in-diagnostics\":");
        foreach (var id in new[] { "claude", "codex", "native:cursor", "absent" })
        {
            var failure = await Assert.ThrowsExactlyAsync<ProtocolException>(() => List(id));
            Assert.AreEqual("native_mcp_unreadable", failure.Code);
            Assert.DoesNotContain("must-not-appear-in-diagnostics", failure.Message);
        }
    }

    [TestMethod]
    public async Task RemoveAcpAgentClearsScopedCatalogSecretsAndStarsAndPreservesCustomBinary()
    {
        await using var host = new HostRuntime(root);
        var binary = Path.Combine(root, "keep");
        await File.WriteAllTextAsync(binary, "");
        host.Register(new ProviderModule());
        await host.StartAsync();
        await host.InvokeAsync(HostPeer.Local, "command", "add_custom_acp_agent",
            new JsonObject { ["name"] = "Unit", ["command"] = binary });
        var catalog = ((IProviderCatalog)host.Providers!).Catalog;
        var profile = catalog.Profiles.Single(row => row.Id == "custom:unit");
        await host.InvokeAsync(HostPeer.Local, "command", "toggle_favorite_model", new JsonObject
        {
            ["provider"] = "acp", ["acp_agent_id"] = profile.Id, ["model"] = "local"
        });
        await catalog.SetModelsAsync(profile, new JsonArray("entry"));
        await host.InvokeAsync(HostPeer.Local, "command", "set_profile_secret", new JsonObject
        {
            ["profile_id"] = profile.Slot, ["name"] = "X", ["value"] = "remove"
        });
        await host.InvokeAsync(HostPeer.Local, "command", "remove_acp_agent", new JsonObject { ["id"] = profile.Id });
        Assert.IsEmpty(host.Settings["favorite_models"]!.AsArray());
        Assert.IsEmpty(host.Settings["acp_agents"]!.AsObject());
        Assert.IsNull((await host.ReadSecretsAsync())[profile.Slot]);
        Assert.IsNull(catalog.AcpModels[profile.Id]);
        Assert.IsEmpty(Directory.GetFiles(root, "acp-catalog-*.json"));
        Assert.IsTrue(File.Exists(binary));
    }
}
