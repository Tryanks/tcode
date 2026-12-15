#if TCODE_VISUAL_PHONE
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;
using Fuju.Platform;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class CompactAgentNavigationTests
{
    private static TimelineFixture Family()
    {
        static string Note(int i) => $$$"""{"type":"item_completed","id":"n-{{{i}}}","content":{"kind":"assistant_message","text":"Notes {{{i}}}: Where the project stands and what remains to be done."}}""";
        var family = new TimelineFixture((root, _) =>
        {
            var path = Path.Combine(Path.GetDirectoryName(root)!, "sessions.json");
            var page = JsonNode.Parse(File.ReadAllText(path))!;
            var rows = page["sessions"]!.AsArray();
            rows[1]!["parent_session_id"] = "lead";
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
            node.Content == "Thread • " + id) && Timeline(app) is { Count: > 0 });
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
