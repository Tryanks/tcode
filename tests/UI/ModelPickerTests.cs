using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class ModelPickerTests
{
    [TestMethod]
    public void HiddenCustomAndFavoriteModelsStayScopedToTheirOwner()
    {
        var catalog = JsonNode.Parse("""[{"id":"one","display_name":"First"},{"id":"two"},{"id":"three"}]""");
        var config = JsonNode.Parse("""{"hidden_models":["two"],"custom_models":["one","four"]}""");
        var favorites = JsonNode.Parse("""
            [{"provider":"open_code","model":"three","profile_id":"work"},
             {"provider":"acp","model":"one","acp_agent_id":"custom:other"}]
            """);
        var models = Workspace.ResolveCatalog("open_code", "work", null, "Work", catalog, config, favorites);
        CollectionAssert.AreEqual(new[] { "three", "First", "four" }, models.Select(m => m.Label).ToArray());
        Assert.IsTrue(models[0].Favorite);
        Assert.IsFalse(Workspace.ResolveCatalog("open_code", "opencode", null, "Home", catalog, config, favorites).Any(m => m.Favorite));
        Assert.IsFalse(Workspace.ResolveCatalog("acp", null, "custom:local", "Other", catalog, null, favorites).Any(m => m.Favorite));
        var fallback = Workspace.ResolveCatalog("acp", null, "custom:local", "Local", null, null, favorites).Single();
        Assert.AreEqual("Local", fallback.Label);
        Assert.IsNull(fallback.Model);
        var (command, args) = fallback.Selection("t");
        Assert.AreEqual("set_active_acp_agent", command);
        Assert.AreEqual("custom:local", (string?)args["id"]);
        Assert.IsNull(args["model"]);
        Assert.IsTrue(models[0].Matches(JsonNode.Parse("""{"provider":"open_code","requested_profile_id":"work"}""")!, "three"));
        Assert.IsFalse(models[0].Matches(JsonNode.Parse("""{"provider":"open_code"}""")!, "three"));
    }

    [TestMethod]
    public void StarsAndKeyboardSelectionUseTheExactProfileAndAcpAgent()
    {
        var profile = Directory.CreateTempSubdirectory("tcode-picker-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            void Write(string name, string body) => File.WriteAllText(Path.Combine(profile.FullName, name), body);
            Write("settings.json", """
                {
                    "providers":{"codex":{"binary_path":"/not-installed-here/codex"}},
                    "profiles":{"work":{"kind":"codex","display_name":"Work","enabled":true}},
                    "acp_agents":{"custom:local":{"id":"custom:local","name":"Local ACP","enabled":true,
                        "launch":{"kind":"custom","command":"/not-installed-here/local","args":[]}},
                        "custom:rail":{"id":"custom:rail","name":"Rail agent","enabled":true,
                        "launch":{"kind":"custom","command":"/not-installed-here/rail","args":[]}}}
                }
                """);
            const string models = """
                [{"id":"review","display_name":"Review","is_default":true,"options":[]},
                 {"id":"search","display_name":"Search files","is_default":false,"options":[]}]
                """;
            Write("models-codex.json", models);
            var work = Convert.ToHexStringLower(Encoding.UTF8.GetBytes("work"));
            Write($"models-profile-{work}.json", """
                [{"id":"review","display_name":"Work review","is_default":true,"options":[]},
                 {"id":"travel","display_name":"Ticket search","is_default":false,"options":[]}]
                """);
            var key = Convert.ToHexStringLower(Encoding.UTF8.GetBytes("custom:local"));
            Write("acp-catalog-" + key + ".json", $$"""{"models":{{models}},"options":[]}""");
            var cwd = profile.CreateSubdirectory("notes").FullName;
            Write("sessions.json", new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject { ["id"] = "p", ["name"] = "Notes", ["root"] = cwd, ["created_at"] = 100 }),
                ["sessions"] = new JsonArray(new JsonObject { ["id"] = "t", ["title"] = "Picker", ["provider"] = "codex",
                    ["cwd"] = cwd, ["project_id"] = "p", ["created_at"] = 100, ["updated_at"] = 101 })
            }.ToJsonString());
            using var app = UITest.Mount(() => new Workspace("", () => {}), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            try
            {
                bool Has(string id) => app.TryFind(n => n.TestIdentifier == id) != null;
                void Click(string id)
                {
                    var bounds = app.FindByTestId(id).BoundsInWindow;
                    app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
                }
                void Open()
                {
                    Click("composer-model");
                    app.RunUntil(() => Has("model-source-profile/work") && Has("model-source-acp/custom:local"));
                }
                JsonNode? Session() => workspace.GroupThreads("Picker").SingleOrDefault();
                string Star(string field, int index) => ProfileReadback.Preference(profile, "favorite_models") is JsonArray entries &&
                    entries.Count > index ? entries[index]?[field]?.ToString() ?? "" : "";
                workspace.RequestThread("t", null);
                app.RunUntil(() => Has("composer-model") || workspace.Error.Length != 0, TimeSpan.FromSeconds(30));
                Assert.IsEmpty(workspace.Error, workspace.Error);
                Open();
                Click("model-source-profile/work");
                app.RunUntil(() => Has("model-star-1"));
                Click("model-refresh");
                bool Failed() => app.FindAll<TextNode>().Any(node => node.TestIdentifier == "model-status" &&
                    node.Content.Contains("Cannot find an executable", StringComparison.Ordinal));
                app.RunUntil(Failed);
                Click("model-source-acp/custom:local");
                app.RunUntil(() => !Has("model-status"));
                Click("model-source-profile/work");
                app.RunUntil(Failed);
                Assert.IsNotNull(app.Within("model-option-1").FindByText("Ticket search"));
                Click("model-star-1");
                app.RunUntil(() => Star("profile_id", 0) == "work");
                Assert.AreEqual("travel", Star("model", 0));
                Click("model-source-acp/custom:local");
                app.RunUntil(() => Has("model-star-0"));
                Click("model-star-0");
                app.RunUntil(() => Star("acp_agent_id", 1) == "custom:local");
                Assert.AreEqual("review", Star("model", 1));
                app.Press(Key.Escape);
                Open();
                app.RunUntil(() => Has("model-option-1"));
                Assert.IsNotNull(app.Within("model-option-0").FindByText("Codex (Work)"));
                Assert.IsNotNull(app.Within("model-option-1").FindByText("Local ACP"));
                app.Fill(app.FindByTestId("model-search"), "Ticket search");
                app.RunUntil(() => !Has("model-option-1"));
                app.Press(Key.Enter);
                app.RunUntil(() => (string?)Session()?["profile_id"] == "work");
                Assert.AreEqual("travel", (string?)Session()?["model"]);
                app.RunUntil(() => app.Within("composer-model").FindAll<TextNode>().Any(t => t.Content == "Ticket search"));
                Open();
                app.RunUntil(() => Has("model-option-1"));
                app.Press(Key.ArrowDown);
                app.Press(Key.Enter);
                app.RunUntil(() => (string?)Session()?["acp_agent_id"] == "custom:local");
                Assert.AreEqual("review", (string?)Session()?["model"]);
                Open();
                app.Scroll(app.FindByTestId("model-source-profile/work"), 0, 400);
                Click("model-source-acp/custom:rail");
                app.RunUntil(() => Has("model-option-0") && !Has("model-option-1"));
                Assert.IsTrue(app.FindByTestId("model-source-acp/custom:rail").BoundsInWindow.Bottom <=
                    app.FindByTestId("model-picker").BoundsInWindow.Bottom);
                app.Press(Key.Enter);
                app.RunUntil(() => (string?)Session()?["acp_agent_id"] == "custom:rail" && !Has("model-search"));
                Assert.IsNotNull(app.Within("composer-model").FindByText("Rail agent"));
                Assert.IsEmpty(workspace.Error, workspace.Error);
            }
            finally { app.Await(workspace.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            profile.Delete(true);
        }
    }
}
