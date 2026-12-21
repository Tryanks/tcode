using Fuju;
using Fuju.Accessibility;
using Fuju.Platform;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class MarkdownContextTests
{
    private const string Report =
        """{"type":"item_completed","id":"answer","content":{"kind":"assistant_message","text":"See [first](notes.cs#L2), [second](tcode-thread://other#4) or [**review**](https://github.com/tcode/example/pull/10).\n\nAn ordinary paragraph."}}""";

    [TestMethod]
    public void PointerMenusResolveTheIndividualSpanAndKeepTheThreadWhenCopying()
    {
        using var fixture = new TimelineFixture(("lead", [Report]));
        var app = fixture.App;
        void Menu(string label, string command)
        {
            var bounds = app.FindAccessible(SemanticRole.Link, label).Bounds;
            var point = new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2);
            app.Window.Down(point, PointerButton.Secondary);
            app.Window.Up(point, PointerButton.Secondary);
            app.RunUntil(() => app.FindAllAccessible(SemanticRole.MenuItem).Any(item => item.Name == command));
            app.Click(app.FindByText(command));
        }
        Menu("first", "Copy relative path");
        Assert.AreEqual("notes.cs", app.Platform.TestClipboard.Text);
        Menu("first", "Copy path");
        Assert.AreEqual(Path.Combine(fixture.Root, "notes.cs"), app.Platform.TestClipboard.Text);
        Menu("second", "Copy link address");
        Assert.AreEqual("tcode-thread://other#4", app.Platform.TestClipboard.Text);
        Menu("review", "Copy link text");
        Assert.AreEqual("review", app.Platform.TestClipboard.Text);
        Menu("review", "Copy link address");
        Assert.AreEqual("https://github.com/tcode/example/pull/10", app.Platform.TestClipboard.Text);
        Assert.AreEqual("Thread • lead", ((TextNode)app.FindByTestId("header-thread-title")).Content);
    }

    [TestMethod]
    public void TouchOnALinkOpensItsOwnActionsAndTextUsesTheNativeSelectionHandles()
    {
        using var fixture = new TimelineFixture(("lead", [Report]));
        var app = fixture.App;
        void Hold(Point point)
        {
            var touch = new PointerEvent(PointerEventKind.Down, point, PointerButton.Primary)
                { PointerId = 12, PointerType = PointerType.Touch };
            app.Window.Pointer(touch);
            app.AdvanceTime(TimeSpan.FromSeconds(1));
            app.Window.Pointer(touch with { Kind = PointerEventKind.Up });
            app.RunUntilIdle();
        }
        var link = app.FindAccessible(SemanticRole.Link, "review").Bounds;
        Hold(new Point(link.X + 5, link.Y + link.Height / 2));
        Assert.IsNotNull(app.FindAccessible(SemanticRole.MenuItem, "Open link"));
        Assert.IsNotNull(app.FindAccessible(SemanticRole.MenuItem, "Link to thread"));
        app.Click(app.FindByText("Copy link address"));
        Assert.AreEqual("https://github.com/tcode/example/pull/10", app.Platform.TestClipboard.Text);
        app.RunAnimations();
        var paragraph = app.FindByText("An ordinary paragraph.");
        var line = paragraph.BoundsInWindow;
        Hold(new Point(line.X + 35, line.Y + line.Height / 2));
        var area = SelectionArea.Of(paragraph)!;
        Assert.AreEqual("ordinary", area.GetText());
        app.AdvanceTime(TimeSpan.FromMilliseconds(400));
        app.AdvanceTime(TimeSpan.FromMilliseconds(400));
        app.RunUntilIdle();
        var grab = new Point(line.X + 80, line.Bottom + 10);
        var drag = new PointerEvent(PointerEventKind.Down, grab, PointerButton.Primary)
            { PointerId = 13, PointerType = PointerType.Touch };
        app.Window.Pointer(drag);
        var end = new Point(line.X + 190, grab.Y);
        app.Window.Pointer(drag with { Kind = PointerEventKind.Move, Position = end });
        app.Window.Pointer(drag with { Kind = PointerEventKind.Up, Position = end });
        app.RunUntilIdle();
        Assert.AreEqual("ordinary paragraph.", area.GetText());
        app.AdvanceTime(TimeSpan.FromMilliseconds(400));
        app.AdvanceTime(TimeSpan.FromMilliseconds(400));
        app.RunUntilIdle();
        app.Click(app.FindByText("Select All"));
        app.AdvanceTime(TimeSpan.FromMilliseconds(400));
        app.AdvanceTime(TimeSpan.FromMilliseconds(400));
        app.RunUntilIdle();
        app.Click(app.FindByText("Copy"));
        Assert.Contains("An ordinary paragraph.", app.Platform.TestClipboard.Text!);
        Assert.Contains("See first, second or review.", app.Platform.TestClipboard.Text!);
    }

    [TestMethod]
    public void DraggingAcrossAFileLinkSelectsWithoutFollowingIt()
    {
        using var fixture = new TimelineFixture(("lead", [Report]));
        var app = fixture.App;
        File.WriteAllText(Path.Join(fixture.Root, "notes.cs"), "Proof the link opened");
        var link = app.FindAccessible(SemanticRole.Link, "first").Bounds;
        var start = new Point(link.X + 1, link.Y + link.Height / 2);
        var end = new Point(link.Right - 1, start.Y);
        app.Window.Down(new Point(link.X - 26, start.Y));
        app.Window.Move(end);
        app.Window.Up(end);
        app.RunUntilIdle();
        app.PressShortcut('c');
        Assert.Contains("first", app.Platform.TestClipboard.Text!);
        app.Window.Down(start);
        app.Window.Move(end);
        app.Window.Up(end);
        app.RunUntilIdle();
        Assert.IsNull(app.TryFind(n => n is TextNode { Content: "Proof the link opened" }));
        app.Window.Down(start);
        app.Window.Move(new Point(start.X + 1, start.Y + 1));
        app.Window.Up(new Point(start.X + 1, start.Y + 1));
        app.RunUntil(() => app.TryFind(n => n is TextNode { Content: "Proof the link opened" }) != null);
        app.Press(Key.Escape);
    }

    [TestMethod]
    [DataRow("https://github.com/sample/project/pull/123?view=1#comment-7", true)]
    [DataRow("https://git.acme.test:3000/forge/sample/project/pulls/4/files", true)]
    [DataRow("https://code.acme.test:8443/group/sub/project/-/merge_requests/4/diffs", true)]
    [DataRow("https://bitbucket.org/sample/project/pull-requests/9/diff", true)]
    [DataRow("https://dev.azure.com/team/product/_git/repo/pullrequest/13", true)]
    [DataRow("https://github.com/sample/project/issues/123", false)]
    [DataRow("https://github.com/sample/project/pull/0", false)]
    [DataRow("https://gitlab.com/project/-/merge_requests/4", false)]
    [DataRow("https://bitbucket.acme.test/sample/project/pull-requests/9", false)]
    [DataRow("https://example.test", false)]
    public void LinkToThreadOnlyForARecognizableForgeReview(string url, bool recognized) =>
        Assert.AreEqual(recognized, Workspace.IsPullLink(new Uri(url)));
}
