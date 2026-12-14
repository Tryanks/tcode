using System.Text.Json.Nodes;
using Fuju;

namespace Tcode.Tests;

[TestClass]
public sealed class SideQuestionTests
{
    [TestMethod]
    public void QuestionsStayInTheirComposerWhenResponsesArriveOutOfOrder()
    {
        string[] events =
        [
            """{"type":"turn_started","turn_id":"one"}""",
            """{"type":"item_completed","id":"answer","content":{"kind":"assistant_message","text":"Existing work"}}""",
            """{"type":"turn_completed","turn_id":"one","status":"completed"}"""
        ];
        using var fixture = new TimelineFixture((root, settings) =>
        {
            string binary = Path.Combine(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : ""));
            Assert.IsTrue(File.Exists(binary), binary);
            settings["providers"] = new JsonObject
            {
                ["codex"] = new JsonObject
                {
                    ["binary_path"] = binary,
                    ["home_path"] = Directory.CreateDirectory(Path.Combine(root, "home")).FullName
                }
            };
        }, ("thread", events), ("other", events));
        var app = fixture.App;
        int Count(string id) => app.FindAll<Node>().Count(n => n.TestIdentifier == id);
        void WaitFor(string id, int count) => app.RunUntil(() => Count(id) == count, TimeSpan.FromSeconds(20));
        void Type(string value)
        {
            app.Click("message-input");
            app.Type(value);
            app.Press(Key.Enter);
        }

        app.Click("message-input");
        app.Type("/btw");
        WaitFor("composer-choice-0", 1);
        app.Press(Key.Enter);
        var editor = (TextEditorNode)app.FindByTestId("message-input");
        Assert.AreEqual("/btw ", editor.Text);
        app.Press(Key.Enter);
        app.RunUntil(() => fixture.Shell.Error.Contains("/btw"));
        Assert.AreEqual(0, Count("btw-card"));
        Type("first");
        app.RunUntil(() => File.Exists(Path.Combine(fixture.Root, "question.pending")), TimeSpan.FromSeconds(20));
        WaitFor("btw-status", 1);
        Assert.IsEmpty(editor.Text);
        Type("/btw second");
        WaitFor("btw-answer", 2);
        Assert.AreEqual(2, Count("btw-copy"));
        fixture.Shell.RequestThread("other", null);
        WaitFor("btw-card", 0);
        fixture.Shell.RequestThread("thread", null);
        WaitFor("btw-answer", 2);
        var button = app.FindAll<Node>().First(n => n.TestIdentifier == "btw-dismiss").BoundsInWindow;
        app.Window.Click(new Point(button.X + button.Width / 2, button.Y + button.Height / 2));
        app.RunUntilIdle();
        WaitFor("btw-card", 1);
        app.Click("btw-copy");
        Assert.AreEqual("Answered **second**", app.Platform.TestClipboard.Text);
        app.Click("btw-dismiss");
        WaitFor("btw-card", 0);
        Type("/btw reject");
        string turn = Path.Combine(fixture.Root, "turn.started");
        app.RunUntil(() => File.Exists(turn) || app.FindAll<TextNode>().Any(t => t.Content.Contains("Question declined")),
            TimeSpan.FromSeconds(15));
        Assert.IsFalse(File.Exists(turn), "A slash command raced the session snapshot and started a normal turn.");
        Assert.IsEmpty(fixture.Shell.Error);
        Assert.AreEqual(0, Count("btw-copy"));
        app.Click("btw-dismiss");
        WaitFor("btw-card", 0);
    }
}
