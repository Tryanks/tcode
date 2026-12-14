using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class ComposerMentionTests
{
    [TestMethod]
    public void TypingAFileMentionListsAndInsertsTheActualProjectFile()
    {
        var profile = Directory.CreateTempSubdirectory("tcode-file-mention-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            string root = profile.CreateSubdirectory("notes").FullName;
            string directory = Directory.CreateDirectory(Path.Combine(root, "src")).FullName;
            File.WriteAllText(Path.Combine(directory, "search.ts"), "export const value = 1;\n");
            File.WriteAllText(Path.Combine(profile.FullName, "sessions.json"), new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject { ["id"] = "p", ["name"] = "Notes", ["root"] = root, ["created_at"] = 100 }),
                ["sessions"] = new JsonArray(new JsonObject { ["id"] = "example", ["title"] = "Search files", ["provider"] = "codex",
                    ["cwd"] = root, ["project_id"] = "p", ["created_at"] = 100, ["updated_at"] = 101 })
            }.ToJsonString());
            using var app = UITest.Mount(() => new Workspace("", () => {}), new Size(1200, 800));
            var owner = app.Find<Workspace>();
            try
            {
                owner.RequestThread("example", null);
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "message-input") != null, TimeSpan.FromSeconds(30));
                app.Click("message-input");
                app.Type("@sear");
                app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content.Contains("search.ts")), TimeSpan.FromSeconds(15));
                var menu = app.FindByTestId("composer-suggestions").BoundsInWindow;
                var form = app.Find<ComposerSurface>().BoundsInWindow;
                Assert.AreEqual(form.X, menu.X, 1);
                Assert.AreEqual(form.Width, menu.Width, 1);
                Assert.AreEqual(8, form.Y - menu.Bottom, 1);
                Assert.IsNotNull(app.FindByText("src"));
                Assert.IsNotNull(app.FindByText("search.ts"));
                app.Press(Key.Tab);
                Assert.AreEqual("[search.ts](src/search.ts) ", ((TextEditorNode)app.FindByTestId("message-input")).Text);
            }
            finally { app.Await(owner.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            profile.Delete(recursive: true);
        }
    }
}
