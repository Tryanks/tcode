using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ConversationViewportTests
{
    [TestMethod]
    public void LongUserMessageCanExpandAndFoldWithoutChangingItsText()
    {
        var body = string.Join("\n\n", Enumerable.Repeat("Check the arrival time.", 18));
        var message = new JsonObject
        {
            ["type"] = "item_completed", ["id"] = "one",
            ["content"] = new JsonObject { ["kind"] = "user_message", ["text"] = body }
        };
        using var fixture = new TimelineFixture(("thread", [message.ToJsonString()]));
        var app = fixture.App;
        app.Click("expand-user-0/one");
        app.Click("collapse-user-0/one");
        Assert.IsNotNull(app.TryFind(n => n.TestIdentifier == "expand-user-0/one"));
    }

    [TestMethod]
    public void ScrollingScreenshotReturnsToTheSameLineAndStopsOnAnotherThread()
    {
        var messages = Enumerable.Range(0, 72).Select(i => new JsonObject
        {
            ["type"] = "item_completed", ["id"] = "ticket-" + i,
            ["content"] = new JsonObject { ["kind"] = "assistant_message",
                ["text"] = $"Station {i}\n\n" + string.Join(' ', Enumerable.Repeat("Train timetable.", 2 + i % 8 * 4)) }
        }.ToJsonString()).ToArray();
        using var fixture = new TimelineFixture(("schedule", messages), ("other", messages[..2]));
        var app = fixture.App;
        var shell = fixture.Shell;
        app.RunUntil(() => shell.VisibleTranscript() is { List.Count: 72 });
        var region = shell.VisibleTranscript()!.Value;
        var list = region.List;
        var height = region.Bottom - region.Top;
        int Seek(Workspace.TranscriptCapture capture, int top)
        {
            int reached = 0;
            var progress = Workspace.TranscriptCapture.Progress.Moving;
            app.RunUntil(() => (progress = capture.Seek(top, out reached)) != Workspace.TranscriptCapture.Progress.Moving);
            Assert.AreEqual(Workspace.TranscriptCapture.Progress.Ready, progress);
            return reached;
        }
        using (var tail = new Workspace.TranscriptCapture(region))
        {
            Assert.AreEqual(-height * 2, Seek(tail, -height * 2));
            app.RunUntilIdle();
            Assert.IsNull(app.TryFind(n => n.TestIdentifier == "scroll-to-end"));
        }
        app.RunUntilIdle();
        Assert.AreEqual(list.MaxScrollOffset.Y, list.ScrollOffset.Y, 1);

        list.ScrollToIndex(27);
        app.RunUntilIdle();
        list.ScrollBy(0, 17);
        app.RunUntilIdle();
        int first = list.FirstVisibleIndex;
        var key = "chat-message/" + list[first].Entry.Key;
        float y = app.FindByTestId(key).BoundsInWindow.Y;
        using (var middle = new Workspace.TranscriptCapture(region))
        {
            Assert.AreEqual(height / 4, Seek(middle, height / 4));
            Assert.AreEqual(-height * 2, Seek(middle, -height * 2));
            Assert.AreEqual(0, Seek(middle, 0));
            Assert.AreEqual(y, app.FindByTestId(key).BoundsInWindow.Y, 1);
            Assert.IsGreaterThan(-100000, Seek(middle, -100000));
            Assert.AreEqual(0, list.FirstVisibleIndex);
        }
        app.RunUntilIdle();
        Assert.AreEqual(first, list.FirstVisibleIndex);
        Assert.AreEqual(y, app.FindByTestId(key).BoundsInWindow.Y, 1);
        using var interrupted = new Workspace.TranscriptCapture(region);
        Assert.AreEqual(-height, Seek(interrupted, -height));
        shell.RequestThread("other", null);
        app.RunUntil(() => app.FindAll<ListNode>().Any(n => n.TestIdentifier == "conversation-timeline" && n.Count == 2));
        Assert.AreEqual(Workspace.TranscriptCapture.Progress.Invalid, interrupted.Seek(0, out _));
    }

    [TestMethod]
    public void ConversationOffersRewindOnItsCheckpointAndForkOnTheAnswer()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-chat-actions-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            var project = directory.CreateSubdirectory("notes");
            File.WriteAllText(Path.Combine(directory.FullName, "sessions.json"), new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject { ["id"] = "notes", ["name"] = "Notes", ["root"] = project.FullName, ["created_at"] = 100 }),
                ["sessions"] = new JsonArray(new JsonObject { ["id"] = "original", ["title"] = "Turn actions", ["provider"] = "codex",
                    ["handoff_due"] = true, ["cwd"] = project.FullName, ["project_id"] = "notes", ["created_at"] = 100, ["updated_at"] = 101 })
            }.ToJsonString());
            string[] events = [
                """{"type":"item_completed","id":"one","content":{"kind":"user_message","text":"First question"}}""",
                """{"type":"turn_started","turn_id":"one"}""",
                """{"type":"turn_completed","turn_id":"one","status":"completed"}""",
                """{"type":"item_completed","id":"two","content":{"kind":"user_message","text":"Second question"}}""",
                """{"type":"turn_started","turn_id":"two"}""",
                """{"type":"turn_checkpoint","turn_id":"two","checkpoint_id":"checkpoint-two"}""",
                """{"type":"item_completed","id":"answer","content":{"kind":"assistant_message","text":"Second answer"}}""",
                """{"type":"turn_completed","turn_id":"two","status":"completed"}"""
            ];
            File.WriteAllLines(Path.Combine(directory.FullName,"original.jsonl"), events.Select((e,i) =>
                new JsonObject { ["ts"] = 101000 + i * 1000, ["event"] = JsonNode.Parse(e) }.ToJsonString()));
            using var app = UITest.Mount(() => new Workspace("", () => {}), new Size(1200, 800));
            var ws = app.Find<Workspace>();
            try
            {
                ws.RequestThread("original", null);
                app.RunUntil(() => app.FindAll<ListNode>().Any(n => n.TestIdentifier == "conversation-timeline" && n.Count >= 4), TimeSpan.FromSeconds(30));
                var first = app.Within("chat-message/0/one");
                Assert.IsNotNull(first.FindByLabel("Copy message"));
                Assert.AreEqual(1, first.FindAllByRole(Fuju.Accessibility.SemanticRole.Button).Count);
                var second = app.Within("chat-message/3/two");
                app.Click(second.FindByLabel("Rewind to here…"));
                var mode = app.FindByText("Conversation only");
                var ack = app.Await(ws.SendCommand("patch_settings", new() { ["patch"] = new JsonObject
                    { ["type"] = "skip_delete_confirmation", ["content"] = true } }));
                Assert.AreEqual("unit", ack?["type"]?.ToString());
                app.RunUntilIdle();
                Assert.IsTrue(mode.IsMounted, "An unrelated settings update must leave the rewind menu open.");
                app.Click(mode);
                app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == "Rewind to before this message?"), TimeSpan.FromSeconds(10));
                app.Press(Key.Escape);
                app.RightClick("chat-message/6/answer");
                app.Click(app.FindByText("Fork from here"));
                app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == "Fork from here?"), TimeSpan.FromSeconds(10));
                app.Press(Key.Escape);
            }
            finally { app.Await(ws.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(recursive: true);
        }
    }

    [TestMethod]
    public void ResizingAndSplittingKeepsTheTailOrTheReadersPlace()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-chat-viewport-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            string project = directory.CreateSubdirectory("notes").FullName;
            File.WriteAllText(Path.Combine(directory.FullName, "sessions.json"), new JsonObject
            {
                ["projects"] = new JsonArray(new JsonObject { ["id"] = "notes", ["name"] = "Notes", ["root"] = project, ["created_at"] = 100 }),
                ["sessions"] = new JsonArray(new JsonObject { ["id"] = "original", ["title"] = "Reading position",
                    ["provider"] = "codex", ["cwd"] = project, ["project_id"] = "notes", ["created_at"] = 100, ["updated_at"] = 101 })
            }.ToJsonString());
            File.WriteAllLines(Path.Combine(directory.FullName, "original.jsonl"), Enumerable.Range(0, 48).Select(i =>
                new JsonObject { ["ts"] = 101000 + i * 1000, ["event"] = new JsonObject { ["type"] = "item_completed",
                    ["id"] = "line-" + i, ["content"] = new JsonObject { ["kind"] = "assistant_message", ["text"] = "Notebook entry " + i } } }.ToJsonString()));
            using var app = UITest.Mount(() => new Workspace("", () => {}), new Size(1200, 800));
            var ws = app.Find<Workspace>();
            try
            {
                ws.RequestThread("original", null);
                ListNode? History() => app.FindAll<ListNode>().FirstOrDefault(l => l.TestIdentifier == "conversation-timeline" && l.Count >= 48);
                bool AtEnd(ListNode list) => list.MaxScrollOffset.Y - list.ScrollOffset.Y <= 1;
                app.RunUntil(() => History() is { } list && list.ViewportSize.Height > 0, TimeSpan.FromSeconds(30));
                app.RunUntil(() => app.TryFind(node => node.TestIdentifier == "composer-permissions") != null);
                var meterBounds = app.FindByTestId("composer-context-meter").BoundsInWindow;
                app.Window.Click(new Point(meterBounds.X + meterBounds.Width / 2, meterBounds.Y + meterBounds.Height / 2));
                app.ExpectText("Waiting for context observation").IsVisible();
                app.ExpectText("Codex automatically compacts its context when needed.").IsVisible();
                var meter = app.FindByTestId("composer-context-meter").BoundsInWindow;
                var pane = app.FindByTestId("context-usage").BoundsInWindow;
                Assert.AreEqual(266, pane.Width, 1);
                Assert.IsTrue(pane.Bottom <= meter.Y);
                app.Press(Key.Escape);
                app.Expect("context-usage").IsAbsent();
                app.Click("composer-permissions");
                app.ExpectText("★ Recommended").IsVisible();
                app.ExpectText("Applies from the next turn").IsVisible();
                app.ExpectText("No sandbox and no prompts.").IsVisible();
                var trigger = app.FindByTestId("composer-permissions").BoundsInWindow;
                var menu = app.FindByTestId("permission-options").BoundsInWindow;
                Assert.AreEqual(290f, menu.Width, 1);
                Assert.IsTrue(menu.Bottom <= trigger.Y, "Permission descriptions should open above the active composer.");
                app.Press(Key.Escape);
                app.Expect("permission-options").IsAbsent();
                app.Click("composer-model");
                app.RunUntil(() =>
                {
                    var marks = app.FindAll<ImageNode>().Where(n => n.TestIdentifier?.StartsWith("model-source-") == true).ToArray();
                    return marks.Length >= 3 && marks.All(n => n.LoadState == ImageLoadState.Loaded);
                }, TimeSpan.FromSeconds(15));
                app.Press(Key.Escape);
                var history = History()!;
                Assert.IsTrue(AtEnd(history), "Opening the journal should show its tail.");
                bool CanJump() => app.TryFind(node => node.TestIdentifier == "scroll-to-end") != null;
                float viewport = history.ViewportSize.Height;
                history.ScrollTo(0, history.MaxScrollOffset.Y - viewport / 2);
                app.RunUntilIdle();
                Assert.IsFalse(CanJump(), "The original button stays hidden within a viewport of the end.");
                history.ScrollTo(0, 0);
                app.RunUntil(CanJump);
                Assert.AreEqual(viewport, history.ViewportSize.Height, 1, "The floating button must not resize the timeline.");
                app.Click("scroll-to-end");
                app.RunUntil(() => AtEnd(history) && !CanJump());
                app.Size = new Size(1200, 560);
                Assert.IsTrue(AtEnd(History()!), "Shrinking a pane should preserve its pinned tail.");
                history.ScrollToIndex(12, ScrollAlignment.Start);
                app.RunUntilIdle();
                int first = history.FirstVisibleIndex;
                app.Size = new Size(1200, 720);
                Assert.AreEqual(first, History()!.FirstVisibleIndex, "A reader inspecting older entries should stay there.");
                app.Click("message-input");
                app.Press('d', KeyModifiers.Control | KeyModifiers.Shift);
                app.RunUntil(() => History() is { } current && current != history, TimeSpan.FromSeconds(10));
                var after = History()!;
                Assert.IsFalse(AtEnd(after));
                Assert.AreEqual(first, after.FirstVisibleIndex, "A split remount should retain the visible entry.");
            }
            finally { app.Await(ws.ShutDownForQuit()); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(recursive: true);
        }
    }
}
