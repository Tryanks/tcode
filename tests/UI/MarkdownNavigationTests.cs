using Fuju;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class MarkdownNavigationTests
{
    [TestMethod]
    public void SentMentionsKeepTheirLiteralLabelsAndOpenFromTheTranscript()
    {
        const string filename = "Fare [春] ($5$) &amp; #7.md";
        string text = Workspace.FileMention(filename) + "\n\n" + @"[@京都 \[春\] (2025)](tcode-thread://other)";
        string message = System.Text.Json.JsonSerializer.Serialize(new
        {
            type = "item_completed", id = "prompt", content = new { kind = "user_message", text }
        });
        using var fixture = new TimelineFixture(("source", [message]), ("other", [
            """{"type":"item_completed","id":"answer","content":{"kind":"assistant_message","text":"Kyoto at noon"}}"""
        ]));
        File.WriteAllText(Path.Join(fixture.Root, filename), "Reserved seat.");
        var app = fixture.App;
        void Open(string label)
        {
            var bounds = app.FindAccessible(Fuju.Accessibility.SemanticRole.Link, label).Bounds;
            app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
            app.RunUntilIdle();
        }
        Open(filename);
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == "Reserved seat."));
        app.Press(Key.Escape);
        app.AdvanceTime(TimeSpan.FromSeconds(1));
        app.RunUntil(() => !app.FindAll<TextNode>().Any(t => t.Content == "Reserved seat."));
        Open("@京都 [春] (2025)");
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == "Kyoto at noon"));
    }

    [TestMethod]
    public void AHostImageUsesItsDescriptionForSelectionAndKeyboardActivation()
    {
        using var fixture = new TimelineFixture(("source", [
            """{"type":"item_completed","id":"map","content":{"kind":"assistant_message","text":"![Platform **map**](route.png)"}}"""
        ]));
        var app = fixture.App;
        var control = app.FindAccessible(Fuju.Accessibility.SemanticRole.Button, "Platform map");
        var image = app.FindAll<TextNode>().SelectMany(t => t.Spans.ToArray()).OfType<InlineObjectSpan>().Single();
        Assert.AreEqual("Platform map", image.AlternativeText);
        control.Node!.Focus();
        app.Press(Key.Enter);
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "image-viewer") != null);
        app.Press(Key.Escape);
    }

    [TestMethod]
    public void EmbeddedFileAndMachineLinksUseTheMountedThreadsOwnHost()
    {
        using var fixture = new TimelineFixture(("source", [
            """{"type":"item_completed","id":"doc","content":{"kind":"assistant_message","text":"[Read the note](test%20note.md:12:3#L9)\n\n[Review elsewhere](tcode-thread://remote@other#93)\n\n[Missing thread](tcode-thread://deleted)\n\n[Open draft](tcode-thread://another#0)"}}"""
        ]), ("another", [
            """{"type":"item_completed","id":"answer","content":{"kind":"assistant_message","text":"Note on a second thread"}}"""
        ]));
        File.WriteAllText(Path.Combine(fixture.Root, "test note.md"), "Contents from disk.");
        var app = fixture.App;
        var shell = fixture.Shell;
        (string Machine, string Thread, long? At)? visited = null;
        shell.ActivateRemoteThread = (machine, thread, at) => visited = (machine, thread, at);
        fixture.ClickText("Read the note");
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == "Contents from disk."));
        app.ExpectText("Contents from disk.").IsVisible();
        app.Press(Key.Escape);
        app.AdvanceTime(TimeSpan.FromSeconds(1));
        app.RunUntil(() => !app.FindAll<TextNode>().Any(t => t.Content == "Contents from disk."));
        fixture.ClickText("Review elsewhere");
        Assert.AreEqual(("other", "remote", (long?)93), visited);
        fixture.ClickText("Missing thread");
        app.RunUntil(() => shell.Error == "That entry is not in this thread any more.");
        shell.Error = "";
        fixture.ClickText("Open draft");
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == "Note on a second thread"));
    }
}
