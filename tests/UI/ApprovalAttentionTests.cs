using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
public sealed class ApprovalAttentionTests
{
    private static void Change(Replica replica, string type, string json) => replica.Accept(new JsonObject
    {
        ["topic"] = new JsonObject { ["type"] = "index" },
        ["event"] = new JsonObject { ["type"] = type, ["content"] = JsonNode.Parse(json) }
    });

    [TestMethod]
    public void OnlyApprovalWaitsBeginningWhileAwayRequestAttention()
    {
        var replica = new Replica();
        var attention = new ApprovalAttention();
        Change(replica, "index_snapshot", """
            {"sessions":[{"id":"first"},{"id":"second"}],"activity":{"first":{"waiting_for_approval":true},
             "second":{"waiting_for_input":true},"absent":{"waiting_for_approval":true}}}
            """);
        Assert.IsEmpty(attention.Update(replica, away: false));
        Assert.IsTrue(attention.Pending("first"));
        Assert.IsFalse(attention.Pending("second"));
        Assert.IsFalse(attention.Pending("absent"));
        Assert.IsEmpty(attention.Update(replica, away: true));
        Change(replica, "index_activities_changed", """{"upserts":{"second":{"waiting_for_approval":true}}}""");
        CollectionAssert.AreEqual(new[] { "second" }, attention.Update(replica, away: true));
        Assert.IsEmpty(attention.Update(replica, away: true));
        Change(replica, "index_activities_changed", """{"removed":["second"]}""");
        Assert.IsEmpty(attention.Update(replica, away: true));
        Assert.IsFalse(attention.Pending("second"));
        Change(replica, "index_summary_replaced", """{"activity":{"second":{"waiting_for_approval":true}}}""");
        CollectionAssert.AreEqual(new[] { "second" }, attention.Update(replica, away: true));
        Assert.IsFalse(attention.Pending("first"));
    }

    [TestMethod]
    public void EqualThreadIdsOnDifferentHostsDoNotSuppressOrWithdrawEachOther()
    {
        var first = new ApprovalAttention();
        var second = new ApprovalAttention();
        var replica = new Replica();
        Change(replica, "index_snapshot", """{"activity":{"same":{"waiting_for_approval":true}}}""");
        Assert.IsEmpty(first.Update(replica, away: true));
        Change(replica, "index_upsert_session", """{"id":"same"}""");
        CollectionAssert.AreEqual(new[] { "same" }, first.Update(replica, away: true));
        CollectionAssert.AreEqual(new[] { "same" }, second.Update(replica, away: true));
        Change(replica, "index_remove_session", """{"session_id":"same"}""");
        Assert.IsEmpty(first.Update(replica, away: true));
        Assert.IsFalse(first.Pending("same"));
        Assert.IsTrue(second.Pending("same"));
    }
}
