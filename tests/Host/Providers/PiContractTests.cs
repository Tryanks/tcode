using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class PiContractTests
{
    [TestMethod]
    public void PiFiltersThinkingOptionsByModelAndDoesNotShareTheSelectedLevel()
    {
        var state = ParseObject("""{"model":{"provider":"west","id":"a/b"},"thinkingLevel":"xhigh"}""")!;
        var models = PiSession.Models(state, ParseObject("""
            {"models":[{"provider":"west","id":"a/b","reasoning":true,"thinkingLevelMap":{"off":null,"xhigh":"high"}},
                {"provider":"east","id":"a/b","reasoning":true},{"provider":"east","id":"small","reasoning":false}]}
            """)!);
        Assert.AreEqual("west/a/b", models[0].Text("id"));
        Assert.IsTrue(models[0].Flag("is_default"));
        Assert.IsFalse(models[1].Flag("is_default"));
        var west = models[0].Rows("options").Single();
        Assert.AreEqual("xhigh", west.Text("default_value"));
        Assert.IsFalse(west.Rows("options").Any(level => level.Text("value") is "off" or "max"));
        Assert.IsNull(models[1].Rows("options").Single().Text("default_value"));
        Assert.IsEmpty(models[2].Rows("options"));
    }

    [TestMethod]
    public void PiPromptsPreserveEditorMultilineValuesAndSelectionIds()
    {
        var editor = PiSession.Question(new JsonObject { ["method"] = "editor", ["id"] = "edit", ["prefill"] = "A\nB" });
        Assert.AreEqual("A\nB", editor.Text("prefill"));
        var select = PiSession.Question(new JsonObject { ["method"] = "select", ["id"] = "choice", ["options"] = new JsonArray("A", "B") });
        Assert.AreEqual("choice", select.Text("id"));
        Assert.AreEqual("B", select.Rows("options").Last().Text("label"));
        var input = PiSession.Question(new JsonObject { ["method"] = "input", ["id"] = "q", ["title"] = "Name", ["placeholder"] = "database" });
        Assert.AreEqual("Name (database)", input.Text("question"));
    }
}
