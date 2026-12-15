using Fuju;
using Fuju.Accessibility;
using Fuju.Input;
using Fuju.Platform;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class PaneDropTests
{
    [TestMethod]
    [DataRow(.50f, .50f)]
    [DataRow(.06f, .50f)]
    [DataRow(.94f, .50f)]
    [DataRow(.50f, .06f)]
    [DataRow(.50f, .94f)]
    public void DroppingFromTheSidebarPreviewsThenReplacesOrSplitsOnlyAtTheChosenEdge(float x, float y)
    {
        using var ui = new ThreadSidebar();
        ui.Ready();
        ui.Open("a", "North");
        var app = ui.App;
        Rect Pane(int n) => app.FindByTestId("pane-content-" + n).BoundsInWindow;
        var original = Pane(0);
        var center = x == .5f && y == .5f;
        var landing = DragTo(app, app.FindByTestId("thread-b"), original, x, y, DragEffects.Move);
        ui.Wait(() => ui.Title("South") && (center || ui.Has("pane-content-1")));
        app.RunUntilIdle();
        Assert.IsFalse(ui.Has("pane-landing"));
        Assert.AreEqual(!center, ui.Title("North"));
        Assert.AreEqual(!center, ui.Has("pane-content-1"));
        var placed = Pane(center ? 0 : 1);
        Assert.AreEqual(placed.X, landing.X, 10);
        Assert.AreEqual(placed.Y, landing.Y, 10);
        Assert.AreEqual(placed.Height, landing.Height, 14);
        Assert.AreEqual(placed.Width, landing.Width, 14);
        Assert.IsTrue(ui.Ordered());
        ui.Stop();
        Assert.AreEqual("h", ProfileReadback.Session(ui.Profile, "a")?["pin_order"]?.ToString());
        Assert.AreEqual("n", ProfileReadback.Session(ui.Profile, "b")?["pin_order"]?.ToString());
    }

    [TestMethod]
    public void AThreadListedInTheLayoutCannotBeDuplicatedAndANarrowColumnCannotBeSplitAgain()
    {
        using var ui = new ThreadSidebar(new Size(906, 800));
        ui.Ready();
        ui.Open("a", "North");
        var app = ui.App;
        var target = app.FindByTestId("pane-content-0").BoundsInWindow;
        DragTo(app, app.FindByTestId("thread-a"), target, .5f, .5f, DragEffects.None);
        DragTo(app, app.FindByTestId("thread-b"), target, .96f, .5f, DragEffects.None);
        Assert.IsTrue(ui.Title("North"));
        Assert.IsFalse(ui.Has("pane-content-1"));
    }

    [TestMethod]
    public void RenamingAThreadWhileThePaneMenuIsOpenKeepsZoomAttachedToTheSamePane()
    {
        using var ui = new ThreadSidebar();
        ui.Ready();
        ui.Open("a", "North");
        var app = ui.App;
        Rect Target() => app.FindByTestId("pane-content-0").BoundsInWindow;
        DragTo(app, app.FindByTestId("thread-b"), Target(), .5f, .95f, DragEffects.Move);
        ui.Wait(() => ui.Title("South") && ui.Title("North"));
        Assert.IsFalse(app.FindAllAccessible(SemanticRole.Button).Any(b => string.IsNullOrWhiteSpace(b.Name)));
        app.Click(app.FindByTestId("pane-menu-0"));
        var change = ui.Shell.SendCommand("rename_session", new() { ["session_id"] = "a", ["title"] = "North lake" });
        app.Await(change, TimeSpan.FromSeconds(15));
        ui.Wait(() => ui.Title("North lake"));
        app.Click(app.FindByRole(SemanticRole.MenuItem, "Zoom pane"));
        ui.Wait(() => !ui.Has("pane-content-1") && ui.Title("North lake"));
        app.FindByTestId("pane-menu-0").Focus();
        var visited = new HashSet<Node>();
        while (app.FocusedNode?.TestIdentifier is not ("conversation-timeline" or "message-input"))
        {
            app.Press(Key.Tab);
            app.RunUntilIdle();
            var target = app.FocusedNode;
            Assert.IsNotNull(target);
            Assert.IsTrue(visited.Add(target));
            Assert.IsTrue(target.BoundsInWindow.Width > 0 && target.BoundsInWindow.Height > 0);
        }
        DragTo(app, app.FindByTestId("thread-draft"), Target(), .5f, .5f, DragEffects.None);
        Assert.IsTrue(ui.Title("North lake"));
        app.Click(app.FindByTestId("pane-menu-0"));
        app.Click(app.FindByRole(SemanticRole.MenuItem, "Restore panes"));
        ui.Wait(() => ui.Title("North lake") && ui.Title("South"));
    }

    internal static Rect DragTo(UITest app, Node source, Rect target, float x, float y, DragEffects expected)
    {
        var window = app.Window;
        var row = source.BoundsInWindow;
        var start = new Point(row.X + row.Width / 2, row.Y + row.Height / 2);
        window.Move(start);
        window.Down(start);
        app.RunUntilIdle();
        window.Move(new Point(start.X + window.DragThreshold + 1, start.Y));
        app.RunUntilIdle();
        var drag = window.ActiveDrag;
        Assert.IsNotNull(drag);
        var effect = DragEffects.None;
        try
        {
            var end = new Point(target.X + x * target.Width, target.Y + y * target.Height);
            window.DragEnter(new TestDragData(drag), end, drag.AllowedEffects);
            app.RunUntilIdle();
            Assert.AreEqual(expected, window.DragOver(end, drag.AllowedEffects));
            app.RunUntilIdle();
            var preview = app.TryFind(n => n.TestIdentifier == "pane-landing");
            Assert.AreEqual(expected == DragEffects.Move, preview != null);
            var bounds = preview?.BoundsInWindow ?? default;
            effect = window.DropAt(end, drag.AllowedEffects);
            Assert.AreEqual(expected, effect);
            return bounds;
        }
        finally
        {
            if (window.ActiveDrag == drag) window.EndDrag(effect);
            app.RunUntilIdle();
        }
    }
}
