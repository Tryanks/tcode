using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
public sealed class ReplicaTests
{
    private static JsonNode Message(string session, string type, string json) => new JsonObject
    {
        ["topic"] = new JsonObject { ["type"] = "session_events", ["content"] = new JsonObject { ["session_id"] = session } },
        ["event"] = new JsonObject { ["type"] = type, ["content"] = JsonNode.Parse(json) }
    };

    [TestMethod]
    public void AHistoryPageRacingWithLiveDeliveryPreservesBothEndsOfTheThread()
    {
        var replica = new Replica();
        replica.Select("A");
        replica.Accept(Message("A", "session_snapshot", """{"from":21,"end":22,"records":[{"ts":21}]}"""));
        replica.Accept(Message("A", "session_event", """{"ts":22}"""));
        replica.Prepend("A", 21, JsonNode.Parse("""{"from":20,"end":21,"records":[{"ts":20}]}"""));
        replica.Prepend("A", 21, JsonNode.Parse("""{"from":20,"end":21,"records":[{"ts":20}]}"""));
        Assert.AreEqual(20L, replica.HistoryFrom);
        Assert.AreEqual(23L, replica.HistoryEnd);
        CollectionAssert.AreEqual(new[] {20,21,22}, replica.Records.Select(r => (int)r["ts"]!).ToArray());
    }

    [TestMethod]
    public void ADelayedSnapshotCannotDisplayAnotherThreadsConversation()
    {
        var replica = new Replica();
        replica.Select("before");
        replica.Select("now");
        Assert.IsFalse(replica.Accept(Message("before", "session_snapshot",
            """{"from":0,"end":1,"records":[{"ts":0}]}""")));
        Assert.IsEmpty(replica.Records);
    }

    [TestMethod]
    public void DowngradingFromAMachineToASharedSpaceClearsItsPrivateHistory()
    {
        var replica = new Replica();
        JsonNode Scope(string value) => JsonNode.Parse("""
            {"topic":{"type":"scope"},"event":{"type":"scope_snapshot","content":{"scope":{},"host_unix_ms":0}}}
            """)!;
        var full = Scope("full");
        full["event"]!["content"]!["scope"]!["type"] = "full";
        replica.Accept(full);
        replica.Select("private");
        replica.Accept(Message("private", "session_event", """{"ts":22}"""));
        var space = Scope("space");
        space["event"]!["content"]!["scope"]!["type"] = "space";
        replica.Accept(space);
        Assert.AreEqual("", replica.SessionId);
        Assert.IsEmpty(replica.Records);
        Assert.IsNull(replica.Providers);
    }
}
