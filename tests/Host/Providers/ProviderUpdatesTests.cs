using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class ProviderUpdatesTests
{
    [TestMethod]
    public async Task StopCancelsDownloadsButLetsTheCurrentPackageFinishBeforeRechecking()
    {
        var root = Directory.CreateTempSubdirectory("tcode-updates-");
        var prefix = root.FullName;
        string FileAt(string name) => Path.Join(prefix, name);
        string InstallRunner(string folder, string name)
        {
            Directory.CreateDirectory(folder);
            const string fixture = "Tcode.HarnessFixture";
            var extension = OperatingSystem.IsWindows() ? ".exe" : "";
            var executable = Path.Join(folder, name + extension);
            File.Copy(Path.Join(AppContext.BaseDirectory, fixture + extension), executable);
            foreach (var suffix in new[] { ".dll", ".runtimeconfig.json", ".deps.json" })
                File.Copy(Path.Join(AppContext.BaseDirectory, fixture + suffix), Path.Join(folder, fixture + suffix));
            return executable;
        }
        try
        {
            var modules = Path.Join(prefix, OperatingSystem.IsWindows() ? "" : "lib", "node_modules");
            var package = Path.Join(modules, "@openai", "codex");
            var executable = InstallRunner(package, "codex");
            File.WriteAllText(Path.Join(package, "package.json"), new JsonObject
            {
                ["name"] = "@openai/codex", ["bin"] = Path.GetFileName(executable)
            }.ToJsonString());
            var tools = Path.Join(prefix, "tools");
            InstallRunner(tools, "npm");
            await using var host = new HostRuntime(FileAt("data"));
            var providers = host.Settings.Ensure("providers");
            foreach (string kind in ProviderCapabilities.Native)
                providers[ProviderCapabilities.Key(kind)] = new JsonObject { ["binary_path"] = FileAt("absent") };
            providers["codex"] = new JsonObject
            {
                ["binary_path"] = executable,
                ["shared_env"] = new JsonArray(new JsonObject { ["name"] = "PATH", ["value"] = tools },
                    new JsonObject { ["name"] = "TCODE_FIXTURE_PREFIX", ["value"] = prefix })
            };
            host.Register(new ProviderModule());
            await host.StartAsync();
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(40));
            var token = timeout.Token;
            Task Command(string type) => host.InvokeAsync(HostPeer.Local, "command", type,
                new JsonObject { ["providers"] = new JsonArray("codex", "pi") }, token);
            async Task<JsonObject> State() =>
                (await host.InvokeAsync(new("second", DeviceId: "tablet"), "subscribe", "providers", new(), token)).Object("content")!;
            async Task<JsonObject> Ready()
            {
                while (true)
                {
                    var snapshot = await State();
                    if (snapshot["update_run"] is null && snapshot.Object("provider_versions").Object("codex") is { } row &&
                        !row.Flag("checking")) return row;
                    await Task.Delay(15, token);
                }
            }

            try
            {
                await Command("check_provider_versions");
                Assert.IsTrue((await Ready()).Flag("update_available"));
                await Command("update_providers");
                while (!File.Exists(FileAt("downloading"))) await Task.Delay(15, token);
                await Command("cancel_provider_update");
                Assert.AreEqual("1.2.0", (await Ready()).Text("installed"));
                Assert.IsFalse(File.Exists(FileAt("installing")));
                File.WriteAllText(FileAt("reject"), "");
                await Command("update_providers");
                StringAssert.Contains((await Ready()).Text("update_error"), "Cannot download the package.");
                File.Delete(FileAt("reject"));
                File.WriteAllText(FileAt("downloaded"), "");
                await Command("update_providers");
                while (!File.Exists(FileAt("installing"))) await Task.Delay(15, token);
                await Command("cancel_provider_update");
                await Command("update_providers");
                Assert.IsTrue((await State()).Object("update_run").Flag("stopping"));
                File.WriteAllText(FileAt("proceed"), "");
                var installed = await Ready();
                Assert.AreEqual("1.3.0", installed.Text("installed"));
                Assert.IsNull(installed["update_error"]);
                Assert.IsFalse(installed.Flag("update_available"));
            }
            finally { File.WriteAllText(FileAt("proceed"), ""); }
        }
        finally { root.Delete(true); }
    }

    [TestMethod]
    public async Task CancellingAnUpdateBeforeLaunchLeavesNoInstallerOrStaleProgress()
    {
        var root = Path.Combine(AppContext.BaseDirectory, "provider-tests", Guid.NewGuid().ToString("N"));
        try
        {
            await using var host = new HostRuntime(root);
            foreach (var provider in ProviderCapabilities.Native)
                host.Settings.Ensure("providers")[ProviderCapabilities.Key(provider)] =
                    new JsonObject { ["binary_path"] = Path.Combine(root, "unavailable") };
            host.Register(new ProviderModule());
            await host.StartAsync();
            var run = await host.OnHostAsync(async () =>
            {
                await host.InvokeAsync(HostPeer.Local, "command", "update_providers", new JsonObject
                {
                    ["providers"] = new JsonArray("codex", "pi")
                });
                var started = host.Providers!.Snapshot(HostPeer.Local).Object("update_run");
                await host.InvokeAsync(HostPeer.Local, "command", "cancel_provider_update", new());
                return started;
            });
            Assert.AreEqual(2L, run.Number("total"));
            Assert.AreEqual(0L, run.Number("completed"));
            var state = (await host.InvokeAsync(HostPeer.Local, "subscribe", "providers", new())).Object("content")!;
            Assert.IsNull(state["update_run"]);
            Assert.IsFalse(state.Object("provider_versions")!.Any(row => row.Value.Flag("updating")));
        }
        finally { if (Directory.Exists(root)) Directory.Delete(root, true); }
    }

    [TestMethod]
    public void OnlyComparableReleasesAnnounceAnUpgrade()
    {
        Assert.IsTrue(Installation.Assess("1.2", "v1.2.1", null, null).Flag("update_available"));
        var beta = Installation.Assess("codex-cli v0.145.0-beta.1", "0.145.0", null, null);
        Assert.AreEqual("0.145.0", beta.Text("installed"));
        Assert.IsFalse(beta.Flag("update_available"));
        Assert.IsFalse(Installation.Assess("build 5", "2.0.0", null, null).Flag("update_available"));
        Assert.IsFalse(Installation.Assess("1.1.0", null, "unavailable", null).Flag("update_available"));
        Assert.AreEqual("1.1.0", InstallProbe.PackageVersion("""["1.1.0"]""", false));
        Assert.IsNull(InstallProbe.PackageVersion("""["1.1.0","1.2.0"]""", false));
        Assert.AreEqual("1.1.0", InstallProbe.PackageVersion("""{"type":"inspect","data":"1.1.0"}""", true));
    }

    [TestMethod]
    public void PackageOwnershipPinningAndTerminalRequirementsArePreserved()
    {
        Assert.AreEqual("pkg:arm64", InstallProbe.DebianOwner("pkg:arm64: /bin/app\nother: /bin/else", "/bin/app"));
        Assert.IsNull(InstallProbe.DebianOwner("first: /bin/app\nsecond: /bin/app", "/bin/app"));
        Assert.IsNull(InstallProbe.DebianOwner("--foo: /bin/app", "/bin/app"));
        Assert.AreEqual("2.1.4-3", InstallProbe.AptCandidate("Installed: 1.2\n Candidate: 4:2.1.4-3"));
        Assert.IsNull(InstallProbe.AptCandidate(" Candidate: (none)"));
        var brew = JsonNode.Parse("""
            {"formulae":[{"name":"codex","versions":{"stable":"8.1.1"}}],
             "casks":[{"token":"claude-code","version":"2.1.200","pinned":true}]}
            """)!.AsObject();
        Assert.AreEqual("8.1.1", InstallProbe.BrewVersion(brew, "codex", false));
        Assert.IsNull(InstallProbe.BrewVersion(brew, "claude-code", true));
        Assert.AreEqual("'O'\\''Brien'", Installation.Quote("O'Brien", false));
        Assert.AreEqual("'O''Brien'", Installation.Quote("O'Brien", true));
        var env = new Dictionary<string, string> { ["API_KEY"] = "red", ["MISE_CONFIG_DIR"] = "hidden-test-value" };
        var command = new HarnessCommand("/bin/apt-get", ["install", "--only-upgrade", "--", "pkg"], env, "/tmp", ["hidden-test-value"]);
        var info = Installation.Assess("2.1.0", "2.2.0", null, new Installation("apt", command, Terminal: true));
        Assert.IsTrue(info.Flag("update_requires_terminal"));
        Assert.DoesNotContain("API_KEY", info.Text("update_command")!);
        Assert.DoesNotContain("hidden-test-value", info.Text("update_command")!);
        Assert.Contains("--only-upgrade", info.Text("update_command_summary")!);
    }

    [TestMethod]
    public async Task ExplicitChecksIgnoreAutomaticPreferenceAndUnavailableUpdatesFinishWithoutSpawningAnInstaller()
    {
        var root = Path.Combine(AppContext.BaseDirectory, "provider-tests", Guid.NewGuid().ToString("N"));
        try
        {
            await using var host = new HostRuntime(root);
            int requests = 0;
            host.VersionCheckRequested += () => requests++;
            foreach (var provider in ProviderCapabilities.Native)
                host.Settings.Ensure("providers")[ProviderCapabilities.Key(provider)] =
                    new JsonObject { ["binary_path"] = Path.Combine(root, "absent") };
            host.Settings["provider_update_checks_disabled"] = true;
            host.Register(new ProviderModule());
            await host.StartAsync();
            await host.InvokeAsync(HostPeer.Local, "command", "reload_provider", new());
            Assert.AreEqual(0, requests);
            await host.InvokeAsync(HostPeer.Local, "command", "check_provider_versions", new());
            Assert.AreEqual(1, requests);
            await host.InvokeAsync(HostPeer.Local, "command", "update_providers", new JsonObject
            {
                ["providers"] = new JsonArray("codex", "codex", "claude_code")
            });
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(10));
            JsonObject state;
            do
            {
                await Task.Delay(15, timeout.Token);
                state = (await host.InvokeAsync(HostPeer.Local, "subscribe", "providers", new(), timeout.Token)).Object("content")!;
            } while (state.Flag("providers_checking") || state["update_run"] is not null);
            Assert.AreEqual(2, requests);
            var versions = state.Object("provider_versions")!;
            Assert.HasCount(7, versions);
            Assert.IsFalse(versions.Any(row => row.Value.Flag("update_available") || row.Value.Flag("updating")));
            await host.OnHostAsync(() => host.Extras["tcode_update"] = new JsonObject { ["checking"] = true });
            var pending = (await host.InvokeAsync(HostPeer.Local, "subscribe", "providers", new())).Object("content");
            Assert.IsTrue(pending.Flag("providers_checking"));
        }
        finally { if (Directory.Exists(root)) Directory.Delete(root, true); }
    }
}
