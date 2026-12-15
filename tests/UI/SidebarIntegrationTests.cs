using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;
using Fuju.Platform;
using Fuju.Accessibility;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class SidebarIntegrationTests
{
    [TestMethod]
    public void OtherThreadRenamedWhileChoosingAProjectKeepsTheOriginalKeyboardTarget()
    {
        using var ui = new ThreadSidebar();
        ui.Ready();
        ui.Open("a", "North");
        var app = ui.App;
        var add = app.FindAccessible(SemanticRole.Button, "Add project");
        Assert.IsTrue(app.PerformAccessibilityAction(add, SemanticAction.Focus));
        Assert.IsTrue(app.PerformAccessibilityAction(add, SemanticAction.Click));
        ui.Wait(() => app.FocusedNode?.TestIdentifier == "add-project-input");
        int before = ui.Shell.IndexRevision;
        var reply = app.Await(ui.Shell.SendCommand("rename_session", new() { ["session_id"] = "b", ["title"] = "Depot" }));
        Assert.AreEqual("unit", (string?)reply?["type"]);
        ui.Wait(() => ui.Shell.IndexRevision > before);
        app.Press(Key.Escape);
        ui.Wait(() => !ui.Has("add-project-input"));
        ui.Wait(() => app.FindAllAccessible(SemanticRole.Button).Any(b => b.Name == "Thread Depot"));
        Assert.IsTrue(add.Node!.IsMounted);
        Assert.AreSame(add.Node, app.FocusedNode);
    }

    private static void ClickControl(UITest app, Node control)
    {
        var box = control.BoundsInWindow;
        app.Window.Click(new Point(box.X + box.Width / 2, box.Y + box.Height / 2));
    }

    [TestMethod]
    public async Task AnExistingProjectCanBeFoundAndOpenedFromTheGroupedSidebar()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-sidebar-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            var path = directory.CreateSubdirectory("sidebar-project").FullName;
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"),
                """{"language":"en","sidebar_layout":"grouped","future_option":17}""");
            string projectId;
            await using (var host = new Connection())
            {
                await host.StartAsync(null, _ => { }, _ => { });
                using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(30));
                var project = await host.RequestAsync("command", "create_project", new JsonObject { ["root"] = path }, timeout.Token);
                projectId = (string)project!["content"]!;
            }
            Assert.AreEqual(path, (string?)ProfileReadback.Project(directory, projectId)?["root"]);
            Assert.AreEqual("grouped", (string?)DevicePreferences.Read("sidebar_layout"));
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            try
            {
                string create = "new-in-project-" + projectId;
                app.RunUntil(() => app.FindAll<Node>().Any(n => n.TestIdentifier == create), TimeSpan.FromSeconds(30));
                ClickControl(app, app.FindByTestId(create));
                bool ThreadRow(Node n) => n.TestIdentifier is { } key && key.StartsWith("thread-", StringComparison.Ordinal) && key != "thread-search";
                app.RunUntil(() => app.FindAll<Node>().Any(n => n.TestIdentifier == "message-input"), TimeSpan.FromSeconds(30));
                Assert.IsFalse(app.FindAll<Node>().Any(ThreadRow));
                app.Click("message-input");
                app.Type("Review the release notes");
                app.RunUntil(() => app.FindAll<Node>().Any(ThreadRow), TimeSpan.FromSeconds(30));
                string thread = app.FindAll<Node>().Single(ThreadRow).TestIdentifier!;
                app.Click("sidebar-search");
                app.RunUntil(() => workspace.Page == "palette");
                var search = app.FindByLabel("Search commands, projects, and threads…");
                app.Fill(search, "absent-123");
                app.RunUntil(() => app.FindByText("No matches") != null);
                app.Press(Key.Escape);
                app.Click(thread);
                app.RunUntil(() => workspace.Page == "chat");
                var conversation = app.Find(n => n.TestIdentifier == "conversation").BoundsInWindow;
                Assert.AreEqual(256f, conversation.X, 1f);
                Assert.AreEqual(944f, conversation.Width, 1f);
                app.Click(app.FindByLabel("Collapse sidebar"));
                app.RunUntil(() => (bool?)DevicePreferences.Read("sidebar_collapsed") == true);
                app.Click(app.FindByLabel("Expand sidebar"));
                app.RunUntil(() => (bool?)DevicePreferences.Read("sidebar_collapsed") == false);
                Assert.AreEqual(17, (int?)DevicePreferences.Read("future_option"));
                Assert.IsEmpty(workspace.Error, workspace.Error);
            }
            finally { app.Await(workspace.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(recursive: true);
        }
    }

