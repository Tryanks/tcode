using Fuju;
using Fuju.Input;
using Fuju.Platform;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class ThreadUndoTests
{
    [TestMethod]
    public void UndoRestoresTheOriginalPinOrderAfterUnpinAndSettlement()
    {
        using var ui = new ThreadSidebar();
        ui.Ready();
        ui.Action("a", "Unpin thread");
        ui.Wait(() => ui.Text("Thread unpinned"));
        ui.Action("b", "Unpin thread");
        ui.Wait(() => ui.Text("2 threads unpinned"));
        ui.Undo();
        ui.Wait(ui.Ordered);
        ui.Action("a", "Settle thread");
        ui.Wait(() => ui.TextStarts("Thread settled."));
        ui.Undo();
        ui.Wait(ui.Ordered);
        ui.Stop();
        Assert.AreEqual("h", ProfileReadback.Session(ui.Profile, "a")?["pin_order"]?.ToString());
        Assert.AreEqual("n", ProfileReadback.Session(ui.Profile, "b")?["pin_order"]?.ToString());
    }

    [TestMethod]
    public void UndoReopensAnArchivedThreadAndRecoversTheTextOfADeletedDraft()
    {
        using var ui = new ThreadSidebar();
        ui.Ready();
        ui.Open("a", "North");
        var app = ui.App;
        PaneDropTests.DragTo(app, app.FindByTestId("thread-b"), app.FindByTestId("pane-content-0").BoundsInWindow,
            .96f, .5f, DragEffects.Move);
        ui.Wait(() => ui.Title("South") && ui.Title("North") && ui.Has("pane-content-1"));
        ui.Action("a", "Archive thread");
        ui.Wait(() => !ui.Has("thread-a") && ui.Text("Thread archived"));
        var right = app.FindByTestId("pane-content-1").BoundsInWindow;
        app.Window.Click(new Point(right.X + right.Width / 2, right.Y + right.Height / 2));
        ui.Undo();
        ui.Wait(() => ui.Has("thread-a") && ui.Title("North"));
        var titles = app.FindAll<TextNode>().Where(n => n.TestIdentifier == "header-thread-title" && n.IsVisible)
            .OrderBy(n => n.BoundsInWindow.X).Select(n => n.Content).ToArray();
        CollectionAssert.AreEqual(new[] { "North", "South" }, titles);
        ui.Action("draft", "Delete");
        ui.Wait(() => !ui.Has("thread-draft") && ui.Text("Draft deleted"));
        ui.Undo();
        ui.Wait(() => ui.Has("thread-draft"));
        ui.Stop();
        Assert.AreEqual("到着時刻", ProfileReadback.Session(ui.Profile, "draft")?["draft_text"]?.ToString());
        Assert.IsNull(ProfileReadback.Session(ui.Profile, "a")?["archived_at"]);
    }

    [TestMethod]
    public void UndoTypingDoesNotConsumeThePendingUnpin()
    {
        using var ui = new ThreadSidebar();
        ui.Ready();
        ui.Open("a", "North");
        ui.Action("b", "Unpin thread");
        ui.Wait(() => ui.Text("Thread unpinned") && !ui.Has("thread-pin-b") && ui.Has("message-input"));
        ui.App.Click("message-input");
        ui.App.Type("Evening");
        var editor = (TextEditorNode)ui.App.FindByTestId("message-input");
        Assert.AreEqual("Evening", editor.Text);
        ui.App.Press('z', KeyModifiers.Control);
        Assert.AreEqual("", editor.Text);
        Assert.IsTrue(ui.Text("Thread unpinned"));
        ui.App.FindByLabel("Settings").Focus();
        ui.App.Press('z', KeyModifiers.Control);
        ui.Wait(ui.Ordered);
        Assert.IsFalse(ui.Text("Thread unpinned"));
    }

    [TestMethod]
    public void RePinningOneThreadKeepsOnlyTheOtherChangeInUndo()
    {
        using var ui = new ThreadSidebar();
        ui.Ready();
        ui.Action("a", "Unpin thread");
        ui.Wait(() => ui.Text("Thread unpinned") && !ui.Has("thread-pin-a"));
        ui.Action("b", "Unpin thread");
        ui.Wait(() => ui.Text("2 threads unpinned") && !ui.Has("thread-pin-b"));
        ui.Action("a", "Pin thread");
        ui.Wait(() => ui.Has("thread-pin-a") && ui.Text("Thread unpinned"));
        ui.Undo();
        ui.Wait(() => ui.Has("thread-pin-b"));
        ui.Stop();
        Assert.AreEqual("n", ProfileReadback.Session(ui.Profile, "b")?["pin_order"]?.ToString());
    }

    [TestMethod]
    public void FlicksMustTravelFarEnoughAndStillBeMovingTowardTheAction()
    {
        Assert.IsFalse(Workspace.CommitsSwipe(31, 900, 390));
        Assert.IsTrue(Workspace.CommitsSwipe(46, 750, 390));
        Assert.IsFalse(Workspace.CommitsSwipe(46, 500, 390));
        Assert.IsTrue(Workspace.CommitsSwipe(130, 0, 390));
        Assert.IsFalse(Workspace.CommitsSwipe(160, -125, 390));
    }

    [TestMethod]
    public void ShortcutsSkipFoldedProjectsAndCycleInTheVisibleOrder()
    {
        using var ui = new ThreadSidebar();
        ui.Ready();
        ui.Open("a", "North");
        Assert.IsFalse(ui.Has("thread-hidden"));
        ui.App.Press('2', KeyModifiers.Control);
        ui.Wait(() => ui.Title("South"));
        ui.App.Press(Key.Tab, KeyModifiers.Control | KeyModifiers.Shift);
        ui.Wait(() => ui.Title("North"));
        ui.App.Press(Key.Tab, KeyModifiers.Control);
        ui.Wait(() => ui.Title("South"));
    }

#if TCODE_VISUAL_PHONE
    [TestMethod]
    public void CompactSwipeShowsTheActionInTheRevealedAreaAndCancels()
    {
        using var ui = new ThreadSidebar(new Size(390, 844));
        ui.Ready();
        var row = ui.App.FindByTestId("thread-a");
        var box = row.BoundsInWindow;
        var press = new PointerEvent(PointerEventKind.Down, new Point(300, box.Y + box.Height / 2), PointerButton.Primary)
            { PointerId = 7, PointerType = PointerType.Touch };
        ui.App.Window.Pointer(press);
        ui.App.Window.Pointer(new PointerEvent(PointerEventKind.Move, new Point(120, press.Position.Y), PointerButton.None)
            { PointerId = 7, PointerType = PointerType.Touch });
        ui.App.RunUntilIdle();
        var label = ui.App.FindByText("Settle").BoundsInWindow;
        Assert.IsTrue(label.X > row.BoundsInWindow.Right && label.Right <= box.Right,
            $"Settle spans {label.X} to {label.Right}, row ends at {row.BoundsInWindow.Right} in a {box.Width} px window");
        Assert.AreEqual(box.Y + box.Height / 2, label.Y + label.Height / 2, 19);
        ui.App.Window.Pointer(press with { Kind = PointerEventKind.Cancel });
        ui.App.RunUntilIdle();
        Assert.AreEqual(box, row.BoundsInWindow);
        Assert.IsTrue(ui.Ordered());
        Assert.IsFalse(ui.Text("Settle") || ui.Text("Undo"));
    }

    [TestMethod]
    public void CompactSwipeHonorsTheThresholdAndReopensSettledThreads()
    {
        using var ui = new ThreadSidebar(new Size(390, 844));
        ui.Ready();
        ui.App.Swipe("thread-a", -24, 0);
        ui.App.Swipe("thread-draft", -162, 0);
        Assert.IsTrue(ui.Ordered() && ui.Has("thread-draft"));
        Assert.IsFalse(ui.Text("Undo"));
        ui.App.Swipe("thread-a", -162, 0);
        ui.Wait(() => ui.Text("Settled") && ui.TextStarts("Thread settled."));
        ui.Undo();
        ui.Wait(ui.Ordered);
        ui.App.Swipe("thread-b", -162, 0);
        ui.Wait(() => ui.Text("Settled") && ui.TextStarts("Thread settled."));
        if (!ui.Has("thread-b"))
        {
            ui.App.Tap(ui.App.FindByText("Settled"));
            ui.Wait(() => ui.Has("thread-b"));
        }
        ui.App.Swipe("thread-b", -162, 0);
        ui.Wait(() => !ui.Text("Settled") && !ui.Text("Undo") && ui.Has("thread-b"));
        ui.Stop();
        Assert.IsNull(ProfileReadback.Session(ui.Profile, "b")?["settled_at"]);
        Assert.AreEqual("到着時刻", ProfileReadback.Session(ui.Profile, "draft")?["draft_text"]?.ToString());
    }
#endif
}
