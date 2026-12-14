using System.Text.Json;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ProjectIconPickerTests
{
    [TestMethod]
    public void FilterAndFolderNavigationPreserveThePickerUntilTheHostSaves()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-icon-picker-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            var project = directory.CreateSubdirectory("Field Notes");
            var assets = project.CreateSubdirectory("images");
            // A valid, one-pixel PNG. The host decodes it and returns its canonical thumbnail.
            File.WriteAllBytes(Path.Combine(assets.FullName, "notebook.png"), Convert.FromBase64String(
                "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGOI7tr3HwAFigKjZ9TtQgAAAABJRU5ErkJggg=="));
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"),
                """{"language":"en","sidebar_layout":"grouped"}""");
            File.WriteAllText(Path.Combine(directory.FullName, "sessions.json"), JsonSerializer.Serialize(new {
                projects = new[] { new { id = "notes", name = "Field Notes", root = project.FullName, created_at = 100 } },
                sessions = new[] { new { id = "search", project_id = "notes", title = "Search", provider = "codex",
                    cwd = project.FullName, created_at = 101, updated_at = 102 } }
            }));
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            bool Shows(string text) => app.FindAllContainingText(text).Any(n => n.Content == text);
            void WaitFor(Func<bool> ready) => app.RunUntil(ready, TimeSpan.FromSeconds(20));
            try
            {
                WaitFor(() => workspace.Online && app.FindAllContainingText("Field Notes").Any(n =>
                    n.Content == "Field Notes" && n.BoundsInWindow.X < 250 && n.BoundsInWindow.Width > 0));
                app.RightClick(app.FindAllContainingText("Field Notes").First(n => n.Content == "Field Notes" && n.BoundsInWindow.X < 250));
                WaitFor(() => Shows("Change project icon"));
                app.Click(app.FindByText("Change project icon"));
                WaitFor(() => Shows("images"));
                var filter = app.FindByLabel("Filter folders and images…");
                app.Fill(filter, "absent");
                WaitFor(() => Shows("No matching folders or images."));
                app.Fill(filter, "");
                app.Click(app.FindByLabel("images"));
                WaitFor(() => Shows("notebook.png"));
                app.Click(app.FindByLabel("notebook.png"));
                app.Click(app.FindByText("Use image"));
                WaitFor(() => !Shows("Change project icon"));
                Assert.AreEqual(1, Directory.GetFiles(Path.Combine(directory.FullName, "project-icons"), "*.png").Length);
                Assert.IsEmpty(workspace.Error, workspace.Error);
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(30)); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(recursive: true);
        }
    }
}
