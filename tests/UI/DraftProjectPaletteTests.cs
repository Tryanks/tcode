using System.Text.Json;
using Fuju;
using Fuju.Accessibility;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class DraftProjectPaletteTests
{
    [TestMethod]
    public void DraftProjectPickerRanksPlacesMarksTheOriginAndStartsTheChosenDraft()
    {
        var profile = Directory.CreateTempSubdirectory("tcode-draft-projects-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            var first = profile.CreateSubdirectory("alpha").FullName;
            var second = profile.CreateSubdirectory("beta").FullName;
            File.WriteAllText(Path.Combine(profile.FullName, "mobile.json"), """{"language":"en","sidebar_layout":"grouped"}""");
            File.WriteAllText(Path.Combine(profile.FullName, "sessions.json"), JsonSerializer.Serialize(new
            {
                projects = new[] {
                    new { id = "alpha", name = "Alpha notes", root = first, created_at = 1 },
                    new { id = "beta", name = "Beta docs", root = second, created_at = 2 } },
                sessions = new[] {
                    new { id = "a", title = "First note", provider = "codex", project_id = "alpha", cwd = first, created_at = 20, updated_at = 30 },
                    new { id = "b", title = "Recent document", provider = "codex", project_id = "beta", cwd = second, created_at = 20, updated_at = 60 } }
            }));
            using var app = UITest.Mount(() => new Workspace("", () => { }), new Size(1200, 800));
            var view = app.Find<Workspace>();
            try
            {
                view.RequestThread("a", null);
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "conversation") != null, TimeSpan.FromSeconds(25));
                var draft = app.Await(view.SendCommand("start_draft", new() { ["project_id"] = "alpha", ["cwd"] = first }));
                Assert.AreEqual("session_id", (string?)draft?["type"]);
                view.RequestThread((string)draft!["content"]!, null);
                void Open()
                {
                    app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "draft-project-picker" && n.BoundsInWindow.Width > 0) != null,
                        TimeSpan.FromSeconds(20));
                    app.Click("draft-project-picker");
                    app.RunUntil(() => app.FindAllAccessible(SemanticRole.ListBoxOption).Count() >= 3);
                }
                Open();
                CollectionAssert.AreEqual(new[] { "Beta docs", "Alpha notes", "Quick thread" },
                    app.FindAllAccessible(SemanticRole.ListBoxOption).Select(option => option.Name).ToArray());
                Assert.IsTrue(app.FindAccessible(SemanticRole.ListBoxOption, "Alpha notes").Selected);
                Assert.IsFalse(app.FindAccessible(SemanticRole.ListBoxOption, "Beta docs").Selected);
                var field = (TextEditorNode)app.FindByTestId("palette-query");
                app.Fill(field, "missing");
                app.RunUntil(() => app.FindAllAccessible(SemanticRole.ListBoxOption).Count() == 0);
                app.Fill(field, "Bdoc");
                app.RunUntil(() => app.FindAllAccessible(SemanticRole.ListBoxOption).Count() == 1);
                Assert.AreEqual("Beta docs", app.FindAllAccessible(SemanticRole.ListBoxOption).Single().Name);
                app.Press(Key.Enter);
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "command-palette") == null);
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "draft-project-picker") != null &&
                    app.Within("draft-project-picker").FindAll<TextNode>().Any(n => n.Content == "Beta docs"), TimeSpan.FromSeconds(20));
                Open();
                Assert.IsTrue(app.FindAccessible(SemanticRole.ListBoxOption, "Beta docs").Selected);
                app.Press(Key.Escape);
                app.Expect("command-palette").IsAbsent();
            }
            finally { app.Await(view.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            profile.Delete(recursive: true);
        }
    }
}
