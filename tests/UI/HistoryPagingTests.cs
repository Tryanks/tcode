using Fuju;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class HistoryPagingTests
{
    private static string[] Journal()
    {
        var rows = new List<string>();
        for (int i = 0; i < 126; i++)
        {
            rows.Add($$"""{"type":"turn_started","turn_id":"turn-{{i}}"}""");
            rows.Add("""{"type":"item_started","id":"answer","content":{"kind":"assistant_message","text":""}}""");
            rows.Add("""{"type":"delta","item_id":"answer","kind":"assistant_text","text":"Part "}""");
            rows.Add($$"""{"type":"delta","item_id":"answer","kind":"assistant_text","text":"{{i}}"}""");
            rows.Add($$$"""{"type":"item_completed","id":"answer","content":{"kind":"assistant_message","text":"Part {{{i}}}"}}""");
            rows.Add($$"""{"type":"turn_completed","turn_id":"turn-{{i}}","status":"completed"}""");
        }
        return rows.ToArray();
    }

    [TestMethod]
    public void PrependingAMergedDeltaPageKeepsTheVisibleKeyAndReadingPositionThroughThreadSwitches()
    {
        using var fixture = new TimelineFixture(("long", Journal()), ("short", [
            """{"type":"item_completed","id":"answer","content":{"kind":"assistant_message","text":"Short answer"}}"""
        ]));
        var app = fixture.App;
        ListNode<ConversationPresentation.Row, string>? History() =>
            app.FindAll<ListNode<ConversationPresentation.Row, string>>().FirstOrDefault(l => l.TestIdentifier == "conversation-timeline");
        app.RunUntil(() => History() is { Count: > 100 });
        var list = History()!;
        int initial = list.Count;
        list.ScrollToIndex(14, ScrollAlignment.Start);
        app.RunUntilIdle();
        int first = list.FirstVisibleIndex;
        string key = list[first].Entry.Key;
        app.Click("load-earlier");
        app.RunUntil(() => list.Count > initial);
        Assert.AreEqual(key, list[list.FirstVisibleIndex].Entry.Key);
        list.ScrollToIndex(6, ScrollAlignment.Start);
        app.RunUntilIdle();
        string earlier = list[list.FirstVisibleIndex].Entry.Key;
        fixture.Shell.RequestThread("short", null);
        app.RunUntil(() => History() is { Count: 1 });
        app.ExpectText("Short answer").IsVisible();
        fixture.Shell.RequestThread("long", null);
        app.RunUntil(() => History() is { } reopened && reopened.Count > initial);
        var restored = History()!;
        Assert.AreEqual(earlier, restored[restored.FirstVisibleIndex].Entry.Key);
        app.Expect("scroll-to-end").IsVisible();
        app.Click("scroll-to-end");
        app.RunUntil(() => restored.MaxScrollOffset.Y - restored.ScrollOffset.Y < 1);
        app.ExpectText("Part 125").IsVisible();
    }

    [TestMethod]
    public void ALinkIntoANewThreadWinsOverFollowingItsTailOnFirstLayout()
    {
        using var fixture = new TimelineFixture(("source", [
            """{"type":"item_completed","id":"link","content":{"kind":"assistant_message","text":"[Review stop](tcode-thread://route#93)"}}"""
        ]), ("route", Enumerable.Range(0, 160).Select(index =>
            $$$"""{"type":"item_completed","id":"station-{{{index}}}","content":{"kind":"assistant_message","text":"Arrival gate {{{index}}}"}}""").ToArray()));
        fixture.ClickText("Review stop");
        var app = fixture.App;
        app.RunUntil(() => app.FindAll<ListNode>().Any(l => l.TestIdentifier == "conversation-timeline" && l.Count == 160));
        app.RunUntilIdle();
        app.ExpectText("Arrival gate 93").IsVisible();
        app.Expect("scroll-to-end").IsVisible();
    }

    [TestMethod]
    public void AThreadLinkCanSeekAnEarlierTurnEvenWhenTheHostCombinedDeltas()
    {
        using var fixture = new TimelineFixture(("long", Journal()));
        var app = fixture.App;
        fixture.Shell.RequestThread("long", 13);
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == "Part 2"), TimeSpan.FromSeconds(20));
        app.ExpectText("Part 2").IsVisible();
    }
}
