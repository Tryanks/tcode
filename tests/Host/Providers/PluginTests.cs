using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class PluginTests
{
    [TestMethod]
    public void AvailableDirectoryMergesEntriesByExactIdWithoutLosingInstalledScopes()
    {
        var rows = JsonNode.Parse("""
            {
              "installed":[{"id":"notes@lab","scope":"user","version":"1","enabled":false}],
              "available":[
                {"pluginId":"notes@lab","name":"notes","marketplaceName":"lab","description":"Local notes"},
                {"pluginId":"notes@other","name":"notes","marketplaceName":"other"},
                {"pluginId":"notes@other","name":"notes","marketplaceName":"other","description":"Independent listing"}
              ]
            }
            """)!.AsObject();
        var result = PluginDriver.ClaudePlugins(rows, [], null).Entries;
        Assert.HasCount(2, result);
        Assert.AreEqual("Local notes", result[0].Text("description"));
        Assert.AreEqual(false, (bool?)result[0].Rows("installations").Single()["scope_enabled"]);
        Assert.AreEqual("Independent listing", result[1].Text("description"));
        Assert.IsEmpty(result[1].Rows("installations"));
        Assert.AreEqual("install", result[1].Rows("actions").Single().Text("type"));
    }

    [TestMethod]
    public void ClaudeDistinguishesUserProjectManagedAndOtherInstallations()
    {
        var rows = JsonNode.Parse("""
            {
              "installed":[
                {"id":"alpha@mkt","scope":"user","version":"1.0.0","enabled":true,"mcpServers":{"docs":{"url":"ignored"}}},
                {"id":"alpha@mkt","scope":"project","version":"1.1.0","enabled":true,"projectEnabled":false},
                {"id":"beta@mkt","scope":"local","projectPath":"elsewhere","enabled":true},
                {"id":"managed@mkt","scope":"managed","enabled":false}
              ],
              "available":[{"pluginId":"gamma@mkt","name":"gamma","marketplaceName":"mkt","source":{"source":"command"}}]
            }
            """)!.AsObject();
        rows["installed"]![1]!["projectPath"] = AppContext.BaseDirectory;
        var markets = JsonNode.Parse("""[{"name":"mkt","source":"directory","path":"plugins"}]""")!.AsArray();
        var listing = PluginDriver.ClaudePlugins(rows, markets, AppContext.BaseDirectory);
        var alpha = listing.Entries[0];
        Assert.IsNull(alpha.Text("version"));
        Assert.IsNull(alpha["installations"]![0]!["scope_enabled"]);
        Assert.AreEqual(false, (bool?)alpha["installations"]![1]!["scope_enabled"]);
        Assert.AreEqual("docs", alpha.Object("declared").Strings("mcp_servers").Single());
        Assert.IsTrue(alpha.Rows("actions").Any(row => row.Text("scope") == "project" && row.Text("type") == "enable"));
        Assert.IsTrue(listing.Entries[1].Rows("installations").Single().Flag("other_project"));
        Assert.IsTrue(listing.Entries[1].Rows("actions").All(row => row.Text("type") == "install"));
        Assert.IsFalse(listing.Entries[2].Rows("actions").Any(row => row.Text("type") == "uninstall"));
        Assert.AreEqual("command", listing.Entries[3].Object("source").Text("kind"));
        Assert.HasCount(3, listing.Removal("mkt")!);
        Assert.HasCount(1, PluginDriver.ClaudePlugins(rows, markets, null).Entries[3].Rows("actions").ToList());
        PluginDriver.ClaudeDetails(alpha, """
            Description: Alpha

            Component inventory
              Skills (2)  greet, hello
              Hooks (1)  SessionStart  (harness-only)
              LSP servers (0)

            Projected token cost
              Always-on:   ~32 tok   added to every session
            """);
        Assert.AreEqual("Alpha", alpha.Text("description"));
        Assert.AreEqual("~32 tok", alpha.Text("always_on"));
        Assert.AreEqual("SessionStart", alpha.Object("declared").Strings("hooks").Single());
        Assert.HasCount(0, alpha["diagnostics"]!.AsArray());
        PluginDriver.ClaudeDetails(alpha, "Component inventory\nSkills (2) only one\n");
        Assert.AreEqual("details", (string?)alpha["diagnostics"]![0]![0]);
    }

    [TestMethod]
    public void CommandSourcesAndGrokTrustRequireTheActualNativeChallenge()
    {
        var refused = PluginDriver.ClaudeResult(new(1, """
            This source runs a command.
            {"failureCode":"command_source_refused","shownCommand":{"command":"echo gamma","sha256":"ef12","mode":"copy"}}
            """, ""));
        Assert.AreEqual("echo gamma", refused.Acceptance?.Command);
        Assert.AreEqual("This source runs a command.", refused.Acceptance?.NativeText);
        var request = new JsonObject { ["scope"] = "user", ["entry_id"] = "gamma@mkt" };
        Assert.IsFalse(ProviderPluginCommand.Arguments("claude_code", "install_provider_plugin", request)!.Contains("--accept-command"));
        var accepted = ProviderPluginCommand.Arguments("claude_code", "install_provider_plugin", request, refused.Acceptance?.Hash)!;
        Assert.AreEqual("--accept-command", accepted[^2]);
        Assert.AreEqual("ef12", accepted[^1]);
        const string warning = "To proceed, re-run with --trust:\n  grok plugin install alpha@mkt --trust";
        var first = PluginDriver.GrokTrust(warning);
        Assert.AreEqual("grok plugin install alpha@mkt --trust", first?.Command);
        Assert.AreNotEqual(first?.Hash, PluginDriver.GrokTrust("Changed repository.\n" + warning)?.Hash);
        Assert.IsNull(PluginDriver.GrokTrust("Plugin alpha not found."));
        Assert.IsNull(PluginDriver.GrokTrust("re-run with --trust:\n  grok plugin install alpha@mkt"));
        var grok = PluginDriver.GrokPlugins(JsonNode.Parse("""
            [{"name":"alpha","repo_key":"one","marketplace":"mkt","status":"installed"},
             {"name":"beta","repo_key":"one","marketplace":"mkt","status":"installed"}]
            """)!.AsArray(), JsonNode.Parse("""[{"name":"mkt","kind":"local","source":{"path":"/tmp"}}]""")!.AsArray());
        Assert.IsTrue(grok.Entries.All(entry => entry.Rows("actions").Single().Text("type") == "update"));
        Assert.AreEqual("1.1.0", (string?)PluginDriver.GrokUpdate("alpha: updated (1.0.0 -> 1.1.0)").Diagnostics[2]![1]);
    }

    [TestMethod]
    public void CodexMergesInstalledAndAdvertisedItemsAndProtectsMarketRemoval()
    {
        var listed = JsonNode.Parse("""
            {"marketplaces":[{"name":"mkt","plugins":[{"id":"alpha@mkt","name":"alpha","installed":false},
              {"id":"beta@mkt","name":"beta","installed":false,"installPolicy":"NOT_AVAILABLE"}]}]}
            """)!.AsObject();
        var installed = JsonNode.Parse("""
            {"marketplaces":[{"name":"mkt","plugins":[
              {"id":"alpha@mkt","name":"alpha","version":"2","localVersion":"1","enabled":true,"installed":true}]}]}
            """)!.AsObject();
        var settings = JsonNode.Parse("""
            {"config":{"marketplaces":{"mkt":{"source":"directory","source_type":"local"},"unused":{},"openai-bundled":{}}}}
            """)!.AsObject();
        var hooks = JsonNode.Parse("""
            {"data":[{"hooks":[{"pluginId":"alpha@mkt","eventName":"sessionStart","trustStatus":"modified"},
              {"pluginId":"beta@mkt","eventName":"other","trustStatus":"untrusted"}]}]}
            """)!.AsObject();
        var root = Path.Combine(AppContext.BaseDirectory, "plugins", "cache", "mkt", "alpha", "1");
        hooks["data"]![0]!["hooks"]![0]!["sourcePath"] = Path.Combine(root, "hooks", "hooks.json");
        var result = PluginDriver.CodexPlugins(listed, installed, settings, new(), hooks);
        var alpha = result.Entries[0];
        Assert.AreEqual("2", alpha.Text("latest_version"));
        Assert.AreEqual(root, alpha.Rows("installations").Single().Text("location"));
        Assert.AreEqual("1", alpha.Rows("installations").Single().Text("version"));
        Assert.AreEqual("sessionStart", alpha.Object("declared").Strings("untrusted_hooks").Single());
        Assert.IsTrue(alpha.Rows("actions").Any(row => row.Text("type") == "disable"));
        Assert.IsFalse(result.Entries[1].Rows("actions").Any());
        Assert.IsNull(result.Removal("openai-bundled"));
        Assert.IsNull(result.Removal("mkt"));
        Assert.HasCount(0, result.Removal("unused")!);
        Assert.AreEqual("plugins.\"a.b@mkt\".enabled", ProviderPluginCommand.EnabledKey("a.b@mkt"));
        Assert.IsNull(ProviderPluginCommand.EnabledKey("a\".b@mkt"));
        var request = new JsonObject { ["scope"] = "user", ["entry_id"] = "alpha@mkt", ["enabled"] = false };
        var disable = PluginChange.Parse("set_provider_plugin_enabled", request);
        Assert.IsTrue(disable.Offered("codex", result, false));
        request["enabled"] = true;
        Assert.IsFalse(PluginChange.Parse("set_provider_plugin_enabled", request).Offered("codex", result, false));
    }

    [TestMethod]
    public void SourceBasedListingsRespectScopeAndRetainPerPackageErrors()
    {
        const string packages = """
            User packages:
              npm:pi-extmgr (filtered)
                /home/me/.pi/agent/npm/node_modules/pi-extmgr
              ../tools/my-ext
                /home/me/.pi/tools/my-ext

            Project packages:
              npm:pi-extmgr
                /work/proj/.pi/npm/node_modules/pi-extmgr
            """;
        var pi = PluginDriver.PiPlugins(packages, true);
        Assert.HasCount(2, pi.Entries);
        Assert.HasCount(2, pi.Entries[0].Rows("installations").ToList());
        Assert.AreEqual("/home/me/.pi/tools/my-ext", pi.Entries[1].Text("id"));
        Assert.AreEqual("user", PluginDriver.PiPlugins(packages, false).Entries[0].Rows("installations").Single().Text("scope"));
        Assert.Contains("Packages:", PluginDriver.PiPlugins("Packages:\n  alpha", true).Errors.Single());
        var oc = PluginDriver.OpenCodePlugins(["opencode-wakatime", "broken@1.3.0"],
            "ID                 VERSION  SOURCE\nopencode.wakatime  1.4.0    opencode-wakatime\n-                  -        broken@1.3.0\n",
            "Server\n  opencode.wakatime 1.4.0 (current)\n  broken@1.3.0 (check failed)\n");
        Assert.AreEqual("1.4.0", oc.Entries[0].Text("version"));
        Assert.Contains("check failed", oc.Entries[1].Strings("errors").Single());
        var ag = PluginDriver.AntigravityPlugins("""
            [{"name":"demo","enabled":false,"source":"antigravity-plugins-official","skills":["demo"]}]
            """).Entries.Single();
        Assert.AreEqual("demo@antigravity-plugins-official", ag.Text("id"));
        Assert.AreEqual("demo", ag.Object("declared").Strings("skills").Single());
        var fields = new JsonObject { ["entry_id"] = "npm:pi-extmgr", ["scope"] = "project" };
        Assert.AreEqual("pi install npm:pi-extmgr -l --approve", ProviderPluginCommand.Preview("pi", null, "install_provider_plugin", fields));
        Assert.IsFalse(PluginChange.Parse("install_provider_plugin", fields).Offered("pi", pi, false));
        fields["entry_id"] = "--trust";
        Assert.IsNull(ProviderPluginCommand.Preview("pi", null, "install_provider_plugin", fields));
        fields["entry_id"] = "rail-notes";
        fields["scope"] = "user";
        Assert.AreEqual("opencode plugin update rail-notes",
            ProviderPluginCommand.Preview("open_code", null, "update_provider_plugin", fields));
        Assert.AreEqual("opencode plugin add rail-notes",
            ProviderPluginCommand.Preview("open_code", null, "install_provider_plugin", fields));
        Assert.AreEqual("opencode plugin remove rail-notes",
            ProviderPluginCommand.Preview("open_code", null, "uninstall_provider_plugin", fields));
    }

    [TestMethod]
    public async Task OpenCodeChecksAndUpdatesServerAndTuiPackagesOnAPrivateEndpoint()
    {
        var root = Directory.CreateTempSubdirectory("opencode-plugins-");
        try
        {
            var cli = Path.Combine(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : ""));
            var command = new HarnessCommand(cli, [], new Dictionary<string, string>(), root.FullName, []);
            var profile = new HarnessProfile(Harness.Get("open_code"), "opencode", new(), new(), 0);
            var driver = new PluginDriver(profile, command, false);
            await File.WriteAllTextAsync(Path.Join(root.FullName, "cli.json"),
                """{"plugins":["rail", {"package":"rail-ui"}, "-off", "opencode.*",],}""");
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(30));
            var listing = await driver.ListAsync(timeout.Token);
            Assert.IsEmpty(listing.Errors);
            CollectionAssert.AreEqual(new[] { "rail", "rail-ui" }, listing.Entries.Select(item => item.Text("id")).ToArray());
            Assert.AreEqual("1.2.0", listing.Entries[0].Text("version"));
            Assert.AreEqual("1.1.0", listing.Entries[1].Text("version"));
            Assert.Contains("update available", listing.Entries[1].Strings("errors").Single());
            var update = PluginChange.Parse("update_provider_plugin", new() { ["entry_id"] = "rail-ui", ["scope"] = "user" });
            var result = await driver.ApplyAsync(update, null, timeout.Token);
            Assert.AreEqual("Updated TUI plugin", result.Diagnostics[0]?[1]?.ToString());
        }
        finally { root.Delete(true); }
    }

    [TestMethod]
    public async Task TwoClientsKeepTheirProjectAndAProjectInstallRefreshesEachAccountUsingIt()
    {
        var root = Directory.CreateTempSubdirectory("tcode-project-plugins-");
        try
        {
            var north = root.CreateSubdirectory("north").FullName;
            var south = root.CreateSubdirectory("south").FullName;
            var peer = new HostPeer("phone", DeviceId: "second");
            await using var host = new HostRuntime(root.FullName);
            var cli = Path.Join(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : ""));
            host.Settings.Ensure("providers")["pi"] = new JsonObject { ["binary_path"] = cli };
            host.Settings.Ensure("profiles")["work"] = new JsonObject
            {
                ["kind"] = "pi", ["home_path"] = root.CreateSubdirectory("work").FullName
            };
            var runtime = new ProviderModule();
            host.Register(runtime);
            await host.StartAsync();
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(20));
            var token = timeout.Token;
            Task List(HostPeer client, string cwd, string id = "pi") =>
                host.InvokeAsync(client, "command", "refresh_provider_plugins", new() { ["profile_id"] = id, ["cwd"] = cwd }, token);
            async Task<string[]> Packages(HostPeer client, string profile, string project)
            {
                while (true)
                {
                    var response = await host.InvokeAsync(client, "subscribe", "providers", new(), token);
                    var row = response.Object("content").Rows("plugins").Single(p => p.Text("profile_id") == profile);
                    Assert.AreEqual(project, row.Text("context_cwd"));
                    if (!row.Flag("loading") && !row.Strings("pending").Any())
                    {
                        Assert.AreEqual("fresh", row.Object("state").Text("type"));
                        return row.Rows("entries").Select(p => p.Required("id")).ToArray();
                    }
                    await Task.Delay(15, token);
                }
            }
            await List(HostPeer.Local, north);
            await List(peer, south);
            await List(peer, north, "work");
            Assert.AreEqual("npm:north", (await Packages(HostPeer.Local, "pi", north)).Single());
            Assert.AreEqual("npm:south", (await Packages(peer, "pi", south)).Single());
            Assert.AreEqual("npm:north", (await Packages(peer, "work", north)).Single());
            var wrongProject = await Assert.ThrowsExactlyAsync<ProtocolException>(() =>
                host.InvokeAsync(peer, "command", "install_provider_plugin", new()
                {
                    ["profile_id"] = "pi", ["entry_id"] = "npm:route", ["scope"] = "project", ["cwd"] = north
                }, token));
            Assert.AreEqual("plugin_catalog_stale", wrongProject.Code);
            var store = ((IProviderCatalog)runtime).Catalog;
            await host.OnHostAsync(async () =>
                await store.SetCommandsAsync(store.Profiles.Single(p => p.Id == "work"), [new JsonObject { ["name"] = "old" }]));
            await host.InvokeAsync(HostPeer.Local, "command", "install_provider_plugin", new()
            {
                ["profile_id"] = "pi", ["entry_id"] = "npm:route", ["scope"] = "project", ["cwd"] = north
            }, token);
            Assert.Contains("npm:route", await Packages(HostPeer.Local, "pi", north));
            Assert.Contains("npm:route", await Packages(peer, "work", north));
            Assert.AreEqual("npm:south", (await Packages(peer, "pi", south)).Single());
            Assert.IsEmpty(await host.OnHostAsync(() => ProviderCatalog.Commands(runtime, "pi", "work", null)));
            await List(peer, north);
            Assert.Contains("npm:route", await Packages(peer, "pi", north));
            await host.OnHostAsync(() => host.Disconnect(peer));
            Assert.Contains("npm:route", await Packages(HostPeer.Local, "pi", north));
        }
        finally { root.Delete(true); }
    }

    [TestMethod]
    [DataRow(true)]
    [DataRow(false)]
    public async Task DecliningOrCancellingATrustPromptEndsTheSameOperation(bool decline)
    {
        var root = Directory.CreateTempSubdirectory("tcode-plugin-");
        try
        {
            await using var host = new HostRuntime(root.FullName);
            string binary = Path.Combine(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : ""));
            host.Settings.Ensure("providers")["grok"] = new JsonObject { ["binary_path"] = binary, ["home_path"] = root.FullName };
            host.Register(new ProviderModule(startChecks: false));
            host.Topic("runtime_events", _ => (JsonObject?)null);
            await host.StartAsync();
            var events = new List<JsonObject>();
            using var subscription = host.Subscribe(new HostCall(HostPeer.Local, "runtime_events", new()), events.Add);
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(25));
            Task<JsonObject> Command(string type, JsonObject data) => host.InvokeAsync(HostPeer.Local, "command", type, data);
            async Task<JsonObject> State()
            {
                var snapshot = await host.InvokeAsync(HostPeer.Local, "subscribe", "providers", new());
                return snapshot.Object("content").Rows("plugins").Single();
            }

            var profile = new JsonObject { ["profile_id"] = "native:grok" };
            await Command("refresh_provider_plugins", profile);
            while ((await State()).Flag("loading")) await Task.Delay(15, timeout.Token);
            await Command("install_provider_plugin", new()
            {
                ["profile_id"] = "native:grok", ["entry_id"] = "digest@field-notes", ["scope"] = "user"
            });
            JsonObject? challenge;
            while ((challenge = (await State()).Rows("challenges").SingleOrDefault()) == null)
                await Task.Delay(15, timeout.Token);
            var reply = new JsonObject { ["op_id"] = challenge.Number("op_id"), ["accept"] = false };
            if (decline) await Command("resolve_plugin_challenge", reply);
            else await Command("cancel_plugin_operation", profile);
            var state = await State();
            Assert.IsEmpty(state.Rows("challenges"));
            Assert.IsEmpty(state.Strings("pending"));
            var kinds = events.Select(e => (string?)e["content"]?["content"]?["type"])
                .Where(type => type?.StartsWith("plugin_operation_", StringComparison.Ordinal) == true).ToArray();
            CollectionAssert.AreEqual(new[] { "plugin_operation_started", "plugin_operation_cancelled" }, kinds);
            reply["accept"] = true;
            var expired = await Assert.ThrowsExactlyAsync<ProtocolException>(() => Command("resolve_plugin_challenge", reply));
            Assert.AreEqual("unknown_plugin_challenge", expired.Code);
        }
        finally { root.Delete(true); }
    }

    [TestMethod]
    public async Task ManagementRejectsUnknownChallengesMissingCatalogsAndUnavailableBinaries()
    {
        var root = Path.Combine(AppContext.BaseDirectory, "provider-tests", Guid.NewGuid().ToString("N"));
        try
        {
            await using var host = new HostRuntime(root);
            host.Settings.Ensure("providers")["codex"] = new JsonObject { ["binary_path"] = Path.Combine(root, "absent") };
            host.Register(new ProviderModule());
            await host.StartAsync();
            async Task<string> Error(string op, JsonObject args)
            {
                var e = await Assert.ThrowsExactlyAsync<ProtocolException>(() => host.InvokeAsync(HostPeer.Local, "command", op, args));
                return e.Code;
            }
            Assert.AreEqual("unknown_plugin_challenge", await Error("resolve_plugin_challenge", new() { ["op_id"] = 77, ["accept"] = true }));
            Assert.AreEqual("plugin_management_unsupported", await Error("refresh_provider_plugins", new() { ["profile_id"] = "native:cursor" }));
            var target = new JsonObject { ["profile_id"] = "codex" };
            Assert.AreEqual("plugin_catalog_stale", await Error("uninstall_provider_plugin", target));
            await host.InvokeAsync(HostPeer.Local, "command", "refresh_provider_plugins", target);
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(8));
            JsonObject row;
            do
            {
                await Task.Delay(15, timeout.Token);
                row = (await host.InvokeAsync(HostPeer.Local, "subscribe", "providers", new())).Object("content").Rows("plugins").Single();
            } while (row.Flag("loading"));
            Assert.AreEqual("error", row.Object("state").Text("type"));
            var viewer = await host.InvokeAsync(new HostPeer("viewer", ViewOnly: true), "subscribe", "providers", new());
            Assert.IsFalse(viewer.Object("content").Rows("plugins").Any());
        }
        finally { if (Directory.Exists(root)) Directory.Delete(root, true); }
    }
}
