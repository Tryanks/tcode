using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
public sealed class IndexResumeTests
{
    [TestMethod]
    public void ReconnectionChecksTheLiveSummaryAndRowsButDoesNotCarryACacheAcrossScopes()
    {
        var replica = new Replica();
        void Apply(string type, string body) => replica.Accept(new JsonObject
        {
            ["topic"] = new JsonObject { ["type"] = type == "scope_snapshot" ? "scope" : "index" },
            ["event"] = new JsonObject { ["type"] = type, ["content"] = JsonNode.Parse(body) }
        });
        Apply("scope_snapshot", """{"scope":{"type":"full"}}""");
        Assert.IsFalse(replica.HasIndex);
        Assert.IsNull(replica.KnownIndex);
        Apply("index_snapshot", """
            {"projects":[{"id":"A"},{"id":"B"}],"sessions":[{"id":"s","title":"Hello"}],
             "activity":{"s":{"working":true}},"title_generating":["s","t"],"archived_revision":7}
            """);
        var prior = replica.KnownIndex;
        Assert.IsTrue(replica.HasIndex);
        Apply("index_activities_changed", """{"upserts":{"s":{"working":false}}}""");
        Assert.AreNotEqual(prior, replica.KnownIndex);
        Apply("index_remove_project", """{"project_id":"B"}""");
        Apply("index_upsert_session", """{"id":"s","title":"你好"}""");
        Apply("index_unchanged", """{"archived_revision":152}""");
        var fresh = JsonNode.Parse("""
            {"sessions":[{"title":"你好","id":"s"}],"activity":{"s":{"working":false}},
             "projects":[{"id":"A"}],"title_generating":["t","s"],"archived_revision":16}
            """)!.AsObject();
        Assert.AreEqual(IndexFingerprint.Compute(fresh), replica.KnownIndex);
        Apply("scope_snapshot", """{"scope":{"type":"space","content":{"space_id":"Z"}}}""");
        Assert.IsFalse(replica.HasIndex);
        Assert.IsNull(replica.KnownIndex);
        Assert.IsEmpty(replica.Sessions);
        Apply("index_snapshot", """{"projects":[],"sessions":[]}""");
        Assert.IsFalse(replica.HasIndex);
        Assert.IsTrue(replica.Accept(JsonNode.Parse("""
            {"topic":{"type":"space_index","content":{"space_id":"Z"}},
             "event":{"type":"index_snapshot","content":{"projects":[],"sessions":[]}}}
            """)!));
        Assert.IsTrue(replica.HasIndex);
    }
}
