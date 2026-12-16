using System.Text.Json;
using Fuju;
using Fuju.Testing;
using Fuju.Platform;
using Fuju.Accessibility;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ThreadExportTests
{
    [TestMethod]
    public void ExportSavesAndCopiesTheSameHostArtifactOnlyAfterConfirmation()
    {
        var profile = Directory.CreateTempSubdirectory("tcode-thread-export-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            var root = profile.CreateSubdirectory("notes").FullName;
            File.WriteAllText(Path.Combine(profile.FullName, "sessions.json"), JsonSerializer.Serialize(new {
                projects = new[] { new { id = "notes", name = "Notes", root, created_at = 100 } },
                sessions = new[] { new { id = "export", project_id = "notes", title = "Notebook draft",
                    provider = "codex", cwd = root, created_at = 101, updated_at = 102 } }
            }));
            using var app = UITest.Mount(() => new Workspace("", () => { }), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            try
            {
                bool Shows(string value) => app.FindAllContainingText(value).Any(n => n.Content == value);
                void WaitFor(Func<bool> ready) => app.RunUntil(ready, TimeSpan.FromSeconds(20));
                WaitFor(() => workspace.Online && app.TryFind(n => n.TestIdentifier == "thread-export") != null);
                void OpenExport()
                {
                    app.RightClick(app.FindByLabel("Thread Notebook draft"));
                    WaitFor(() => app.TryFind(n => n is TextNode { Content: "Export as Markdown" } &&
                        n.IsMounted && n.IsVisible && n.BoundsInWindow.Width > 0) != null);
                    app.Click(app.FindByText("Export as Markdown"));
                    WaitFor(() => app.FindAllAccessible(SemanticRole.Dialog).Any(dialog => dialog.Name == "Export thread"));
                    Assert.IsTrue(app.FindAllContainingText("Notebook draft.md").Any());
                }

                OpenExport();
                app.Click(app.FindByText("Cancel"));
                WaitFor(() => !app.FindAllAccessible(SemanticRole.Dialog).Any(dialog => dialog.Name == "Export thread"));
                Assert.IsTrue(string.IsNullOrEmpty(app.Platform.TestClipboard.Text));
                TestFilePicker Save()
                {
                    OpenExport();
                    int count = app.Window.FilePickers.Count;
                    app.Click(app.FindByText("Save…"));
                    WaitFor(() => app.Window.FilePickers.Count > count &&
                        !app.FindAllAccessible(SemanticRole.Dialog).Any(dialog => dialog.Name == "Export thread"));
                    return app.Window.FilePickers.Last();
                }
                Save().Cancel();
                var path = Path.Join(root, "Notebook draft.md");
                Save().Choose(path);
                WaitFor(() => Shows("Saved Notebook draft.md"));
                Assert.IsTrue(string.IsNullOrEmpty(app.Platform.TestClipboard.Text));
                OpenExport();
                app.Click(app.FindByText("Copy"));
                WaitFor(() => Shows("Export copied to the clipboard"));
                StringAssert.Contains(app.Platform.TestClipboard.Text, "Notebook draft");
                Assert.AreEqual(File.ReadAllText(path), app.Platform.TestClipboard.Text);
                Assert.IsEmpty(workspace.Error, workspace.Error);
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(30)); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            profile.Delete(recursive: true);
        }
    }
}
