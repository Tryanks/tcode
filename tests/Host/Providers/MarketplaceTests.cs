using System.Formats.Tar;
using System.IO.Compression;
using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class MarketplaceTests
{
    private readonly string root = Directory.CreateDirectory(Path.Combine(AppContext.BaseDirectory,
        "provider-tests", Guid.NewGuid().ToString("N"))).FullName;

    [TestCleanup]
    public void Clean() => Directory.Delete(root, true);

    [TestMethod]
    public async Task UpgradeFromTheV38RegistryCacheKeepsDisabledAgentsAndOverrides()
    {
        var registry = JsonNode.Parse("""
            {"agents":[
             {"id":"claude-acp","name":"Claude Code"},
             {"id":"gemini","name":"Gemini CLI","version":"0.73.0","distribution":{"npx":{"package":"@google/gemini-cli@0.73.0","args":["--acp"]}}},
             {"id":"unavailable","name":"Not supported here","distribution":{"binary":{"other-platform":{"archive":"missing"}}}}]}
            """);
        var cache = new JsonObject { ["registry"] = registry, ["fetched_at"] = ProviderJson.NowSeconds };
        await File.WriteAllTextAsync(Path.Combine(root, "acp-registry.json"), cache.ToJsonString());
        await using var host = new HostRuntime(root);
        host.Settings["acp_agents"] = JsonNode.Parse("""
            {"gemini":{"id":"gemini","name":"Gemini CLI","enabled":false,"version":"0.70.0",
            "env":[["GEMINI_MODEL","gemini-3-pro"]],"launch_args":"--debug","launch":{"kind":"npx","package":"@google/gemini-cli@0.70.0"}}}
            """);
        host.Register(new ProviderModule());
        await host.StartAsync();
        async Task<JsonObject> WaitForAsync(Func<JsonObject, bool> predicate)
        {
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(8));
            while (true)
            {
                var state = (await host.InvokeAsync(HostPeer.Local, "subscribe", "providers", new(), timeout.Token)).Object("content")!;
                if (predicate(state)) return state;
                await Task.Delay(20, timeout.Token);
            }
        }
        await host.InvokeAsync(HostPeer.Local, "command", "refresh_acp_registry", new());
        var status = await WaitForAsync(row => row.Flag("acp_registry_loaded"));
        Assert.AreEqual(2, status.Rows("acp_marketplace_items").Count());
        Assert.IsFalse(status.Rows("acp_marketplace_items").Last().Flag("supported"));
        Assert.AreEqual("0.73.0", status.Rows("harnesses").Single(row => row.Text("acp_agent_id") == "gemini").Text("registry_update"));
        var args = new JsonObject { ["id"] = "gemini" };
        await host.InvokeAsync(HostPeer.Local, "command", "install_acp_agent", args);
        await WaitForAsync(row => !row.Strings("acp_installing").Any());
        var installed = await host.OnHostAsync(() => host.Settings.Object("acp_agents").Object("gemini")!.Copy());
        Assert.IsFalse(installed.Flag("enabled"));
        Assert.AreEqual("0.73.0", installed.Text("version"));
        Assert.AreEqual("--debug", installed.Text("launch_args"));
        Assert.AreEqual("@google/gemini-cli@0.73.0", installed.Object("launch").Text("package"));
        Assert.AreEqual("gemini-3-pro", (string?)installed["env"]![0]![1]);
        Assert.AreEqual("--acp", installed.Object("launch").Strings("args").Single());
        await host.InvokeAsync(HostPeer.Local, "command", "remove_acp_agent", args);
        Assert.IsNull(host.Settings.Object("acp_agents").Object("gemini"));
    }

    [TestMethod]
    public async Task BinaryRecipesTakePrecedenceOnTheMatchingPlatformAndArchivesRejectOutsideEntries()
    {
        var agent = JsonNode.Parse("""
            {"distribution":{"binary":{"linux-x86_64":{"archive":"https://example.org/build.tgz","cmd":"./build"}},
            "npx":{"package":"local@1.0.0"}}}
            """)!.AsObject();
        Assert.AreEqual("./build", AcpRegistry.Recipe(agent, "linux-x86_64").Text("cmd"));
        Assert.AreEqual("local@1.0.0", AcpRegistry.Recipe(agent, "windows-x86_64").Text("package"));
        var folder = Directory.CreateDirectory(Path.Combine(root, "unpacked")).FullName;
        using var zip = new MemoryStream();
        using (var writer = new ZipArchive(zip, ZipArchiveMode.Create, true))
        {
            using var content = writer.CreateEntry("../outside").Open();
            content.Write("no"u8);
        }
        zip.Position = 0;
        await Assert.ThrowsExactlyAsync<InvalidDataException>(() => AcpRegistry.ExtractAsync(zip, folder, "release.zip", default));
        Assert.IsFalse(File.Exists(Path.Combine(root, "outside")));
        using var archive = new MemoryStream();
        using (var gzip = new GZipStream(archive, CompressionLevel.Fastest, true))
        using (var writer = new TarWriter(gzip))
        using (var data = new MemoryStream("packaged payload"u8.ToArray()))
            writer.WriteEntry(new PaxTarEntry(TarEntryType.RegularFile, "./bin/application") { DataStream = data });
        archive.Position = 0;
        await AcpRegistry.ExtractAsync(archive, folder, "release.tar.gz", default);
        Assert.AreEqual("packaged payload", await File.ReadAllTextAsync(Path.Combine(folder, "bin", "application")));
    }
}
