using System.Text.Json;
using System.Text.Json.Nodes;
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
        using var ui = new Sidebar();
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
        using var ui = new Sidebar();
        ui.Ready();
        ui.Open("b", "South");
        ui.Action("b", "Archive thread");
        ui.Wait(() => !ui.Has("thread-b") && ui.Text("Thread archived"));
        ui.Undo();
        ui.Wait(() => ui.Has("thread-b") && ui.Title("South"));
        ui.Action("draft", "Delete");
        ui.Wait(() => !ui.Has("thread-draft") && ui.Text("Draft deleted"));
        ui.Undo();
        ui.Wait(() => ui.Has("thread-draft"));
        ui.Stop();
        Assert.AreEqual("到着時刻", ProfileReadback.Session(ui.Profile, "draft")?["draft_text"]?.ToString());
        Assert.IsNull(ProfileReadback.Session(ui.Profile, "b")?["archived_at"]);
    }

    [TestMethod]
    public void UndoTypingDoesNotConsumeThePendingUnpin()
    {
        using var ui = new Sidebar();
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
        using var ui = new Sidebar();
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
        using var ui = new Sidebar();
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
        using var ui = new Sidebar(new Size(390, 844));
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
        using var ui = new Sidebar(new Size(390, 844));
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

    private sealed class Sidebar : IDisposable
    {
        private readonly string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        private readonly Workspace shell;
        private bool stopped;
        private static readonly TimeSpan Limit = TimeSpan.FromSeconds(25);
        internal DirectoryInfo Profile { get; } = Directory.CreateTempSubdirectory("tcode-thread-undo-");
        internal UITest App { get; }

        internal Sidebar(Size? size = null)
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", Profile.FullName);
            string notes = Profile.CreateSubdirectory("notes").FullName;
            string other = Profile.CreateSubdirectory("other").FullName;
            long now = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
            JsonObject Thread(string id, string title, string? rank, bool hidden = false) => new()
            {
                ["id"] = id, ["title"] = title, ["cwd"] = hidden ? other : notes, ["project_id"] = hidden ? "other" : "notes",
                ["provider"] = "codex", ["created_at"] = now, ["updated_at"] = now,
                ["pinned_at"] = rank == null ? null : now, ["pin_order"] = rank,
                ["draft_text"] = id == "draft" ? "到着時刻" : null
            };
            File.WriteAllText(Path.Combine(Profile.FullName, "mobile.json"), """{"language":"en","sidebar_layout":"grouped"}""");
            File.WriteAllText(Path.Combine(Profile.FullName, "settings.json"),
                """{"skip_delete_confirmation":true,"collapsed_projects":["other"]}""");
            File.WriteAllText(Path.Combine(Profile.FullName, "sessions.json"), JsonSerializer.Serialize(new
            {
                projects = new[] { new { id = "notes", name = "Notes", root = notes, created_at = now },
                    new { id = "other", name = "Other", root = other, created_at = now } },
                sessions = new[] { Thread("b", "South", "n"), Thread("a", "North", "h"),
                    Thread("draft", "Draft", null), Thread("hidden", "Closed project", "b", true) }
            }));
            App = UITest.Mount(() => new Workspace("", () => { }), size ?? new Size(1200, 1000));
            shell = App.Find<Workspace>();
        }

        internal void Ready() => Wait(() => shell.Online && Ordered() && Has("thread-draft"));

        internal bool Has(string id) => App.TryFind(n => n.TestIdentifier == id && n.BoundsInWindow.Width > 0) != null;
        internal bool Title(string label) => App.TryFind(n => n is TextNode text && text.TestIdentifier == "header-thread-title" && text.Content == label) != null;
        internal bool Text(string label) => App.FindAll<TextNode>().Any(t => t.Content == label);
        internal bool TextStarts(string label) => App.FindAll<TextNode>().Any(t => t.Content.StartsWith(label, StringComparison.Ordinal));
        internal bool Ordered() => Has("thread-pin-a") && Has("thread-pin-b") &&
            App.FindByTestId("thread-a").BoundsInWindow.Y < App.FindByTestId("thread-b").BoundsInWindow.Y;
        internal void Wait(Func<bool> ready)
        {
            App.RunUntil(() => ready() || shell.Error.Length > 0, Limit);
            Assert.IsEmpty(shell.Error, shell.Error);
        }
        private void Press(Node node, PointerButton button = PointerButton.Primary)
        {
            var box = node.BoundsInWindow;
            var point = new Point(box.X + box.Width / 2, box.Y + box.Height / 2);
            App.Window.Move(point);
            App.Window.Down(point, button);
            App.Window.Up(point, button);
            App.RunUntilIdle();
        }
        internal void Open(string id, string title)
        {
            Press(App.FindByTestId("thread-" + id));
            Wait(() => Title(title));
        }
        internal void Action(string id, string label)
        {
            Press(App.FindByTestId("thread-" + id), PointerButton.Secondary);
            Wait(() => Text(label));
            Press(App.FindByText(label));
        }
        internal void Undo()
        {
            Press(App.FindByText("Undo"));
            Wait(() => !Text("Undo"));
        }
        internal void Stop()
        {
            if (stopped) return;
            stopped = true;
            App.Await(shell.ShutDownForQuit(), Limit);
        }
        public void Dispose()
        {
            try { Stop(); }
            finally
            {
                App.Dispose();
                Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
                ProfileReadback.RemoveCheckout(Profile);
            }
        }
    }
}
