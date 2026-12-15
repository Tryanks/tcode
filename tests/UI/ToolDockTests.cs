using System.Text.Json.Nodes;
using Fuju;
using Fuju.Input;
using Fuju.Platform;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ToolDockTests
{
    [TestMethod]
    public void ResizingSharesTheWidthWhileEscapeDismissesOnlyThePanelCoveringTheActiveThread()
    {
        using var ui = new ThreadSidebar(new Size(2100, 1000));
        ui.Ready();
        ui.Open("a", "North");
        var app = ui.App;
        app.FindByLabel("Settings").Focus();
        app.Press('d', KeyModifiers.Control);
        ui.Wait(() => ui.Has("pane-content-1"));
        ui.Open("b", "South");

        Node? In(int pane, string id) => app.Within("pane-content-" + pane)
            .TryFind(n => n.TestIdentifier == id && n.BoundsInWindow.Width > 0);
        Workspace South() => app.FindAll<Workspace>().Single(w => w != ui.Shell);
        ui.Wait(() => In(0, "open-tools-dock") != null && In(1, "open-tools-dock") != null);
        var tools = In(1, "open-tools-dock")!.BoundsInWindow;
        var press = new Point(tools.X + tools.Width / 2, tools.Y + tools.Height / 2);
        app.Window.Move(press);
        app.Window.Down(press, PointerButton.Primary);
        var reply = app.Await(ui.Shell.SendCommand("rename_session", new() { ["session_id"] = "a", ["title"] = "North platform" }));
        Assert.AreEqual("unit", (string?)reply?["type"]);
        ui.Wait(() => app.Within("pane-content-0").FindAll<TextNode>().Any(text =>
            text.TestIdentifier == "header-thread-title" && text.Content == "North platform"));
        app.Window.Up(press, PointerButton.Primary);
        ui.Wait(() => In(1, "tool-tasks") != null);
        Assert.IsFalse(ui.Shell.IsToolOpen("diff"));
        app.Click(In(1, "tool-tasks")!);
        app.Click(In(0, "open-tools-dock")!);
        ui.Wait(() => In(0, "conversation-side-dock") != null && In(1, "conversation-side-dock") != null);
        if (OperatingSystem.IsWindows())
        {
            Assert.IsNull(In(0, "window-caption"));
            Assert.AreEqual(138, In(1, "window-caption")!.BoundsInWindow.Width, 1);
        }
        app.Press(Key.Escape);
        app.RunUntilIdle();
        Assert.IsTrue(ui.Shell.IsToolOpen("diff"));
        Assert.IsTrue(South().IsToolOpen("plan"));

        var side = (SplitPanelNode)In(0, "conversation-side-dock")!;
        app.Click(side.Divider);
        app.Press(Key.ArrowLeft);
        ui.Wait(() => DevicePreferences.Read("right_panel_width") != null);
        var width = (int)DevicePreferences.Read("right_panel_width")!;
        Assert.AreEqual(width, In(1, "side-tool-panel")!.BoundsInWindow.Width, 1);

        app.Click(In(1, "tool-tasks")!);
        app.Press(Key.Enter, KeyModifiers.Control | KeyModifiers.Shift);
        ui.Wait(() => !ui.Has("pane-content-0") && South().IsToolOpen("plan"));
        app.Press(Key.Enter, KeyModifiers.Control | KeyModifiers.Shift);
        ui.Wait(() => ui.Has("pane-content-0") && South().IsToolOpen("plan"));
        app.Window.Resize(new Size(1060, 970), 1);
        app.Window.Frame();
        ui.Wait(() => In(0, "message-input") == null && In(1, "message-input") == null);
        app.Click(In(1, "tool-tasks")!);
        app.Press(Key.Escape);
        ui.Wait(() => In(1, "message-input")?.IsFocused == true);
        Assert.IsNotNull(In(0, "side-tool-panel"));
        Assert.IsNull(In(1, "side-tool-panel"));
        if (OperatingSystem.IsWindows())
        {
            Assert.IsNull(In(0, "window-caption"));
            Assert.IsNotNull(In(1, "window-caption"));
        }
        app.Type("south ticket");
        app.Window.Resize(new Size(2100, 1000), 1);
        app.Window.Frame();
        ui.Wait(() => In(0, "conversation-side-dock") != null);
        Assert.AreEqual("south ticket", ((TextEditorNode)In(1, "message-input")!).Text);
        Assert.AreEqual(width, In(0, "side-tool-panel")!.BoundsInWindow.Width, 1);
    }

    [TestMethod]
    public async Task DesktopThreadSharesWidePanesAndRetainsTheTerminalAfterNarrowing()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-dock-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            var projectPath = directory.CreateSubdirectory("dock-project").FullName;
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"),
                """{"language":"en","sidebar_layout":"grouped","right_panel_width":405,"navigation":{"panel":"diff"}}""");
            string projectId;
            await using (var host = new Connection())
            {
                using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(30));
                await host.StartAsync(null, _ => { }, _ => { });
                var project = await host.RequestAsync("command", "create_project",
                    new JsonObject { ["root"] = projectPath }, timeout.Token);
                projectId = (string)project!["content"]!;
            }

            using var app = UITest.Mount(() => new Machines(), new Size(1360, 870));
            var workspace = app.Find<Workspace>();
            bool Has(string id) => app.FindAll<Node>().Any(node => node.TestIdentifier == id);
            Node Item(string id) => app.Find(node => node.TestIdentifier == id);
            void ClickAt(Rect bounds) => app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
            void Click(string id) => ClickAt(Item(id).BoundsInWindow);
            void WaitFor(Func<bool> ready, TimeSpan? timeout = null,
                [System.Runtime.CompilerServices.CallerArgumentExpression(nameof(ready))] string? step = null)
            {
                try { app.RunUntil(ready, timeout); }
                catch (UITestException ex)
                {
                    var controls = string.Join(", ", app.FindAll<Node>().Select(n => n.TestIdentifier).Where(id => id != null));
                    Assert.Fail($"{step}: {ex.Message} Page={workspace.Page}, error={workspace.Error}. Controls: {controls}");
                }
            }
            try
            {
                string create = "new-in-project-" + projectId;
                WaitFor(() => Has(create), TimeSpan.FromSeconds(30));
                Click(create);
                WaitFor(() => Has("message-input"), TimeSpan.FromSeconds(30));
                WaitFor(() => Has("open-tools-dock"));
                Click("open-tools-dock");
                WaitFor(() => Has("conversation-side-dock") && Has("tool-changes") && Has("message-input"));
                var chat = Item("conversation").BoundsInWindow;
                var switcher = Item("tool-changes").BoundsInWindow;
                Assert.IsTrue(chat.Width > 300 && chat.X + chat.Width <= switcher.X + 1);
                var side = (SplitPanelNode)Item("conversation-side-dock");
                int width = OperatingSystem.IsWindows() ? 320 + 3 * 46 : 405;
                Assert.AreEqual(width, side.Bounds.Width - 1 - side.StartSize, 1);
                Assert.AreEqual(405, (int?)DevicePreferences.Read("right_panel_width"));
                ClickAt(side.Divider.BoundsInWindow);
                app.Press(Key.ArrowLeft);
                WaitFor(() => (int?)DevicePreferences.Read("right_panel_width") > width);
                Click("toggle-terminal-dock");
                WaitFor(() => Has("conversation-terminal-dock") && Has("conversation-side-dock") && Has("message-input"));
                chat = Item("conversation").BoundsInWindow;
                var terminal = Item("tool-terminal").BoundsInWindow;
                Assert.IsTrue(chat.Height > 150 && chat.Y + chat.Height <= terminal.Y + 1);
                Click("close-side-tool");
                WaitFor(() => !Has("conversation-side-dock") && Has("conversation-terminal-dock"));
                app.Window.Resize(new Size(470, 840), 1);
                WaitFor(() => Has("tool-terminal") && Has("message-input") && Has("conversation-terminal-dock")
                    && Item("conversation-terminal-dock").BoundsInWindow.Width <= 470);
                chat = Item("conversation").BoundsInWindow;
                terminal = Item("tool-terminal").BoundsInWindow;
                Assert.IsTrue(chat.Width > 0 && terminal.Width > 0 && chat.Height > 0 && terminal.Height > 0);
                Assert.IsTrue(chat.Y + chat.Height <= terminal.Y + 1);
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

    [TestMethod]
    public void NarrowConversationKeepsTheOtherToolActivitiesReachable()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-inline-tools-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"),
                """{"language":"en","sidebar_layout":"grouped","right_panel_width":405,"navigation":{"panel":"diff"}}""");
            var project = directory.CreateSubdirectory("notes").FullName;
            File.WriteAllText(Path.Combine(directory.FullName, "sessions.json"), System.Text.Json.JsonSerializer.Serialize(new
            {
                projects = new[] { new { id = "p", name = "Notes", root = project, created_at = 100 } },
                sessions = new object[]
                {
                    new { id = "lead", title = "Notebook", cwd = project, project_id = "p", provider = "codex", created_at = 100,
                        updated_at = 101, pull_requests = new[] { new { source = "manual", linked_at = 100,
                            url = "https://code.example.invalid/notes/project/pull/17",
                            key = new { host = "code.example.invalid", repository = "notes/project", number = 17 } } } },
                    new { id = "child", title = "Review notes", parent_session_id = "lead", project_id = "p", cwd = project,
                        provider = "codex", created_at = 100, updated_at = 101 }
                }
            }));
            var workspace = new Workspace("", () => { });
            workspace.RequestThread("lead", null);
            using var app = UITest.Mount(() => workspace, new Size(1360, 800));
            bool Visible(string id) => app.TryFind(n => n.TestIdentifier == id) is { IsMounted: true, IsVisible: true } n && n.Bounds.Width > 0;
            void Click(string id)
            {
                var bounds = app.FindByTestId(id).BoundsInWindow;
                Assert.IsTrue(bounds.Width > 0 && bounds.Height > 0, id);
                app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
            }
            try
            {
                app.RunUntil(() => workspace.Page == "chat" && Visible("thread-lead") && Visible("open-tools-dock"), TimeSpan.FromSeconds(30));
                Assert.IsFalse(Visible("tool-activity-shortcuts"));
                Click("open-tools-dock");
                app.RunUntil(() => Visible("activity-agents") && Visible("activity-pull-requests"));
                Click("activity-agents");
                app.RunUntil(() => workspace.IsToolOpen("agents") && Visible("activity-pull-requests"));
                Assert.IsFalse(Visible("activity-agents"));
                Click("activity-pull-requests");
                app.RunUntil(() => workspace.IsToolOpen("pull_requests") && Visible("activity-agents"));
                Assert.IsFalse(Visible("activity-pull-requests"));
                Click("close-side-tool");
                app.RunUntil(() => !Visible("tool-activity-shortcuts"));
                app.Window.Resize(new Size(390, 844), 1);
                if (DesignWindow.MobileLayout)
                {
                    app.RunUntil(() => Design.CompactFor(app.Host.AppWindow));
                    workspace.RequestThread("lead", null);
                    foreach (var shortcut in new[] { "activity-agents", "activity-pull-requests" })
                    {
                        app.RunUntil(() => Visible(shortcut));
                        Click(shortcut);
                        app.RunUntil(() => Visible(shortcut + "-sheet"));
                        Assert.AreEqual("chat", workspace.Page);
                        if (shortcut == "activity-pull-requests")
                            Assert.IsTrue(app.FindByLabel("Link pull request…").BoundsInWindow.Width > 340);
                        app.Press(Key.Escape);
                        app.RunUntil(() => !Visible(shortcut + "-sheet") && Visible(shortcut));
                    }
                    Click("activity-pull-requests");
                    app.RunUntil(() => Visible("activity-pull-requests-sheet"));
                    var bounds = app.Within("activity-pull-requests-sheet").FindByText("#17").BoundsInWindow;
                    var point = new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2);
                    app.Window.Down(point, PointerButton.Primary);
                    app.Await(workspace.SendCommand("rename_session", new() { ["session_id"] = "lead", ["title"] = "New title" }));
                    app.RunUntil(() => workspace.GroupThreads("").Any(row => (string?)row["title"] == "New title"));
                    app.Window.Up(point, PointerButton.Primary);
                    app.RunUntil(() => !Visible("activity-pull-requests-sheet") && workspace.IsToolOpen("pull_requests")
                        && app.FindAllContainingText("#17").Any(node => node.BoundsInWindow.Y < 52));
                    Assert.IsTrue(workspace.Back());
                    app.RunUntil(() => app.FindAllContainingText("Link pull request…").Any());
                    Assert.IsTrue(workspace.Back());
                    app.RunUntil(() => workspace.Page == "chat" && Visible("activity-pull-requests"));
                }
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
