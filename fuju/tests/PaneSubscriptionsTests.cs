using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
public sealed class PaneSubscriptionsTests
{
    [TestMethod]
    public void ClosingAPaneKeepsOtherThreadsAndSharedTerminalSubscriptionsAlive()
    {
        var topics = new PaneSubscriptions();
        var first = new object();
        var second = new object();
        var threadA = new JsonObject { ["session_id"] = "A" };
        var threadB = new JsonObject { ["session_id"] = "B" };
        var terminal = new JsonObject { ["terminal_id"] = 42 };
        Assert.IsTrue(topics.Start(first, "session_events", threadA));
        Assert.IsFalse(topics.Start(first, "session_events", threadA));
        Assert.IsTrue(topics.Start(second, "session_events", threadB));
        Assert.IsTrue(topics.Start(first, "terminal", terminal));
        Assert.IsFalse(topics.Start(second, "terminal", terminal));

        Assert.IsFalse(topics.Contains(first, "session_events", threadB));
        Assert.IsFalse(topics.Stop(first, "session_events", threadB));
        Assert.IsTrue(topics.Stop(first, "session_events", threadA));
        Assert.IsFalse(topics.Stop(first, "terminal", terminal));
        Assert.HasCount(0, topics.Watched(first));
        Assert.HasCount(2, topics.Watched());
        Assert.IsTrue(topics.Contains(second, "terminal", terminal));
        Assert.IsTrue(topics.Stop(second, "terminal", terminal));

        topics.Clear();
        Assert.HasCount(0, topics.Watched());
        Assert.IsTrue(topics.Start(second, "session_events", threadB));
    }
}