#if !TCODE_VISUAL_PHONE
    [TestMethod]
    public void AThreadPickerCanOverlayANarrowDesktopWindowWithoutChangingTheWideLayout()
    {
        using var ui = new ThreadSidebar();
        ui.Ready();
        ui.Open("a", "North");
        var app = ui.App;
        Assert.IsTrue(app.FindAccessible(SemanticRole.Button, "Thread North").Selected);
        Assert.IsTrue(app.FindAccessible(SemanticRole.Button, "Send message").IsDisabled);
        var preference = DevicePreferences.Read("sidebar_collapsed")?.ToString();
        app.Click(app.FindByTestId("message-input"));
        app.Type("North draft");
        app.Window.Resize(new Size(390, 844), 1);
        app.Window.Frame();
        app.RunUntilIdle();
        Assert.IsTrue(app.FindByTestId("conversation").BoundsInWindow.Width >= 360);
        ClickControl(app, app.FindByLabel("Expand sidebar"));
        ui.Wait(() => ui.Has("thread-b"));
        app.Press(Key.Escape);
        ui.Wait(() => ui.Title("North") && !ui.Has("thread-b"));
        ClickControl(app, app.FindByLabel("Expand sidebar"));
        ui.Wait(() => ui.Has("thread-b"));
        app.AdvanceTime(app.Host.Theme.Get(Fuju.Fluent.FluentMotion.ControlNormal).Duration);
        ui.Open("b", "South");
        ui.Wait(() => !ui.Has("thread-b"));
        app.Window.Resize(new Size(1200, 844), 1);
        app.Window.Frame();
        ui.Wait(() => ui.Has("thread-a") && ui.Title("South"));
        Assert.IsFalse(app.FindAccessible(SemanticRole.Button, "Thread North").Selected);
        Assert.IsTrue(app.FindAccessible(SemanticRole.Button, "Thread South").Selected);
        ui.Open("a", "North");
        ui.Wait(() => ((TextEditorNode)app.FindByTestId("message-input")).Text == "North draft");
        Assert.AreEqual(preference, DevicePreferences.Read("sidebar_collapsed")?.ToString());
    }
