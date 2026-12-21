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
    public async Task ModelSwitchesPreserveOtherEditsAndAcceptLegacyLists()
    {
        await using var host = new HostRuntime(root);
        host.Settings.Ensure("profiles")["work"] = new JsonObject { ["kind"] = "codex" };
        host.Settings.Ensure("acp_agents")["demo"] = new JsonObject { ["name"] = "Demo" };
        host.Register(new ProviderModule());
        await host.StartAsync();
        Task Edit(string json) => host.InvokeAsync(HostPeer.Local, "command", "update_profile_settings", JsonNode.Parse(json)!.AsObject());
        await Edit("""{"profile_id":"work","patch":{"kind":"set_hidden_models","value":["old","other"]}}""");
        await Edit("""{"profile_id":"work","patch":{"kind":"set_model_shown","value":{"model":"opus","shown":false}}}""");
        await Edit("""{"profile_id":"work","patch":{"kind":"set_model_shown","value":{"model":"old","shown":true}}}""");
        await host.InvokeAsync(HostPeer.Local, "command", "update_acp_agent",
            JsonNode.Parse("""{"id":"demo","patch":{"kind":"set_model_shown","model":"pro","shown":false}}""")!.AsObject());
        Assert.AreEqual("""["other","opus"]""", host.Settings["profiles"]!["work"]!["hidden_models"]!.ToJsonString());
        Assert.AreEqual("""["pro"]""", host.Settings["acp_agents"]!["demo"]!["hidden_models"]!.ToJsonString());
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
        var id = response.Required("content");
        Assert.StartsWith("alternate-", id);
        var home = host.Settings.Object("profiles").Object(id).Text("home_path");
        Assert.IsTrue(Directory.Exists(home));
        var denied = await Assert.ThrowsExactlyAsync<ProtocolException>(() =>
            host.InvokeAsync(HostPeer.Local, "command", "start_provider_login", new JsonObject { ["profile_id"] = id }));
        Assert.AreEqual("no_account_login", denied.Code);
        var catalog = ((IProviderCatalog)host.Providers!).Catalog;
        var profile = catalog.Profiles.Single(p => p.Id == id);
        await catalog.SetModelsAsync(profile, new JsonArray("model"));
        await catalog.SetCommandsAsync(profile, new JsonArray("cmd"));
        Assert.HasCount(1, Directory.GetFiles(root, "models-profile-*.json"));
        Assert.HasCount(1, Directory.GetFiles(root, "commands-codex-*.json"));
        await host.InvokeAsync(HostPeer.Local, "command", "delete_profile", new JsonObject { ["profile_id"] = id });
        Assert.IsFalse(Directory.Exists(home));
        Assert.IsEmpty(Directory.GetFiles(root, "models-profile-*.json"));
        Assert.IsEmpty(Directory.GetFiles(root, "commands-codex-*.json"));
        var recreated = await host.InvokeAsync(HostPeer.Local, "command", "create_account_profile",
            new JsonObject { ["provider"] = "codex", ["name"] = "Alternate" });
        Assert.AreNotEqual(id, recreated.Required("content"));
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
        var id = host.Settings["profiles"]!.AsObject().Single().Key;
        Assert.StartsWith("claude-", id);
        var profile = profiles.Resolve(id);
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
        await host.InvokeAsync(HostPeer.Local, "command", "delete_profile", new JsonObject { ["profile_id"] = id });
        Assert.IsFalse(Directory.Exists(home));
        Assert.IsTrue(Directory.Exists(original));
        Assert.IsNull((await host.ReadSecretsAsync())[id]);
    }

    [TestMethod]
    public void ClaudeTransfersOnlyTheSelectedTranscriptAndItsRelatedFiles()
    {
        var original = Path.Combine(root, "old");
        var target = Path.Combine(root, "new");
        void Save(string home, string path, string contents)
        {
            var file = Path.Combine(home, path);
            Directory.CreateDirectory(Path.GetDirectoryName(file)!);
            File.WriteAllText(file, contents);
        }
        string[] related = ["projects/work/first/subagents/child.jsonl", "tasks/first/1.json", "todos/first-agent-1.json",
            "plans/merge.md", "plans/merge-agent-2.md", "session-env/first/env", "file-history/first/revision"];
        string[] unrelated = ["projects/work/other.jsonl", "todos/other-agent-1.json", "plans/other.md",
            "plans/merged.md", "settings.json", "tasks/second/1.json"];
        foreach (string name in related.Concat(unrelated)) Save(original, name, name);
        const string transcript = "projects/work/first.jsonl";
        Save(original, transcript, "{\"slug\":\"merge\"}\n{}\n");
        Save(target, transcript, "outdated");
        AccountFiles.TransferClaude(original, target, "first");
        foreach (string name in related.Append(transcript))
            Assert.AreEqual(File.ReadAllText(Path.Combine(original, name)), File.ReadAllText(Path.Combine(target, name)));
        foreach (string name in unrelated) Assert.IsFalse(File.Exists(Path.Combine(target, name)));
        Assert.ThrowsExactly<FileNotFoundException>(() => AccountFiles.TransferClaude(original, target, "missing"));
        Assert.ThrowsExactly<InvalidDataException>(() => AccountFiles.TransferClaude(original, target, "../other"));
        AccountFiles.TransferClaude(original, original + Path.DirectorySeparatorChar, "first");
        if (!OperatingSystem.IsWindows())
        {
            string alias = Path.Combine(root, "alias");
            Directory.CreateSymbolicLink(alias, original);
            AccountFiles.TransferClaude(original, alias, "first");
        }
    }

    [TestMethod]
    public async Task RemovingOneProfileKeepsSharedCommandCachesAndExternalHomes()
    {
        await using var host = new HostRuntime(root);
        var shared = Directory.CreateDirectory(Path.Combine(root, "outside")).FullName;
        host.Settings.Ensure("providers")["codex"] = new JsonObject { ["home_path"] = shared };
        string id = new('a', 160);
        host.Settings.Ensure("profiles")[id] = new JsonObject { ["kind"] = "codex", ["home_path"] = shared };
        host.Register(new ProviderModule());
        await host.StartAsync();
        var catalog = ((IProviderCatalog)host.Providers!).Catalog;
        var other = catalog.Profiles.Single(p => p.Id == id);
        await catalog.SetModelsAsync(other, new JsonArray("private"));
        await catalog.SetCommandsAsync(other, new JsonArray("shared"));
        await host.InvokeAsync(HostPeer.Local, "command", "delete_profile", new JsonObject { ["profile_id"] = id });
        var builtin = catalog.Profiles.Single(p => p.Id == "codex");
        await catalog.ReadAsync(builtin);
        Assert.AreEqual("shared", catalog.Commands["codex"]![0]!.GetValue<string>());
        Assert.IsEmpty(Directory.GetFiles(root, "models-profile-*.json"));
        Assert.IsTrue(Directory.Exists(shared));
    }

    [TestMethod]
    public async Task ImportRecognisesOldClaudeHomesAndKeepsExplicitOverridesWhenTheHarnessChanges()
    {
        string Home(string id)
        {
            var home = Path.Combine(root, id);
            Directory.CreateDirectory(Path.Combine(home, ".claude"));
            return home;
        }

        var old = Home("old-home");
        var configured = Home("configured");
        var other = Home("other");
        Directory.CreateDirectory(Path.Combine(configured, "projects"));
        const string flags = """{"hasCompletedOnboarding":true}""";
        File.WriteAllText(Path.Combine(old, ".claude.json"), flags);
        var settings = JsonNode.Parse("""
            {
              "claude_binary":"first",
              "github":{"hosts":{" GitHub.COM ":{"enabled":true}}},
              "providers":{"claude":{"launch_args":"--quiet","default_permission":"manual"}},
              "profiles":{
                "one":{"kind":"claude_code","binary_path":"first","launch_args":"--quiet","future":{"enabled":true}},
                "two":{"kind":"claude_code","binary_path":"custom"},
                "three":{"kind":"codex"}
              }
            }
            """)!;
        settings["providers"]!["claude"]!["home_path"] = old;
        settings["profiles"]!["one"]!["home_path"] = old;
        settings["profiles"]!["two"]!["home_path"] = configured;
        settings["profiles"]!["three"]!["home_path"] = other;
        string file = Path.Combine(root, "settings.json");
        File.WriteAllText(file, settings.ToJsonString());
        await using (var host = await ApplicationHost.OpenAsync(root))
        {
            await host.InvokeAsync(HostPeer.Local, "command", "update_profile_settings", JsonNode.Parse("""
                {"profile_id":"claude","patch":{"kind":"set_binary_path","value":"second"}}
                """)!.AsObject());
        }
        await using var restored = await ApplicationHost.OpenAsync(root);
        var profiles = ((IProviderCatalog)restored.Providers!).Catalog.Profiles;
        HarnessProfile Find(string id) => profiles.Single(p => p.Id == id);
        var first = Find("one");
        Assert.AreEqual("second", first.Command(new(), root, false).Program);
        Assert.AreEqual("manual", first.DefaultPermission);
        Assert.AreEqual("custom", Find("two").Command(new(), root, false).Program);
        Assert.AreEqual(Path.Combine(old, ".claude"), (string?)Find("claude").Settings["home_path"]);
        Assert.AreEqual(Path.Combine(old, ".claude"), (string?)first.Settings["home_path"]);
        Assert.AreEqual(configured, (string?)Find("two").Settings["home_path"]);
        Assert.AreEqual(other, (string?)Find("three").Settings["home_path"]);
        Assert.AreEqual(flags, File.ReadAllText(Path.Combine(old, ".claude", ".claude.json")));
        Assert.IsTrue((bool?)first.Settings["future"]!["enabled"]);
        Assert.AreEqual("github", (string?)restored.Settings["source_control"]!["hosts"]!["github.com"]!["kind"]);
        Assert.AreEqual(settings.ToJsonString(), File.ReadAllText(file));
    }

    [TestMethod]
    public async Task EndpointEditsMergeOnTheHostAndChangeTheModelAndPickerTogether()
    {
        await using var host = new HostRuntime(root);
        host.Settings = JsonNode.Parse("""
            {"profiles":{"rail":{"kind":"claude_code","custom_models":["a","b","other"],
                "env":[{"name":"ANTHROPIC_MODEL","value":"a"},{"name":"TRAIN","value":"north"}]}}}
            """)!.AsObject();
        var profiles = new HarnessProfiles(host);
        profiles.Register();
        await host.StartAsync();
        Task Edit(string field, string? text) => host.InvokeAsync(HostPeer.Local, "command", "update_profile_settings",
            new JsonObject
            {
                ["profile_id"] = "rail",
                ["patch"] = new JsonObject { ["kind"] = "set_endpoint_field",
                    ["value"] = new JsonObject { ["field"] = field, ["text"] = text } }
            });
        await Edit("base_url", "https://models.example/v2/");
        await Edit("model", "c");
        var account = profiles.Resolve("rail");
        var launched = await profiles.CommandAsync(account, root, true);
        Assert.AreEqual("https://models.example/v2/", launched.Environment["ANTHROPIC_BASE_URL"]);
        Assert.AreEqual("north", launched.Environment["TRAIN"]);
        Assert.AreEqual("c", launched.Environment["ANTHROPIC_MODEL"]);
        CollectionAssert.AreEqual(new[] { "b", "other", "c" }, account.Settings.Strings("custom_models").ToArray());

        await Edit("model", "b");
        await Edit("model", "b");
        CollectionAssert.AreEqual(new[] { "b", "other" }, profiles.Resolve("rail").Settings.Strings("custom_models").ToArray());
        await Edit("model", null);
        account = profiles.Resolve("rail");
        CollectionAssert.AreEqual(new[] { "other" }, account.Settings.Strings("custom_models").ToArray());
        Assert.IsFalse(account.Settings.Rows("env").Any(row => row.Text("name") == "ANTHROPIC_MODEL"));
        await Assert.ThrowsExactlyAsync<ProtocolException>(() => Edit("key", "never store in profile"));
        await Assert.ThrowsExactlyAsync<ProtocolException>(() => Edit("base_url", "https://user:password@models.example/"));
        await Assert.ThrowsExactlyAsync<ProtocolException>(() => Edit("TRAIN", "south"));
        await Edit("key", null);
        var marker = profiles.Resolve("rail").Settings.Rows("env").Single(entry => entry.Text("name") == "ANTHROPIC_API_KEY");
        Assert.IsTrue(marker.Flag("sensitive"));
        Assert.AreEqual("", marker.Text("value"));
        Assert.AreEqual("https://models.example/v2/", (await profiles.CommandAsync(profiles.Resolve("rail"), root, true)).Environment["ANTHROPIC_BASE_URL"]);
        Assert.DoesNotContain("never store in profile", host.Settings.ToJsonString());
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
