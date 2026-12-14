using System.Text;
using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class CatalogRefreshTests
{
    private readonly string root = Directory.CreateDirectory(Path.Combine(AppContext.BaseDirectory,
        "provider-tests", Guid.NewGuid().ToString("N"))).FullName;

    [TestCleanup]
    public void Clean() => Directory.Delete(root, true);

    private static async Task<JsonObject> WaitAsync(HostRuntime host, Func<JsonObject, bool> ready)
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(5));
        while (true)
        {
            var content = (await host.InvokeAsync(HostPeer.Local, "subscribe", "providers", new(), timeout.Token)).Object("content")!;
            if (ready(content)) return content;
            await Task.Delay(15, timeout.Token);
        }
    }

    [TestMethod]
    public async Task CancelledOrMissingCliKeepsExistingModelsAndOfflineClaudeUsesTheManifest()
    {
        await using var host = new HostRuntime(root);
        await File.WriteAllTextAsync(Path.Combine(root, "models-opencode.json"),
            """[{"id":"vendor/project","is_default":true,"options":[]}]""");
        host.Settings["provider_update_checks_disabled"] = true;
        host.Settings["providers"] = new JsonObject
        {
            ["opencode"] = new JsonObject { ["binary_path"] = Path.Combine(root, "no-opencode") },
            ["claude"] = new JsonObject { ["binary_path"] = Path.Combine(root, "no-claude") }
        };
        host.Register(new ProviderModule());
        await host.StartAsync();
        await WaitAsync(host, state => state.Object("model_catalogs").Rows("open_code").Any());
        foreach (var kind in new[] { "open_code", "open_code", "claude_code" })
            await host.InvokeAsync(HostPeer.Local, "command", "refresh_models", new JsonObject { ["provider"] = kind });
        var current = await WaitAsync(host, state => state.Object("model_errors").Text("open_code") is not null &&
            state.Object("models_loading")?["claude_code"]?.GetValue<bool>() == false);
        Assert.IsFalse(current.Object("models_loading").Flag("open_code"));
        Assert.AreEqual("vendor/project", current.Object("model_catalogs").Rows("open_code").Single().Text("id"));
        Assert.IsNotEmpty(current.Object("model_catalogs").Rows("claude_code").ToArray());
        Assert.IsTrue(File.Exists(Path.Combine(root, "models-claude.json")));
        Assert.IsNull(current.Object("model_errors").Text("claude_code"));
    }

    [TestMethod]
    public async Task DisabledAcpCatalogRetainsTheOriginalDefaultWhenALiveSessionSelectsAnotherModel()
    {
        await using var host = new HostRuntime(root);
        const string id = "custom:example";
        var key = Convert.ToHexStringLower(Encoding.UTF8.GetBytes(id));
        var path = Path.Combine(root, $"acp-catalog-{key}.json");
        await File.WriteAllTextAsync(path, """
            {"models":[{"id":"first","is_default":true},{"id":"second"}],"options":[{"id":"choice"}]}
            """);
        host.Settings["acp_agents"] = JsonNode.Parse("""
            {"custom:example":{"id":"custom:example","name":"Example","enabled":false,"launch":{"kind":"custom","command":"unused"}}}
            """);
        host.Register(new ProviderModule());
        await host.StartAsync();
        await WaitAsync(host, state => state.Object("acp_models").Rows(id).Any());
        await host.InvokeAsync(HostPeer.Local, "command", "refresh_acp_catalog", new JsonObject { ["id"] = id });
        var catalog = ((IProviderCatalog)host.Providers!).Catalog;
        await host.OnHostAsync(() => catalog.SetModelsAsync(catalog.Profiles.Single(item => item.Id == id),
            new JsonArray(ProviderJson.ModelSpec("first", null, false), ProviderJson.ModelSpec("second", null, true)), live: true));
        var next = JsonNode.Parse(await File.ReadAllTextAsync(path));
        Assert.AreEqual("first", next.Rows("models").Single(row => row.Flag("is_default")).Text("id"));
        Assert.AreEqual("choice", next.Rows("options").Single().Text("id"));
    }
}
