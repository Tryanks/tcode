using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class PullRequestDialogTests
{
    [TestMethod]
    public void LinkingAReferenceShowsHostValidationInsideTheEditor()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-pr-dialog-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            var project = directory.CreateSubdirectory("notebook").FullName;
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"),
                """{"language":"en","navigation":{"panel":"pull_requests"}}""");
            var index = new
            {
                projects = new[] { new { id = "notes", name = "Notes", root = project, created_at = 100 } },
                sessions = new[] { new { id = "review", project_id = "notes", title = "Review notes",
                    provider = "codex", cwd = project, created_at = 101, updated_at = 102 } }
            };
            File.WriteAllText(Path.Combine(directory.FullName, "sessions.json"), System.Text.Json.JsonSerializer.Serialize(index));
            var workspace = new Workspace("", () => { });
            workspace.RequestThread("review", null);
            using var app = UITest.Mount(() => workspace, new Size(1200, 800));
            bool Shows(string text) => app.FindAllContainingText(text).Any(n => n.Content == text);
            void WaitFor(Func<bool> ready) => app.RunUntil(ready, TimeSpan.FromSeconds(20));
            void Click(Node node)
            {
                var box = node.BoundsInWindow;
                app.Window.Click(new Point(box.X + box.Width / 2, box.Y + box.Height / 2));
            }
            try
            {
                WaitFor(() => app.FindAll<Node>().Any(n => n.TestIdentifier == "open-tools-dock"));
                Click(app.FindByTestId("open-tools-dock"));
                WaitFor(() => app.FindAll<Node>().Any(n => n.TestIdentifier == "tool-pullrequests"));
                Click(app.FindByTestId("tool-pullrequests"));
                WaitFor(() => Shows("Link pull request…"));
                Click(app.FindByText("Link pull request…"));
                WaitFor(() => Shows("Paste a pull request URL."));
                app.Press(Key.Enter);
                WaitFor(() => Shows("Paste a pull request URL, or enter 123 or #123."));
                var field = app.FindByLabel("Pull request URL, or #123");
                app.Fill(field, "invalid reference");
                Assert.IsFalse(Shows("Paste a pull request URL, or enter 123 or #123."));
                app.Press(Key.Enter);
                WaitFor(() => Shows("That isn't a pull request URL or number."));
                Assert.IsEmpty(workspace.Error);
                app.Press(Key.Escape);
                WaitFor(() => !Shows("Paste a pull request URL."));
                app.RightClick(app.FindByTestId("header-thread-title"));
                WaitFor(() => Shows("Copy title"));
                app.Click(app.FindByText("Copy title"));
                WaitFor(() => app.Platform.TestClipboard.Text == "Review notes");
                app.RightClick(app.FindByTestId("header-thread-title"));
                var dockLabel = app.Within("side-tool-panel").FindByText("What the model sees");
                app.Click(app.FindAllContainingText("What the model sees").Single(n =>
                    n.Content == "What the model sees" && n != dockLabel));
                WaitFor(() => Shows("Tools"));
                app.Press(Key.Escape);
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
