using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.SessionFixture;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class SessionCommandTests
{
    [TestMethod]
    public async Task ShutdownDrainsRearmedDeadlinesAndInFlightDispatches()
    {
        for (int i = 0; i < 12; i++)
        {
            await using var f = new SessionFixture();
            var thread = f.Add("scheduled");
            var immediate = f.Add("immediate");
            await f.Host.StartAsync();
            for (int delay = 5; delay > 0; --delay)
                await f.Command("schedule_turn", new JsonObject
                {
                    ["session_id"] = thread.Id, ["text"] = "planned", ["attachment_paths"] = new JsonArray(),
                    ["due"] = new JsonObject { ["after_secs"] = delay }
                });
            await f.Command("send_turn", immediate.Id, """{"text":"immediate","attachment_paths":[]}""");
            Assert.AreEqual(5, thread.Extras["queue"]!.AsArray().Count);
        }
    }

    [TestMethod]
    public async Task OpenProjectDraftRestoreAndScratchUseTheirOwnRoots()
    {
        await using var f = new SessionFixture();
        await f.Host.StartAsync();
        string project = (await f.Command("create_project", new JsonObject { ["root"] = f.Project })).Required("content");
        Assert.AreEqual(f.ProjectId, project);
        var draft = await f.Draft();
        Assert.AreEqual(draft, await f.Draft());
        await f.Command("set_draft_text", draft, """{"text":"Keep this thought"}""");
        var additional = await f.Draft();
        Assert.AreNotEqual(draft, additional);
        var index = await f.Topic("index");
        Assert.AreEqual(draft, index["sessions"]![0]!["id"]!.GetValue<string>());
        await f.Command("delete_session", draft);
        await f.Command("restore_draft", draft);
        Assert.AreEqual("Keep this thought", (string?)f.Host.Session(draft).Meta["draft_text"]);
        var scratch = (await f.Command("start_scratch_draft", new JsonObject())).Required("content");
        var status = await f.Topic("session_status", scratch);
        Assert.AreEqual(f.Scratch, Path.GetDirectoryName(status.Required("cwd")));
        Assert.IsTrue(Directory.Exists(status.Required("cwd")));
        Assert.AreEqual(true, (bool?)f.Host.Projects[status.Required("project_id")]["quick_chat"]);
        await f.Command("delete_project", new JsonObject { ["project_id"] = f.ProjectId });
        Assert.AreEqual(1, f.Host.Sessions.Count);
        Assert.IsTrue(f.Host.Sessions.ContainsKey(scratch));
        Assert.IsTrue(Directory.Exists(f.Project));
    }

    [TestMethod]
    public async Task SharedDraftVisibilityIsBoundToTheOwningDevice()
    {
        await using var f = new SessionFixture();
        await f.Host.StartAsync();
        var owner = new HostPeer("p1", "d1", "s", new HashSet<string> { f.ProjectId });
        var other = owner with { Id = "p2", DeviceId = "d2" };
        var shared = await f.Draft(owner);
        Assert.AreEqual(shared, await f.Draft(owner));
        Assert.AreNotEqual(shared, await f.Draft(other));
        var unauthorized = await Assert.ThrowsAsync<ProtocolException>(() => f.Topic("session_status", shared, other));
        Assert.AreEqual("out_of_scope", unauthorized.Code);
        var editor = new JsonObject { ["session_id"] = shared, ["text"] = "notes" };
        await f.Command("set_draft_text", editor, owner);
        Assert.AreEqual(0, (await f.Topic("index", peer: other))["sessions"]!.AsArray().Count);
        await Assert.ThrowsAsync<ProtocolException>(() => f.Command("delete_session", editor, other));
        Assert.AreEqual("notes", (string?)f.Host.Session(shared).Meta["draft_text"]);
    }

    [TestMethod]
    public async Task SchedulePreservesContextOrderAndAttachmentsUntilAdmission()
    {
        await using var f = new SessionFixture();
        await f.Host.StartAsync();
        var draft = await f.Draft();
        var state = f.Host.Session(draft);
        await f.Command("add_review_comment", draft,
            """{"comment":{"file":"quoted\".cs","section_id":"diff","section_title":"Code","side":"new","line_start":1,"line_end":2,"start_index":0,"end_index":1,"code_excerpt":"line one","text":"Check this."}}""");
        await f.Host.OnHostAsync(() =>
        {
            state.Status["terminal_contexts"] = JsonNode.Parse("""[{"id":"a","terminal_label":"Build","line_start":3,"line_end":4,"text":"a\r\nb\r\n"}]""");
        });
        var file = Path.Combine(f.Project, "note.txt");
        var args = new JsonObject
        {
            ["session_id"] = draft, ["text"] = "Fix this",
            ["attachment_paths"] = new JsonArray(file), ["due"] = new JsonObject { ["after_secs"] = 3600 }
        };
        var missing = await Assert.ThrowsAsync<ProtocolException>(() => f.Command("schedule_turn", args));
        Assert.AreEqual("file_unreadable", missing.Code);
        var before = await f.Topic("session_status", draft);
        Assert.AreEqual(1, before["terminal_contexts"]!.AsArray().Count);
        Assert.AreEqual(1, before["review_comment_drafts"]!.AsArray().Count);
        Assert.AreEqual(0, before["queued_messages"]!.AsArray().Count);
        await File.WriteAllTextAsync(file, "payload");
        await f.Command("schedule_turn", args, key: "one");
        await File.WriteAllTextAsync(file, "later");
        await f.Command("schedule_turn", draft, """{"text":"Another request","attachment_paths":[],"due":{"after_secs":7200}}""");
        var status = await f.Topic("session_status", draft);
        Assert.AreEqual(0, status["terminal_contexts"]!.AsArray().Count);
        Assert.AreEqual(0, status["review_comment_drafts"]!.AsArray().Count);
        Assert.AreEqual(false, (bool?)status["draft"]);
        var queue = status["queued_messages"]!.AsArray();
        Assert.AreEqual(2, queue.Count);
        Assert.AreEqual(false, (bool?)status["activity"]?["working"]);
        Assert.AreEqual(true, (bool?)status["activity"]?["settle_blocked"]);
        Assert.AreEqual((long?)queue[0]?["fire_at_unix_secs"], (long?)status["activity"]?["wakes"]?["scheduled_at"]);
        var first = queue[0]!.AsObject();
        StringAssert.Contains(first.Required("text"), "<terminal_context>\n- Build lines 3-4:\n  3 | a\n  4 | b");
        StringAssert.Contains(first.Required("text"), "filePath=\"quoted&quot;.cs\"");
        StringAssert.Contains(first.Required("text"), "rangeLabel=\"+1 to +2\"");
        Assert.AreEqual("one", (string?)first["delivery_key"]);
        Assert.AreEqual("Another request", (string?)queue[1]!["text"]);
        var captured = state.Extras["queue"]![0]!["attachments"]![0]!;
        Assert.AreEqual("text/plain", (string?)captured["media_type"]);
        Assert.AreEqual("cGF5bG9hZA==", (string?)captured["data_base64"]);
        await f.Command("move_queued", new JsonObject { ["session_id"] = draft, ["id"] = first["id"]!.DeepClone(), ["before"] = null });
        Assert.AreEqual("one", (string?)(await f.Topic("session_status", draft))["queued_messages"]![1]!["delivery_key"]);
        await f.Command("drop_queued", new JsonObject { ["session_id"] = draft, ["id"] = first["id"]!.DeepClone() });
        Assert.AreEqual(1, (await f.Topic("session_status", draft))["queued_messages"]!.AsArray().Count);
        Assert.AreEqual(0, state.Records.Count);
    }

    [TestMethod]
    public async Task UpgradedQueueStaysHeldAndFailureDoesNotConsumeMessages()
    {
        await using var f = new SessionFixture();
        var session = f.Add("x");
        session.Extras = Data("""{"queue_held":true,"queue":[{"id":1,"text":"previous","origin":"human","attachments":[],"delivery_key":"previous_key"}]}""");
        await f.Host.StartAsync();
        var status = await f.Topic("session_status", session.Id);
        Assert.AreEqual(true, (bool?)status["queue_held"]);
        Assert.AreEqual(0, session.Records.Count);
        await f.Command("send_turn", session.Id, """{"text":"first","attachment_paths":[]}""");
        await f.WaitUntil(() => session.Records.Any(e => (string?)e["event"]?["type"] == "provider_start_failed"));
        var after = await f.Topic("session_status", session.Id);
        Assert.AreEqual(false, (bool?)after["queue_held"]);
        Assert.AreEqual(2, after["queued_messages"]!.AsArray().Count);
        Assert.AreEqual("first", (string?)after["queued_messages"]![0]!["text"]);
        Assert.AreEqual("previous_key", (string?)after["queued_messages"]![1]!["delivery_key"]);
        Assert.AreEqual(false, (bool?)after["activity"]!["working"]);
        Assert.IsFalse(session.Records.Any(record => (string?)record["event"]?["type"] == "item_completed"));
        await Assert.ThrowsAsync<ProtocolException>(() => f.Command("settle_session", "x"));
        await f.Command("drop_queued", "x", """{"id":2}""");
        await f.Command("drop_queued", "x", """{"id":1}""");
        await f.Command("settle_session", "x");
        Assert.AreEqual("settled", (string?)session.Meta["settled_override"]);
    }

    [TestMethod]
    public async Task DueTimerDispatchesWhenDueAndDelayedWorktreeStaysADraft()
    {
        await using var f = new SessionFixture();
        await f.Host.StartAsync();
        var draft = await f.Draft();
        await f.Command("set_draft_workspace", draft, """{"mode":{"kind":"new_worktree","base":"main"}}""");
        await f.Command("schedule_turn", draft, """{"text":"later","attachment_paths":[],"due":{"after_secs":1}}""");
        var before = await f.Topic("session_status", draft);
        Assert.AreEqual(true, (bool?)before["draft"]);
        Assert.IsNotNull(before["queued_messages"]![0]!["fire_at_unix_secs"]);
        await f.WaitUntil(() => f.Host.Session(draft).Records.Count > 0);
        var after = await f.Topic("session_status", draft);
        Assert.AreEqual(true, (bool?)after["activity"]!["failed"]);
        Assert.AreEqual("later", (string?)after["queued_messages"]![0]!["text"]);
        Assert.IsNull(after["queued_messages"]![0]!["fire_at_unix_secs"]);
        Assert.IsNull(after["worktree"]);
    }
}
