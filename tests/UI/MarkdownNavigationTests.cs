using Fuju;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class MarkdownNavigationTests
{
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
