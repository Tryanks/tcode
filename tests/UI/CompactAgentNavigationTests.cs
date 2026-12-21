#if TCODE_VISUAL_PHONE
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;
using Fuju.Platform;
using Fuju.Accessibility;
using Tcode.Host;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class CompactAgentNavigationTests
{
    [TestMethod]
    public async Task ALeadNamesThePendingAgentAndKeepsTheModelVisibleOnANarrowPhone()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-asking-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            File.WriteAllText(Path.Join(directory.FullName, "mobile.json"), """{"language":"en","sidebar_layout":"flat"}""");
            await using var host = new HostRuntime(directory.FullName);
            host.Query("ping", _ => Wire.Tag("pong"));
            host.Topic("scope", _ => Wire.Tag("scope_snapshot", new JsonObject { ["scope"] = Wire.Tag("full") }));
            foreach (var topic in new[] { "settings", "hosting", "browser_access", "providers", "runtime_events", "project_moves" })
                host.Topic(topic, _ => (JsonObject?)null);
            host.Topic("index", _ => Wire.Tag("index_snapshot", JsonNode.Parse("""
                {"sessions":[
                    {"id":"trip","title":"Trip","provider":"codex","model":"GPT-5.5"},
                    {"id":"child","parent_session_id":"trip","title":"Guide"},
                    {"id":"leaf","parent_session_id":"child","title":"Check the connection from Berlin to Prague via Dresden"},
                    {"id":"mirror","parent_session_id":"trip","native_subagent":"task","title":"Mirror"}
                ],"activity":{"trip":{"working":true},"child":{"waiting_for_input":true},
                    "leaf":{"waiting_for_approval":true},"mirror":{"waiting_for_approval":true}}}
                """)));
            await host.StartAsync();
            await using var endpoint = new LocalEndpoint(host);
            using var app = UITest.Mount(() => new Workspace("", () => { }), new Size(320, 720));
            var workspace = app.Find<Workspace>();
            try
            {
                bool Names(string value) => app.FindAllAccessible(SemanticRole.Button)
                    .Any(b => b.Name == "Thread Trip" && b.Description == value);
                void Update(string changes) => app.Await(host.OnHostAsync(() =>
                    host.Publish("index", Wire.Tag("index_activities_changed", JsonNode.Parse(changes)))));
                app.RunUntil(() => Names("Needs your approval · Check the connection from Berlin to Prague via Dresden"));
                var verb = app.FindByText("Needs your approval").BoundsInWindow;
                var model = app.FindByText("GPT-5.5").BoundsInWindow;
                Assert.IsTrue(model.Width > 0 && model.X > verb.Right && model.Right <= 320);
                Update("""{"removed":["leaf"]}""");
                app.RunUntil(() => Names("Needs your answer · Guide"));
                Update("""{"upserts":{"trip":{"asking":[{"kind":"question","agent_type":"Reviewer"},{"kind":"approval","agent_type":"Editor"}]}}}""");
                app.RunUntil(() => Names("Needs your approval · Editor"));
                Update("""{"removed":["child"],"upserts":{"trip":{"background":{"tasks":1}}}}""");
                app.RunUntil(() => Names("Background · 1 background task"));
            }
            finally { app.Await(workspace.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            ProfileReadback.RemoveCheckout(directory);
        }
    }

    private const string ChildTitle = "General purpose agent preparing the weekend departure timetable";

    private static TimelineFixture Family()
    {
        static string Note(int i) => $$$"""{"type":"item_completed","id":"n-{{{i}}}","content":{"kind":"assistant_message","text":"Notes {{{i}}}: Where the project stands and what remains to be done."}}""";
        var family = new TimelineFixture((root, _) =>
        {
            var path = Path.Combine(Path.GetDirectoryName(root)!, "sessions.json");
            var page = JsonNode.Parse(File.ReadAllText(path))!;
            var rows = page["sessions"]!.AsArray();
            rows[1]!["parent_session_id"] = "lead";
            rows[1]!["title"] = ChildTitle;
            rows[2]!["parent_session_id"] = "child";
            File.WriteAllText(path, page.ToJsonString());
        }, ("lead", Enumerable.Range(0, 68).Select(Note).ToArray()),
            ("child", [Note(88)]), ("grandchild", [Note(99)]), ("other", [Note(100)]));
        family.App.Window.Resize(new Size(390, 844), 1);
        family.App.RunUntil(() => family.App.TryFind(node => node.TestIdentifier == "compact-back") != null);
        family.App.RunUntilIdle();
        return family;
    }

    private static void Click(UITest app, string id)
    {
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == id) is { IsMounted: true, Bounds.Width: > 0, Bounds.Height: > 0 });
        var bounds = app.FindByTestId(id).BoundsInWindow;
        app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
        app.RunUntilIdle();
    }

    private static void Swipe(UITest app, float x = 7, float distance = 210, float vertical = 0)
    {
        var touch = new PointerEvent(PointerEventKind.Down, new Point(x, 317), PointerButton.Primary)
            { PointerId = 5, PointerType = PointerType.Touch };
        app.Window.Pointer(touch);
        for (int i = 1; i < 6; i++)
            app.Window.Pointer(new PointerEvent(PointerEventKind.Move,
                new Point(x + distance * i / 6, 317 + vertical * i / 6), PointerButton.None)
                { PointerId = 5, PointerType = PointerType.Touch });
        app.Window.Pointer(new PointerEvent(PointerEventKind.Up, new Point(x + distance, 317 + vertical), PointerButton.Primary)
            { PointerId = 5, PointerType = PointerType.Touch });
        app.RunUntilIdle();
    }

    private static void WaitForThread(UITest app, string id)
    {
        app.RunUntil(() => app.FindAll<TextNode>().Any(node => node.TestIdentifier == "header-thread-title" &&
            node.Content == (id == "child" ? ChildTitle : "Thread • " + id)) && Timeline(app) is { Count: > 0 });
        app.RunUntilIdle();
    }

    private static ListNode<ConversationPresentation.Row, string>? Timeline(UITest app) =>
        app.FindAll<ListNode<ConversationPresentation.Row, string>>().FirstOrDefault(l => l.TestIdentifier == "conversation-timeline");

    [TestMethod]
    public void TerminalKeepsFocusAndCompositionThroughPtyEchoAndThreadChanges()
    {
        using var family = Family();
        var app = family.App;
        family.Shell.OpenTool("terminal");
        Node? Grid() => app.TryFind(n => n.TestIdentifier?.StartsWith("terminal-grid-", StringComparison.Ordinal) == true);
        app.RunUntil(() => Grid() is { IsMounted: true } && app.Window.TextInput.IsActive, TimeSpan.FromSeconds(10));
        var grid = Grid();
        var revision = family.Shell.ToolRevision;
        app.Commit("echo ");
        app.RunUntil(() => family.Shell.ToolRevision > revision);
        Assert.AreSame(grid, Grid(), "PTY output must not replace the input target.");
        app.Window.CompositionStart();
        app.Window.CompositionUpdate("nihao", 5, 0);
        app.Await(family.Shell.SendCommand("rename_session", new() { ["session_id"] = "lead", ["title"] = "Working" }));
        app.RunUntil(() => family.Shell.GroupThreads("Working").Any());
        Assert.AreSame(grid, Grid(), "Index changes must not end composition.");
        Assert.IsTrue(app.Window.TextInput.IsActive);
        string word = OperatingSystem.IsWindows() ? "notes" : "你好";
        app.Window.Type(word);
        app.Window.CompositionEnd();
        app.Type("1234567890 > received.txt");
        app.Press(Key.Enter);
        string result = Path.Combine(family.Root, "received.txt");
        app.RunUntil(() => File.Exists(result) && File.ReadAllText(result).Trim() == word + "1234567890");
        Assert.AreSame(grid, Grid());
    }

    [TestMethod]
    public void PanelsRevealTheActiveTabWhenAToolIsOpenedAndRefreshed()
    {
        using var family = Family();
        var app = family.App;
        foreach (int width in new[] { 390, 320 })
        {
            app.Window.Resize(new Size(width, 844), 1);
            foreach (var panel in new[] { "pull_requests", "diff", "agents" })
            {
                family.Shell.OpenTool(panel);
                void CheckTab()
                {
                    app.RunUntilIdle();
                    var tab = app.FindByTestId("compact-panel-" + panel).BoundsInWindow;
                    Assert.IsTrue(tab.Width > 0 && tab.X >= 15 && tab.Right <= width - 15, $"{panel}: {tab} in {width}");
                }
                CheckTab();
                family.Shell.PullRequestVersion++;
                CheckTab();
            }
        }
    }

    [TestMethod]
    public void NestedAgentEdgeSwipeAndBackButtonRestoreTheLeadsReadingPosition()
    {
        using var family = Family();
        var app = family.App;
        var lead = Timeline(app)!;
        lead.ScrollToIndex(23, ScrollAlignment.Start);
        app.RunUntilIdle();
        string first = lead[lead.FirstVisibleIndex].Entry.Key;
        Click(app, "activity-agents");
        Click(app, "agent-row-child");
        WaitForThread(app, "child");
        app.Expect("activity-agents-sheet").IsAbsent();
        family.Shell.OpenTool("agents");
        Click(app, "agent-row-grandchild");
        WaitForThread(app, "grandchild");
        Swipe(app, x: 62);
        Swipe(app, distance: 45);
        Swipe(app, vertical: 136);
        app.ExpectText("Thread • grandchild").IsVisible();
        Assert.IsTrue(app.FindByTestId("compact-back").BoundsInWindow.Right <= app.FindByTestId("header-thread-title").BoundsInWindow.X);
        Click(app, "compact-back");
        WaitForThread(app, "child");
        Swipe(app);
        WaitForThread(app, "lead");
        var restored = Timeline(app)!;
        Assert.AreEqual(first, restored[restored.FirstVisibleIndex].Entry.Key);
        app.Expect("scroll-to-end").IsVisible();
        Click(app, "compact-back");
        app.RunUntil(() => family.Shell.Page == "threads");
    }

    [TestMethod]
    public void SystemBackClosesTheTopOverlayThenThePanelAndThread()
    {
        using var family = Family();
        var app = family.App;
        void Back()
        {
            Assert.IsTrue(family.Shell.Back());
            app.RunUntilIdle();
        }
        Click(app, "activity-agents");
        app.Expect("activity-agents-sheet").IsVisible();
        Back();
        app.Expect("activity-agents-sheet").IsAbsent();
        WaitForThread(app, "lead");
        Click(app, "composer-model");
        app.Expect("model-picker").IsVisible();
        Back();
        app.Expect("model-picker").IsAbsent();
        WaitForThread(app, "lead");
        family.Shell.OpenTool("agents");
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "agents-panel") != null);
        Back();
        WaitForThread(app, "lead");
        family.Shell.Page = "settings";
        Click(app, "settings-nav-general");
        Back();
        app.Expect("settings-nav-general").IsVisible();
        Swipe(app);
        WaitForThread(app, "lead");
        Back();
        Assert.AreEqual("threads", family.Shell.Page);
        Assert.IsFalse(family.Shell.Back());
    }

    [TestMethod]
    public void ADirectChildLinkGoesToItsLeadAndAnUnrelatedThreadReturnsToTheSidebar()
    {
        using var family = Family();
        var app = family.App;
        family.Shell.RequestThread("other", null);
        WaitForThread(app, "other");
        family.Shell.RequestThread("child", null);
        WaitForThread(app, "child");
        Swipe(app);
        WaitForThread(app, "lead");
        family.Shell.RequestThread("other", null);
        WaitForThread(app, "other");
        Swipe(app);
        app.RunUntil(() => family.Shell.Page == "threads");
    }
}
#endif
