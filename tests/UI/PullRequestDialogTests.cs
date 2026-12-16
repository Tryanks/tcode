using Fuju;
using Fuju.Platform;
using Fuju.Testing;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class PullRequestDialogTests
{
    [TestMethod]
    public void FileNavigationUsesPaneWidthAndKeepsThePatchMounted()
    {
        Node chooser = null!, toggle = null!, paths = null!, patch = null!;
        using var app = UITest.Mount(() =>
        {
            chooser = Text("1 file");
            toggle = Text("Hide list");
            paths = Column(Text("Search.cs")).Width(280);
            patch = Column(Text("return title.Contains(query);"));
            var tools = Row(chooser, Spacer().Grow(), toggle).Height(40);
            var files = new Workspace.ReviewFilesLayout(tools, patch, paths, chooser, toggle, 40);
            return Row(Spacer().Width(640), files.Grow()).AlignItems(Align.Stretch);
        }, new Size(1200, 800));

        void Check(float window, bool wide)
        {
            app.Window.Resize(new Size(window, 800), 1);
            app.RunUntilIdle();
            Assert.AreEqual(wide, paths.IsVisible);
            Assert.AreEqual(wide, toggle.IsVisible);
            Assert.AreNotEqual(wide, chooser.IsVisible);
            Assert.AreEqual(window - 640 - (wide ? 280 : 0), patch.Bounds.Width, 1);
            Assert.IsTrue(patch.IsMounted);
        }
        Check(1200, false);
        Check(1360, true);
        Check(960, false);
        Check(1560, true);
    }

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
            void Click(Node node, PointerButton button = PointerButton.Primary)
            {
                var box = node.BoundsInWindow;
                var point = new Point(box.X + box.Width / 2, box.Y + box.Height / 2);
                app.Window.Move(point);
                app.Window.Down(point, button);
                app.Window.Up(point, button);
                app.RunUntilIdle();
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
                Assert.IsEmpty(workspace.Error, workspace.Error);
                app.Press(Key.Escape);
                WaitFor(() => !field.IsMounted);
                Click(app.FindByTestId("header-thread-title"), PointerButton.Secondary);
                WaitFor(() => Shows("Copy title"));
                app.Click(app.FindByText("Copy title"));
                WaitFor(() => app.Platform.TestClipboard.Text == "Review notes");
                Click(app.FindByTestId("header-thread-title"), PointerButton.Secondary);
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
