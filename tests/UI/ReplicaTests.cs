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
    public void StoppingTheListenerDropsTheOldInvitationWithoutHidingPausedPairing()
    {
        var replica = new Replica();
        void Update(string state) => replica.Accept(new JsonObject
        {
            ["topic"] = new JsonObject { ["type"] = "hosting" },
            ["event"] = new JsonObject { ["type"] = "hosting_replaced", ["content"] = JsonNode.Parse(state) }
        });
        Update("""{"enabled":true,"invite":"fixture"}""");
        Assert.AreEqual("fixture", (string?)replica.Hosting?["invite"]);
        Update("""{"enabled":false,"unavailable":"disabled"}""");
        Assert.IsNull(replica.Hosting);
        Assert.AreEqual("disabled", replica.HostingUnavailable);
        Update("""{"enabled":false,"devices":[{"name":"Tablet"}]}""");
        Assert.IsNull(replica.HostingUnavailable);
        Assert.AreEqual("Tablet", (string?)replica.Hosting?["devices"]?[0]?["name"]);
    }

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
        JsonNode Scope(string type) => new JsonObject
        {
            ["topic"] = new JsonObject { ["type"] = "scope" },
            ["event"] = new JsonObject { ["type"] = "scope_snapshot", ["content"] = new JsonObject
                { ["scope"] = new JsonObject { ["type"] = type } } }
        };
        var full = Scope("full");
        full["event"]!["content"]!["home"] = "/private/home";
        full["event"]!["content"]!["host_unix_ms"] = DateTimeOffset.UtcNow.AddHours(-1).ToUnixTimeMilliseconds();
        replica.Accept(full);
        Assert.AreEqual("/private/home", replica.HostHome);
        Assert.IsLessThan(-3_590_000L, replica.HostClockOffsetMs);
        replica.Select("private");
        replica.Accept(Message("private", "session_event", """{"ts":22}"""));
        replica.Accept(Scope("space"));
        Assert.IsNull(replica.HostHome);
        Assert.AreEqual(0L, replica.HostClockOffsetMs);
        var shared = Scope("space");
        shared["event"]!["content"]!["home"] = @"D:\Users\Editor";
        replica.Accept(shared);
        Assert.AreEqual(@"D:\Users\Editor", replica.HostHome);
        Assert.IsFalse(replica.Accept(JsonNode.Parse("""
            {"topic":{"type":"providers"},"event":{"type":"providers_replaced","content":{"profiles":["private"]}}}
            """)!));
        Assert.AreEqual("", replica.SessionId);
        Assert.IsEmpty(replica.Records);
        Assert.IsNull(replica.Providers);
    }
}
