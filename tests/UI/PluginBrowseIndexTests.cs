using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
public sealed class PluginBrowseIndexTests
{
    private static JsonNode Catalog(string entries, bool loading = false) =>
        new JsonObject { ["loading"] = loading, ["entries"] = JsonNode.Parse(entries) };

    [TestMethod]
    public void LargeDirectoryPagesAndSearchRetainTheAccountAndProjectEntry()
    {
        var entries = new JsonArray();
        for (int i = 0; i < 5093; i++)
            entries.Add((JsonNode)new JsonObject { ["id"] = i.ToString(), ["name"] = "Notebook " + i });
        var catalog = new JsonObject { ["entries"] = entries };
        var account = Catalog("""[{"id":"5092","name":"Personal"}]""");
        var project = Catalog("""[{"id":"5092","name":"Project"}]""");
        var index = new PluginBrowseIndex([catalog, account], null, "", 213);
        Assert.AreEqual(213, index.PageCount);
        Assert.AreEqual(212, index.Page);
        Assert.AreEqual(5, index.Visible.Count());
        Assert.AreSame(entries[5092], index.Visible.Last());
        Assert.AreEqual("Personal", (string?)index.Lookup(account, "5092")?["name"]);
        Assert.AreEqual("Project", (string?)index.Lookup(project, "5092")?["name"]);
        Assert.IsNull(index.Lookup(project, "5091"));
        var search = new PluginBrowseIndex([catalog], null, "notebook 5092", index.Page);
        Assert.AreEqual(0, search.Page);
        Assert.AreSame(entries[5092], search.Visible.Single());
        Assert.AreEqual(24, new PluginBrowseIndex([catalog], null, "", 1).Visible.Count());
    }

    [TestMethod]
    public void SharedPluginsKeepTheirFirstEntryAndAppearOnceInMarketCounts()
    {
        var primary = Catalog("""
            [
              {"id":"review","name":"Review","description":"Inspect drafts","source":{"marketplace":"Studio"}},
              {"id":"notes","name":"Notes","description":"Draft a note","source":{"marketplace":"Community"}}
            ]
            """);
        var secondary = Catalog("""
            [
              {"id":"review","name":"Second copy","description":"Other content","source":{"marketplace":"Community"}},
              {"id":"translate","name":"Translate","description":"Translate a draft","source":{"marketplace":"Studio"}},
              {"id":"local","name":"My plugin","description":"For this machine","source":{"marketplace":null}}
            ]
            """, loading: true);
        var index = new PluginBrowseIndex([primary, secondary], "Studio", " rEvIeW ");

        Assert.AreEqual(4, index.Entries.Count);
        Assert.AreEqual("Review", (string?)index.Entries.Single(entry => (string?)entry["id"] == "review")["name"]);
        CollectionAssert.AreEqual(new[] { ("Studio", 2), ("Community", 1) }, index.Marketplaces.ToArray());
        Assert.AreEqual("Studio", index.Filter);
        Assert.AreEqual("review", (string?)index.Matches.Single()["id"]);
        Assert.IsFalse(index.Loading);
        Assert.IsTrue(new PluginBrowseIndex([Catalog("[]", loading: true)], null, "").Loading);
    }

    [TestMethod]
    public void MissingMarketFallsBackToAllAndSearchUsesNamesAndDescriptions()
    {
        var catalog = Catalog("""
            [
              {"id":"identity-only-match","name":"Notes","description":"Edit offline","source":{"marketplace":"Studio"}},
              {"id":"tools","name":"Utilities","description":"Find a sketch","source":{"marketplace":null}}
            ]
            """);
        var fallback = new PluginBrowseIndex([null, catalog], "Removed marketplace", "SKETCH");
        Assert.IsNull(fallback.Filter);
        Assert.IsTrue(fallback.Loading);
        Assert.AreEqual("tools", (string?)fallback.Matches.Single()["id"]);
        Assert.AreEqual(0, new PluginBrowseIndex([catalog], "Studio", "sketch").Matches.Count);
        Assert.AreEqual(0, new PluginBrowseIndex([catalog], null, "identity-only-match").Matches.Count);
        var all = new PluginBrowseIndex([catalog], null, "");
        Assert.AreEqual(2, all.Matches.Count);
        Assert.IsFalse(all.Loading);
    }
}
