using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.SessionFixture;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class SessionIndexTests
{
    private static async Task<JsonObject> Watch(SessionFixture f, string type, List<JsonObject> events,
        string? id = null, HostPeer? peer = null, string? known = null)
    {
        var args = new JsonObject();
        if (id != null) args["session_id"] = id;
        var call = new HostCall(peer ?? HostPeer.Local, type, args, KnownIndex: known);
        return await f.Host.OnHostAsync(async () =>
        {
            _ = f.Host.Subscribe(call, events.Add);
            return await f.Host.InvokeCoreAsync("subscribe", call);
        });
    }

    [TestMethod]
    public async Task ASubscriberSeesBothThreadAndProjectRemoval()
    {
        await using var f = new SessionFixture();
        var thread = f.Add("thread");
        await f.Host.StartAsync();
        List<JsonObject> events = [];
        _ = await Watch(f, "index", events);
        await f.Command("delete_project", new JsonObject { ["project_id"] = f.ProjectId });
        Assert.IsTrue(events.Any(e => (string?)e["type"] == "index_remove_project" &&
            (string?)e["content"]?["project_id"] == f.ProjectId));
        Assert.IsTrue(events.Any(e => (string?)e["type"] == "index_remove_session" &&
            (string?)e["content"]?["session_id"] == thread.Id));
        Assert.IsFalse(f.Host.Sessions.ContainsKey(thread.Id));
    }

    [TestMethod]
    public void FingerprintIgnoresMapOrderAndArchiveRevisionButPreservesProjectOrderAndUnicode()
    {
        var snapshot = Data("""
            {"sessions":[{"title":"a&\\","id":"b"},{"title":"你好😸\n\u000b","id":"a"}],
             "title_generating":["b","a"], "worktree_shared":["z","x"],"activity":{"a":{}},
             "projects":[{"id":"z"},{"id":"x"}],"archived_revision":99}
            """);
        const string expected = "V6KpZeZsTZywTux-j0EgypsuLGgobMdasR28Q7UpYl8";
        Assert.AreEqual(expected, IndexFingerprint.Compute(snapshot));
        snapshot["archived_revision"] = 100;
        snapshot["title_generating"] = new JsonArray("a", "b");
        Assert.AreEqual(expected, IndexFingerprint.Compute(snapshot));
        snapshot["projects"] = JsonNode.Parse("""[{"id":"x"},{"id":"z"}]""");
        Assert.AreNotEqual(expected, IndexFingerprint.Compute(snapshot));
    }

    [TestMethod]
    public async Task ReconnectWithKnownIndexKeepsStreamingDeltasAndDoesNotRevealAnotherProject()
    {
        await using var f = new SessionFixture();
        var thread = f.Add("review");
        await f.Host.StartAsync();
        List<JsonObject> observer = [], hidden = [];
        var restricted = new HostPeer("restricted", "d", "only-other", new HashSet<string> { "other" });
        var baseline = await f.Topic("index");
        string known = IndexFingerprint.Compute(baseline);
        var restarted = await Watch(f, "index", observer, known: known);
        Assert.AreEqual("index_unchanged", restarted.Required("type"));
        Assert.AreEqual(known, restarted["content"]!["fingerprint"]!.GetValue<string>());
        await Watch(f, "index", hidden, peer: restricted);
        await f.Command("rename_session", thread.Id, """{"title":"Reviewed"}""");
        Assert.AreEqual("index_upsert_session", observer.Single().Required("type"));
        Assert.AreEqual("Reviewed", (string?)observer.Single()["content"]?["title"]);
        observer.Clear();
        await f.Command("mark_session_unread", thread.Id);
        Assert.AreEqual("index_activities_changed", observer.Single().Required("type"));
        Assert.AreEqual(true, (bool?)observer.Single()["content"]?["upserts"]?[thread.Id]?["unread"]);
        observer.Clear();
        await f.Command("settle_session", thread.Id);
        Assert.AreEqual("index_upsert_session", observer.First().Required("type"));
        var summary = observer.Single(e => e.Required("type") == "index_summary_replaced")["content"];
        Assert.AreEqual(1L, (long?)summary?["settled_counts"]?[f.ProjectId]);
        Assert.IsNull(summary?["activity"]?[thread.Id]);
        Assert.IsEmpty((await f.Topic("index"))["sessions"]!.AsArray());
        observer.Clear();
        await f.Command("archive_session", thread.Id);
        Assert.IsTrue(observer.Any(e => e.Required("type") == "index_remove_session" &&
            (string?)e["content"]?["session_id"] == thread.Id));
        Assert.IsTrue(observer.Any(e => (string?)e["content"]?["removed"]?[0] == thread.Id));
        Assert.IsEmpty(hidden);
    }

    [TestMethod]
    public async Task WatchingAnEmptyDraftListsItUntilTheLastViewerDisconnects()
    {
        await using var f = new SessionFixture();
        await f.Host.StartAsync();
        var draft = await f.Draft();
        List<JsonObject> index = [];
        Assert.IsEmpty((await Watch(f, "index", index))["content"]!["sessions"]!.AsArray());
        var first = new HostPeer("first");
        var second = new HostPeer("second");
        await Watch(f, "session_status", [], draft, first);
        await Watch(f, "session_plan", [], draft, second);
        Assert.AreEqual(draft, index.Single(e => e.Required("type") == "index_upsert_session")["content"]!["id"]!.GetValue<string>());
        index.Clear();
        await f.Host.OnHostAsync(() => f.Host.Disconnect(first));
        Assert.IsEmpty(index);
        await f.Host.OnHostAsync(() => f.Host.Disconnect(second));
        Assert.AreEqual(draft, index.Single(e => e.Required("type") == "index_remove_session")["content"]!["session_id"]!.GetValue<string>());
    }

    [TestMethod]
    public async Task TokenSamplesDoNotReplaceAnEntireStatusAndNoChangesProduceNoUpdates()
    {
        await using var f = new SessionFixture();
        var thread = f.Add("usage");
        await f.Host.StartAsync();
        List<JsonObject> status = [];
        await Watch(f, "session_status", status, thread.Id);
        await f.Host.OnHostAsync(() =>
        {
            f.Sessions.Refresh(thread);
            f.Host.Append(thread, new(AgentKind.TokenUsage, Data("""{"used_tokens":50,"context_window":2000}""")));
            f.Sessions.Refresh(thread);
        });
        var sample = status.Single();
        Assert.AreEqual("session_usage_changed", sample.Required("type"));
        Assert.AreEqual(50L, (long?)sample["content"]?["usage"]?["used_tokens"]);
        Assert.AreEqual(2000L, (long?)sample["content"]?["context_window"]);
    }

    [TestMethod]
    public async Task AChangeInALargeRosterPublishesOnlyTheAffectedThread()
    {
        await using var f = new SessionFixture();
        for (int i = 0; i < 1000; i++) f.Add($"review-{i}");
        await f.Host.StartAsync();
        List<JsonObject> index = [];
        var first = await Watch(f, "index", index);
        Assert.AreEqual(1000, first["content"]!["sessions"]!.AsArray().Count);
        await f.Command("rename_session", "review-387", """{"title":"Shipping notes"}""");
        Assert.AreEqual("review-387", index.Single()["content"]!["id"]!.GetValue<string>());
        Assert.AreEqual("index_upsert_session", index.Single().Required("type"));
    }
}
