using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ConversationViewportTests
{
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
