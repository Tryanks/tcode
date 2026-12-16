using System.Net;
using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class ClaudeManifestTests
{
    private readonly string root = Directory.CreateDirectory(Path.Combine(AppContext.BaseDirectory,
        "provider-tests", Guid.NewGuid().ToString("N"))).FullName;
    private string Cache => Path.Combine(root, "claude-model-manifest.json");

    [TestCleanup]
    public void Clean() => Directory.Delete(root, true);

    private static JsonObject Manifest(string slug, int year) => new()
    {
        ["version"] = 1, ["updatedAt"] = $"{year}-01-01T00:00:00Z",
        ["providers"] = new JsonObject { ["claudeAgent"] = new JsonObject
        {
            ["models"] = new JsonArray(new JsonObject { ["slug"] = slug, ["name"] = "Train" })
        } }
    };

    private Task SaveAsync(JsonObject manifest, long fetched)
        => File.WriteAllTextAsync(Cache, new JsonObject { ["manifest"] = manifest, ["fetchedAtMs"] = fetched }.ToJsonString());

    [TestMethod]
    public async Task OlderCacheCannotHideBundledModelsOrDelayAnUpdate()
    {
        await SaveAsync(Manifest("legacy", 2000), Wire.Now);
        var feed = new Sources(Manifest("first", 2100), Manifest("second", 2101));
        using var http = new HttpClient(feed);
        var offline = await ClaudeModels.LoadAsync(root, http, false, error => Assert.Fail(error), default);
        Assert.IsTrue(offline.List(null).Any(row => row.Text("id") == "claude-opus-5-5"));
        Assert.IsEmpty(feed.Validators);
        var newest = await ClaudeModels.LoadAsync(root, http, true, error => Assert.Fail(error), default);
        Assert.AreEqual("second", newest.List(null).Single().Text("id"));
        Assert.AreEqual(2, feed.Validators.Count);
        var cached = await ClaudeModels.LoadAsync(root, http, true, error => Assert.Fail(error), default);
        Assert.AreEqual("second", cached.List(null).Single().Text("id"));
        Assert.AreEqual(2, feed.Validators.Count);
    }

    [TestMethod]
    public async Task TheNewestManifestSurvivesAnOlderMirrorAndRevalidatesOnlyAtTheOriginalSource()
    {
        var feed = new Sources(Manifest("primary", 2100), Manifest("mirror", 2099));
        using var http = new HttpClient(feed);
        var newest = await ClaudeModels.LoadAsync(root, http, true, error => Assert.Fail(error), default);
        var saved = ParseObject(await File.ReadAllTextAsync(Cache))!;
        saved["fetchedAtMs"] = 1;
        await File.WriteAllTextAsync(Cache, saved.ToJsonString());
        var refreshed = await ClaudeModels.LoadAsync(root, http, true, error => Assert.Fail(error), default);
        Assert.AreEqual("primary", newest.List(null).Single().Text("id"));
        Assert.AreEqual("primary", refreshed.List(null).Single().Text("id"));
        CollectionAssert.AreEqual(new string?[] { null, null, "\"v1\"", null }, feed.Validators);
        var offline = await ClaudeModels.LoadAsync(root, http, false, error => Assert.Fail(error), default);
        Assert.AreEqual("primary", offline.List(null).Single().Text("id"));
    }

    [TestMethod]
    public async Task OlderTcodeTreesStillSupplyTheMirrorUntilTheNewLayoutIsPublished()
    {
        var feed = new Sources(Manifest("primary", 2100), Manifest("mirror", 2101)) { Legacy = true };
        using var http = new HttpClient(feed);
        var newest = await ClaudeModels.LoadAsync(root, http, true, error => Assert.Fail(error), default);
        Assert.AreEqual("mirror", newest.List(null).Single().Text("id"));
        Assert.AreEqual(3, feed.Validators.Count);
        Assert.IsTrue(ParseObject(await File.ReadAllTextAsync(Cache)).Text("source")!.EndsWith("claude_model_manifest.json", StringComparison.Ordinal));
    }

    [TestMethod]
    public async Task InvalidRangesAndRepeatedSlugsStayOutOfThePickerAndLaunchSettings()
    {
        var manifest = Manifest("first", 2100);
        var rows = manifest["providers"]!["claudeAgent"]!["models"]!.AsArray();
        rows.Add(new JsonObject { ["slug"] = "first", ["name"] = "Duplicate" });
        rows.Add(ParseObject("""
            {"slug":"bad","name":"Bad","adapter":{"claudeCode":{"minVersion":"soon"}}}
            """));
        rows.Add(ParseObject("""
            {"slug":"reversed","name":"Reversed","adapter":{"claudeCode":{"minVersion":"2.2","maxVersionExclusive":"2.0"}}}
            """));
        rows.Add(ParseObject("""
            {"slug":"second","name":"Second","adapter":{"claudeCode":{"minVersion":"2.1","maxVersionExclusive":"2.3"}}}
            """));
        await SaveAsync(manifest, Wire.Now);
        using var http = new HttpClient();
        var issues = new List<string>();
        var cached = await ClaudeModels.LoadAsync(root, http, false, issues.Add, default);
        Assert.AreEqual("Train", cached.List(new Version(2, 3, 0)).Single().Text("display_name"));
        Assert.AreEqual(2, cached.List(new Version(2, 1, 0)).Count);
        Assert.AreEqual(2, cached.List(null).Count);
        Assert.AreEqual(3, issues.Count);
        Assert.IsNull(cached.Resolve("first", new JsonArray(Selection("contextWindow", 500000))).Flags["autoCompactWindow"]);
    }

    private sealed class Sources(JsonObject primary, JsonObject mirror) : HttpMessageHandler
    {
        public List<string?> Validators { get; } = [];
        public bool Legacy { get; init; }

        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken token)
        {
            var tag = request.Headers.IfNoneMatch.SingleOrDefault()?.Tag;
            Validators.Add(tag);
            if (Legacy && request.RequestUri!.AbsolutePath.EndsWith("ClaudeModels.json", StringComparison.Ordinal))
                return Task.FromResult(new HttpResponseMessage(HttpStatusCode.NotFound));
            if (tag is not null) return Task.FromResult(new HttpResponseMessage(HttpStatusCode.NotModified));
            bool first = request.RequestUri!.AbsolutePath.Contains("pingdotgg", StringComparison.Ordinal);
            return Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK)
            {
                Headers = { ETag = new(first ? "\"v1\"" : "\"v2\"") },
                Content = new StringContent((first ? primary : mirror).ToJsonString())
            });
        }
    }
}
