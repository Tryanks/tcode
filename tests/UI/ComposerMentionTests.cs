using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class ComposerMentionTests
{
    [TestMethod]
    public void OnlyRecognizedTokensBeforeTheCursorCanBeReplaced()
    {
        static Workspace.ComposerTrigger? At(string text) => Workspace.ComposerTrigger.At(text, text.Length);
        Assert.IsNull(At("/home/user"));
        Assert.IsNull(At("say /model"));
        Assert.IsNull(At("some@where"));
        Assert.IsNull(At("test$var"));
        Assert.AreEqual(new Workspace.ComposerTrigger('m', "", 0, 6), At("/MODEL"));
        Assert.AreEqual(new Workspace.ComposerTrigger('m', "o 3", 0, 11), At("/model\t o 3"));
        Assert.AreEqual(new Workspace.ComposerTrigger('$', "skill", 4, 10), At("run $skill"));
        Assert.AreEqual(new Workspace.ComposerTrigger('@', "file", 3, 8), Workspace.ComposerTrigger.At("找出 @file 继续", 8));
        Assert.AreEqual(new Workspace.ComposerTrigger('/', "gl", 0, 3), At("/gl"));
    }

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
            File.WriteAllText(Path.Combine(directory, "search.ts"), "");
            File.WriteAllText(Path.Combine(directory, "search [提示](a).md"), "");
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
                Assert.IsNotNull(app.Within("composer-choice-0").FindByText("src"));
                Assert.IsNotNull(app.FindByText("search.ts"));
                app.Press(Key.Tab);
                var editor = (TextEditorNode)app.FindByTestId("message-input");
                Assert.AreEqual("[search.ts](src/search.ts) ", editor.Text);
                app.Type("@sear");
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "composer-choice-1") != null);
                app.Press(Key.ArrowDown);
                app.Press(Key.Enter);
                Assert.AreEqual(@"[search.ts](src/search.ts) [search \[提示\](a).md](src/search%20%5B%E6%8F%90%E7%A4%BA%5D%28a%29.md) ", editor.Text);
                editor.SelectAll();
                app.Type("/ltr");
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "composer-choice-0") != null);
                app.Press(Key.Enter);
                Assert.AreEqual("/later ", editor.Text);
                Assert.IsEmpty(owner.Error);
                app.Type("0s incorrect");
                app.Press(Key.Enter);
                app.RunUntil(() => owner.Error.Contains("/later"));
                Assert.AreEqual("/later 0s incorrect", editor.Text);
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