#endif

    [TestMethod]
    public void RenameEditsTheSidebarInPlaceAndOnlyEnterSaves()
    {
        var profile = Directory.CreateTempSubdirectory("tcode-rename-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            string root = profile.CreateSubdirectory("notes").FullName;
            File.WriteAllText(Path.Combine(profile.FullName, "sessions.json"), new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject { ["id"] = "p", ["name"] = "Notes", ["root"] = root, ["created_at"] = 100 }),
                ["sessions"] = new JsonArray(new JsonObject { ["id"] = "rename", ["title"] = "Original title", ["provider"] = "codex",
                    ["cwd"] = root, ["project_id"] = "p", ["created_at"] = 100, ["updated_at"] = 101 },
                    new JsonObject { ["id"] = "other", ["title"] = "Another thread", ["provider"] = "codex", ["cwd"] = root,
                        ["project_id"] = "p", ["created_at"] = 99, ["updated_at"] = 100 })
            }.ToJsonString());
            using var app = UITest.Mount(() => new Workspace("", () => { }), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            try
            {
                Node Thread() => app.FindByTestId("thread-rename");
                TextEditorNode CurrentField() => (TextEditorNode)app.FindByTestId("thread-rename-input");
                void Edit(bool changeAnotherThread = false)
                {
                    app.RightClick(Thread());
                    app.RunUntil(() => app.TryFind(n => n is TextNode { Content: "Rename thread" } &&
                        n.IsMounted && n.IsVisible && n.BoundsInWindow.Width > 0) != null);
                    if (changeAnotherThread)
                    {
                        var menu = app.FindAccessible(SemanticRole.Menu, "Original title");
                        var names = menu.DescendantsAndSelf().Where(entry => entry.Role is SemanticRole.MenuItem
                            or SemanticRole.MenuItemCheckBox).Select(entry => entry.Name).ToList();
                        Assert.AreEqual("Open in new pane", names[0]);
                        Assert.IsTrue(names.IndexOf("Link pull request…") > names.IndexOf("Rename thread"));
                        Assert.IsTrue(names.IndexOf("Copy thread ID") < names.IndexOf("Export as Tcode JSONL"));
                        Assert.IsFalse(names.Contains("Arrange threads…"));
                        var ack = app.Await(workspace.SendCommand("rename_session", new() { ["session_id"] = "other", ["title"] = "Updated while menu is open" }));
                        Assert.AreEqual("unit", ack?["type"]?.ToString());
                        app.RunUntil(() => workspace.GroupThreads("").Any(thread => thread["title"]?.ToString() == "Updated while menu is open"));
                        app.RunUntil(() => app.FindAll<TextNode>().Any(node => node.Content == "Updated while menu is open"));
                    }
                    app.Click(app.FindByText("Rename thread"));
                    app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "thread-rename-input")?.IsFocused == true);
                }
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "thread-rename") != null, TimeSpan.FromSeconds(30));
                var bounds = Thread().BoundsInWindow;
                Edit(changeAnotherThread: true);
                var field = CurrentField();
                Assert.AreEqual((0, "Original title".Length), field.Selection);
                Assert.IsTrue(field.BoundsInWindow.X >= bounds.X && field.BoundsInWindow.Right <= bounds.Right);
                app.Type("Unsaved");
                Assert.AreEqual("Unsaved", field.Text);
                app.Press(Key.Escape);
                app.Expect("thread-rename-input").IsAbsent();
                Assert.IsNotNull(app.FindByLabel("Thread Original title"));
                Edit();
                app.Type("Also unsaved");
                app.Press(Key.Tab);
                app.Expect("thread-rename-input").IsAbsent();
                Edit();
                app.Type("Saved tite");
                app.Press(Key.ArrowLeft);
                Assert.AreEqual((9, 9), CurrentField().Selection);
                var ack = app.Await(workspace.SendCommand("rename_session", new() { ["session_id"] = "other", ["title"] = "Updated by host" }));
                Assert.AreEqual("unit", ack?["type"]?.ToString());
                app.RunUntil(() => app.FindAllAccessible(SemanticRole.Button).Any(n => n.Name == "Thread Updated by host"));
                var previousRevision = workspace.IndexRevision;
                var updated = app.Await(workspace.SendCommand("rename_session", new() { ["session_id"] = "rename", ["title"] = "External title" }));
                Assert.AreEqual("unit", updated?["type"]?.ToString());
                app.RunUntil(() => workspace.IndexRevision > previousRevision &&
                    workspace.GroupThreads("").Any(thread => thread["title"]?.ToString() == "External title"));
                var current = CurrentField();
                Assert.IsTrue(current.IsMounted && current.IsFocused);
                Assert.AreEqual("Saved tite", current.Text);
                Assert.AreEqual((9, 9), current.Selection);
                app.Type("l");
                Assert.AreEqual("Saved title", CurrentField().Text);
                app.Press(Key.Enter);
                app.RunUntil(() => app.FindAllAccessible(SemanticRole.Button).Any(n => n.Name == "Thread Saved title"));
            }
            finally { app.Await(workspace.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            profile.Delete(recursive: true);
        }
    }

    [TestMethod]
    public void HoldingAThreadOpensItsActionsWithoutSelectingIt()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-touch-actions-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            var project = directory.CreateSubdirectory("notes").FullName;
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"),
                """{"language":"en","sidebar_layout":"grouped"}""");
            var index = new
            {
                projects = new[] { new { id = "notes", name = "Notes", root = project, created_at = 100 } },
                sessions = new object[]
                {
                    new { id = "hold", project_id = "notes", title = "Review notes",
                        provider = "codex", cwd = project, created_at = 101, updated_at = 102 },
                    new { id = "past", project_id = "notes", title = "Signed notes",
                        provider = "codex", cwd = project, created_at = 100, updated_at = 101,
                        settled_at = 102, settled_override = "settled" }
                }
            };
            File.WriteAllText(Path.Combine(directory.FullName, "sessions.json"), System.Text.Json.JsonSerializer.Serialize(index));

            var workspace = new Workspace("", () => { });
            workspace.RequestThread("hold", null);
            using var app = UITest.Mount(() => workspace, new Size(390, 844));
            try
            {
                app.RunUntil(() => workspace.Page == "chat", TimeSpan.FromSeconds(30));
                workspace.Page = "threads";
                app.RunUntil(() => app.FindAll<Node>().Any(n => n.TestIdentifier == "thread-hold"), TimeSpan.FromSeconds(30));
                Node Thread() => app.FindByTestId("thread-hold");
                bool MenuOpen() => app.FindAll<Node>().Any(n => n.TestIdentifier == "thread-actions");
                if (DesignWindow.MobileLayout)
                {
                    Thread().Focus();
                    app.Press(NamedKey.F10, KeyModifiers.Shift);
                    app.RunUntil(MenuOpen);
                    app.Press(Key.ArrowDown);
                    app.Press(Key.Escape);
                    app.RunUntil(() => !MenuOpen());
                }
                var bounds = Thread().BoundsInWindow;
                var point = new Point(bounds.X + 20, bounds.Y + bounds.Height / 2);
                var press = new PointerEvent(PointerEventKind.Down, point, PointerButton.Primary)
                    { PointerType = PointerType.Touch, PointerId = 1 };
                app.Window.Pointer(press);
                for (int i = 0; i < 12; i++) app.AdvanceTime(TimeSpan.FromMilliseconds(100));
                app.Window.Pointer(press with { Kind = PointerEventKind.Up });
                app.RunUntilIdle();
                Assert.AreEqual(1, app.Window.LongPressFeedbacks);
                Assert.AreEqual("threads", workspace.Page);
                if (DesignWindow.MobileLayout)
                {
                    workspace.Revision++;
                    workspace.IndexRevision++;
                    app.RunUntilIdle();
                    Assert.IsTrue(MenuOpen());
                    var actions = app.FindAccessible(SemanticRole.Menu, "Review notes").DescendantsAndSelf()
                        .Where(e => e.Role is SemanticRole.MenuItem or SemanticRole.MenuItemCheckBox).ToArray();
                    CollectionAssert.AreEqual(new[] { "Rename thread", "Regenerate title", "Fork", "Move to project…",
                        "Link pull request…", "Mark unread", "Pin thread", "Settle thread", "Arrange threads…",
                        "Add to Follow-up", "Park", "Enabled", "Disabled", "Copy workspace path", "Copy thread ID",
                        "Export as Tcode JSONL", "Export as Markdown", "Archive thread", "Delete" },
                        actions.Take(19).Select(e => e.Name).ToArray());
                    Assert.AreEqual(true, app.FindAccessible(SemanticRole.MenuItemCheckBox, "Enabled").Toggled);
                    Assert.AreEqual(false, app.FindAccessible(SemanticRole.MenuItemCheckBox, "Disabled").Toggled);
                    var menuBounds = app.FindByTestId("thread-actions").BoundsInWindow;
                    Assert.IsTrue(menuBounds.Width < 360 && menuBounds.Y >= 8 && menuBounds.Bottom <= 836);
                    app.Click(app.FindByText("Add to Follow-up"));
                    app.RunUntil(() => !MenuOpen());
                    void OpenMenu()
                    {
                        Thread().Focus();
                        app.Press(NamedKey.F10, KeyModifiers.Shift);
                        app.RunUntil(MenuOpen);
                    }
                    app.RunUntil(() =>
                    {
                        if (!MenuOpen()) OpenMenu();
                        if (app.FindAll<TextNode>().Any(n => n.Content == "Remove from Follow-up")) return true;
                        app.Press(Key.Escape);
                        return false;
                    }, TimeSpan.FromSeconds(10));
                    app.Click(app.FindByText("Arrange threads…"));
                    app.RunUntil(() => workspace.Page == "arrange");
                    Node Handle() => app.FindByTestId("arrange-handle-hold");
                    bool Count(string text) => app.FindAll<TextNode>().Any(n => n.Content == text);
                    Assert.AreEqual(DragEffects.Move, app.DragAndDrop(Handle(),
                        app.FindByText("No pinned threads. Drag one here to pin it.")));
                    app.RunUntil(() => Count("Pinned (1)") && Count("Active (0)"), TimeSpan.FromSeconds(10));
                    Assert.AreEqual(DragEffects.Move, app.DragAndDrop(Handle(), app.FindByText("Active (0)")));
                    app.RunUntil(() => Count("Pinned (0)") && Count("Active (1)"), TimeSpan.FromSeconds(10));
                    app.Click(app.FindByText("Settled (1)"));
                    app.RunUntil(() => Count("Signed notes"));
                    Assert.AreEqual(DragEffects.Move, app.DragAndDrop(app.FindByTestId("arrange-handle-past"),
                        app.FindByText("Active (1)")));
                    app.RunUntil(() => Count("Active (2)") && Count("Settled (0)"));
                    app.Click("arrange-done");
                    app.RunUntil(() => workspace.Page == "threads");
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

    [TestMethod]
    public void OpeningMachinesLoadsSavedGroupsAfterItsThreadButtonUnmounts()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-machine-list-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"), """{"language":"en"}""");
            File.WriteAllText(Path.Combine(directory.FullName, "hosts.json"), """
                [{"host_id":"d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
                  "name":"Notebook desk","group_id":"lab","group_name":"Notebook lab",
                  "traverse":["https://127.0.0.1:9/fixture-manifest"],"addrs":["127.0.0.1:9"]}]
                """);
            using var app = UITest.Mount(() => new Machines(), new Size(390, 844));
            var workspace = app.Find<Workspace>();
            try
            {
                app.RunUntil(() => workspace.Online, TimeSpan.FromSeconds(30));
                app.Click(app.FindByLabel("Machines"));
                app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == "Notebook lab"), TimeSpan.FromSeconds(15));
                Assert.IsNotNull(app.FindByText("Notebook desk"));
                if (Design.CompactFor(app.Host.AppWindow))
                {
                    void OpenRemoval()
                    {
                        app.RunUntilIdle();
                        var bounds = app.FindByLabel("Actions for Notebook desk").BoundsInWindow;
                        var point = new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2);
                        app.Window.Down(point, PointerButton.Primary);
                        workspace.Revision++;
                        app.RunUntilIdle();
                        app.Window.Up(point, PointerButton.Primary);
                        app.RunUntilIdle();
                        app.Click(app.FindByText("Remove"));
                        app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content.StartsWith("This device forgets")), TimeSpan.FromSeconds(8));
                    }
                    OpenRemoval();
                    app.Click(app.FindByLabel("Cancel"));
                    Assert.IsNotNull(app.FindByText("Notebook desk"));
                    OpenRemoval();
                    app.Click(app.FindByLabel("Remove"));
                    app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == "No machines added yet."), TimeSpan.FromSeconds(15));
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

    [TestMethod]
    public void PagingOneShelfKeepsTheChatOtherProjectsAndReadingPosition()
    {
        using var view = new TimelineFixture((root, _) =>
        {
            string directory = Path.GetDirectoryName(root)!;
            string file = Path.Join(directory, "sessions.json");
            var index = JsonNode.Parse(File.ReadAllText(file))!;
            string month = Directory.CreateDirectory(Path.Join(directory, "month")).FullName;
            index["projects"]!.AsArray().Add(new JsonObject
                { ["id"] = "month", ["name"] = "Month", ["root"] = month, ["created_at"] = 100 });
            foreach (var (project, path, count) in new[] { ("journal", root, 36), ("month", month, 11) })
                for (int i = 0; i < count; i++)
                    index["sessions"]!.AsArray().Add(new JsonObject
                    {
                        ["id"] = $"{project}-{i:D2}", ["title"] = $"Notes {i}", ["provider"] = "codex",
                        ["project_id"] = project, ["cwd"] = path, ["created_at"] = 100, ["updated_at"] = 101,
                        ["settled_at"] = 102, ["settled_override"] = "settled"
                    });
            File.WriteAllText(file, index.ToJsonString());
            File.WriteAllText(Path.Join(directory, "mobile.json"), """{"language":"en","sidebar_layout":"grouped"}""");
        }, ("today", ["""{"type":"item_completed","id":"1","content":{"kind":"assistant_message","text":"Notes"}}"""]));
        var app = view.App;
        bool Shown(string id) => app.TryFind(node => node.TestIdentifier == "thread-" + id) != null;
        ClickControl(app, app.FindByLabel("Settled 11"));
        app.RunUntil(() => Shown("month-00"));
        ClickControl(app, app.FindByLabel("Settled 36"));
        app.RunUntil(() => Shown("journal-00"));
        ClickControl(app, app.FindByTestId("more-settled-journal"));
        app.RunUntil(() => Shown("journal-10") || view.Shell.Page != "chat");
        Assert.AreEqual("chat", view.Shell.Page);
        var list = (ListNode)app.FindByTestId("sidebar-threads");
        list.ScrollToIndex(list.Count - 1);
        app.RunUntilIdle();
        Assert.IsTrue(Shown("journal-34"));
        Assert.IsFalse(Shown("journal-35"));
        Assert.IsTrue(Shown("month-09"));
        Assert.IsFalse(Shown("month-10"));
        list.ScrollToIndex(26);
        app.RunUntilIdle();
        list.ScrollBy(0, 11);
        app.RunUntilIdle();
        float top = app.FindByTestId("thread-journal-28").BoundsInWindow.Y;
        ClickControl(app, app.FindByLabel("Switch to flat thread list"));
        app.RunUntil(() => app.FindAllAccessible(SemanticRole.Button).Any(b => b.Name == "Group by project"));
        ClickControl(app, app.FindByLabel("Group by project"));
        app.RunUntil(() => Shown("journal-28"));
        app.RunUntilIdle();
        Assert.AreEqual(top, app.FindByTestId("thread-journal-28").BoundsInWindow.Y, 1f);
    }

    [TestMethod]
    public async Task OpeningASettledThreadOutsideTheIndexRevealsItsProjectShelf()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-settled-sidebar-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            var project = directory.CreateSubdirectory("notes");
            var index = new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject
                {
                    ["id"] = "notes", ["name"] = "Notes", ["root"] = project.FullName, ["created_at"] = 100
                }),
                ["sessions"] = new JsonArray(new JsonObject
                {
                    ["id"] = "done", ["title"] = "Finished notes", ["provider"] = "codex", ["cwd"] = project.FullName,
                    ["project_id"] = "notes", ["created_at"] = 101, ["updated_at"] = 102,
                    ["settled_at"] = 103, ["settled_override"] = "settled"
                })
            };
            File.WriteAllText(Path.Combine(directory.FullName, "sessions.json"), index.ToJsonString());
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"), """{"language":"en","sidebar_layout":"grouped"}""");
            await using (var host = new Connection())
            {
                await host.StartAsync(null, _ => { }, _ => { });
                using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(30));
                var page = await host.RequestAsync("query", "thread_family", new JsonObject { ["session_id"] = "done" }, timeout.Token);
                Assert.AreEqual("done", (string?)page?["content"]?["sessions"]?[0]?["id"]);
            }

            using var app = UITest.Mount(() => new Machines(), new Size(1200, 800));
            var workspace = app.Find<Workspace>();
            try
            {
                bool Shown() => app.FindAll<Node>().Any(n => n.TestIdentifier == "thread-done");
                app.RunUntil(() => app.FindAllAccessible(Fuju.Accessibility.SemanticRole.Button)
                    .Any(button => button.Name == "Settled 1"), TimeSpan.FromSeconds(30));
                Assert.IsFalse(Shown());
                ClickControl(app, app.FindByLabel("Settled 1"));
                app.RunUntil(Shown, TimeSpan.FromSeconds(30));
                ClickControl(app, app.FindByLabel("Settled 1"));
                app.RunUntil(() => !Shown(), TimeSpan.FromSeconds(8));
                app.Host.AppWindow.Post(() => workspace.RequestThread("done", null));
                app.RunUntil(Shown, TimeSpan.FromSeconds(30));
                ClickControl(app, app.FindByLabel("Settled 1"));
                app.RunUntilIdle();
                Assert.IsTrue(Shown());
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
