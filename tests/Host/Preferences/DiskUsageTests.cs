using System.Text.Json.Nodes;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class DiskUsageTests
{
    [TestMethod]
    public void ASharedNestedAccountCountsOnceAndDoesNotInflateTheHostOrItsParent()
    {
        using var profile = new TemporaryProfile();
        string Folder(string name) => Directory.CreateDirectory(Path.Combine(profile.Root, name)).FullName;
        void Add(string path) => File.WriteAllBytes(path, System.Security.Cryptography.RandomNumberGenerator.GetBytes(32768));
        var cursor = Folder("cursor");
        string data = Folder("cursor/data");
        var nested = Folder("cursor/data/claude");
        Add(Path.Combine(cursor, "config"));
        Add(Path.Combine(data, "tokens"));
        Add(Path.Combine(nested, "project"));
        Add(Path.Combine(Folder("image-previews-v1"), "image"));
        Add(Path.Combine(Folder("worktrees"), "work"));
        var card = new JsonObject
        {
            ["env"] = new JsonArray(
                new JsonObject { ["name"] = "CURSOR_CONFIG_DIR", ["value"] = cursor },
                new JsonObject { ["name"] = "CURSOR_DATA_DIR", ["value"] = data })
        };
        var provider = new HarnessProfile(Harness.Get("cursor"), "native:cursor", card, new(), 0);
        var report = UsageDirectory.Measure(profile.Root, [
            new("cursor", provider.Id, provider.StateDirectories(profile.Root)),
            new("claude_code", "primary", [nested]),
            new("claude_code", "duplicate", [Path.Combine(nested, ".")]),
            new("codex", "host", [profile.Root])
        ], default);
        var accounts = report["providers"]!.AsArray().SelectMany(p => p!["accounts"]!.AsArray()).ToList();
        Assert.AreEqual(2, accounts.Count);
        var first = accounts.Single(a => (string?)a!["profile_id"] == "native:cursor")!;
        var second = accounts.Single(a => (string?)a!["profile_id"] == "primary")!;
        Assert.AreEqual(2, first["dirs"]!.AsArray().Count);
        CollectionAssert.AreEquivalent(new[] { "config", "tokens" },
            first["parts"]!.AsArray().Select(p => (string)p!["name"]!).ToArray());
        Assert.AreEqual("project", (string?)second["parts"]![0]!["name"]);
        var host = report["tcode"]!;
        Assert.IsTrue((long)host["images"]! > 0);
        Assert.IsTrue((long)host["worktrees"]! > 0);
        Assert.IsTrue((long)host["other"]! < (long)second["bytes"]!);
    }
}
