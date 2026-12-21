using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.SessionFixture;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ThreadManagementTests
{
    [TestMethod]
    public async Task FilesMoveWithTheProjectAndLinksFollowTheNewRoot()
    {
        await using var f = new SessionFixture();
        var thread = f.Add("a");
        var old = Directory.CreateDirectory(Path.Combine(f.Project, "src")).FullName;
        await File.WriteAllTextAsync(Path.Combine(old, "example.cs"), "class Example {}");
        thread.Meta["cwd"] = old;
        thread.Meta["resume_cursor"] = Data("""{"thread_id":"prior"}""");
        var other = f.Add("b", "claude_code");
        other.Meta["resume_cursor"] = Data("""{"session_id":"prior"}""");
        var unrelated = f.Add("c");
        unrelated.Meta["cwd"] = f.Host.DataDirectory;
        unrelated.Meta.Remove("project_id");
        await f.Host.StartAsync();
        var next = Path.Combine(Path.GetDirectoryName(f.Project)!, "new");
        await f.Command("set_project_root", new JsonObject { ["project_id"] = f.ProjectId, ["root"] = next, ["move_files"] = true });
        Assert.IsFalse(Directory.Exists(f.Project));
        Assert.AreEqual(Path.Combine(next, "src"), thread.Cwd);
        Assert.AreEqual("class Example {}", await File.ReadAllTextAsync(Path.Combine(thread.Cwd, "example.cs")));
        Assert.AreEqual("prior", (string?)thread.Meta["resume_cursor"]?["thread_id"]);
        Assert.AreEqual("session_moved", (string?)thread.Records[^1]["event"]?["type"]);
        Assert.AreEqual(next, other.Cwd);
        Assert.IsNull(other.Meta["resume_cursor"]);
        Assert.AreEqual(f.Project, (string?)other.Meta["moved_from"]);
        Assert.AreEqual(f.Host.DataDirectory, unrelated.Cwd);
        await Assert.ThrowsAsync<ProtocolException>(() => f.Command("set_project_root",
            new JsonObject { ["project_id"] = f.ProjectId, ["root"] = f.Host.DataDirectory, ["move_files"] = true }));
        Assert.IsTrue(File.Exists(Path.Combine(thread.Cwd, "example.cs")));
        Assert.AreEqual(next, f.Host.Projects[f.ProjectId].Required("root"));
    }

    [TestMethod]
    public async Task ReadMarkersPinningSettlementAndArchiveCascadesPreserveFamily()
    {
        await using var f = new SessionFixture();
        var lead = f.Add("lead");
        AddTurn(lead, 1);
        var delivered = f.Add("delivered");
        delivered.Meta["parent_session_id"] = lead.Id;
        delivered.Meta["expectation"] = Data("""{"state":"reported","opened_at":1,"delivered_item":"answer"}""");
        var pending = f.Add("pending");
        pending.Meta["parent_session_id"] = lead.Id;
        pending.Meta["expectation"] = Data("""{"state":"expected","opened_at":1}""");
        await f.Host.StartAsync();
        var activity = (await f.Topic("session_status", lead.Id))["activity"]!;
        Assert.AreEqual(1, (int?)activity["unsettled"]);
        Assert.AreEqual(1, (int?)activity["background"]?["agents"]);
        var result = await f.Command("settle_children", lead.Id);
        Assert.AreEqual("delivered", (string?)result["content"]?["settled"]?[0]?["thread_id"]);
        Assert.AreEqual("running", (string?)result["content"]?["skipped"]?[0]?["delivery"]);
        await f.Command("mark_session_unread", lead.Id);
        Assert.AreEqual(true, (bool?)(await f.Topic("session_status", lead.Id))["activity"]?["unread"]);
        await f.Command("mark_session_read", new JsonObject { ["session_id"] = lead.Id, ["through"] = Wire.Now / 1000 });
        await f.Command("mark_session_read", lead.Id, """{"through":1}""");
        Assert.AreEqual(false, (bool?)(await f.Topic("session_status", lead.Id))["activity"]?["unread"]);
        await f.Command("settle_session", lead.Id);
        var page = await f.Query("settled_sessions", """{"scope":{"project_id":"project-a"},"limit":100}""");
        Assert.AreEqual(1, page["sessions"]!.AsArray().Count);
        Assert.AreEqual(0, (await f.Topic("index"))["sessions"]!.AsArray().Count);
        await f.Command("pin_session", lead.Id, """{"order_key":"d"}""");
        await f.Command("reorder_pinned", lead.Id, """{"order_key":"g"}""");
        Assert.AreEqual("active", (string?)lead.Meta["settled_override"]);
        Assert.AreEqual("g", (string?)lead.Meta["pin_order"]);
        await f.Command("archive_session", delivered.Id);
        await f.Command("archive_session", lead.Id);
        var archived = await f.Query("archived_sessions");
        Assert.AreEqual(3, archived["sessions"]!.AsArray().Count);
        await f.Command("unarchive_session", lead.Id);
        Assert.IsNotNull(delivered.Meta["archived_at"]);
        Assert.IsNull(pending.Meta["archived_at"]);
        var family = await f.Query("thread_family", """{"session_id":"pending"}""");
        Assert.AreEqual(2, family["sessions"]!.AsArray().Count);
        await f.Command("delete_session", lead.Id);
        Assert.AreEqual(0, f.Host.Sessions.Count);
    }

    [TestMethod]
    public async Task ClosedReviewsRespectNewHumanMessagesAndPerProjectSettlementRules()
    {
        await using var f = new SessionFixture();
        long now = Wire.Now;
        long day = 86_400_000;
        f.Host.Settings["auto_settle_on_merge"] = false;
        f.Host.Settings["auto_settle_after_days"] = null;
        f.Host.Settings["project_settlement_overrides"] = Data("""
            {"project-a":{"auto_settle_on_merge":true,"auto_settle_after_days":"invalid"}}
            """);
        f.Host.Projects["project-b"] = new() { ["id"] = "project-b", ["name"] = "Other", ["root"] = f.Scratch };
        Directory.CreateDirectory(f.Scratch);
        SessionState Reviewed(string id, string state, bool other = false)
        {
            var thread = f.Add(id);
            if (other)
            {
                thread.Meta["project_id"] = "project-b";
                thread.Meta["cwd"] = f.Scratch;
            }
            thread.Meta["created_at"] = (now - 8 * day) / 1000;
            AddTurn(thread, 1);
            foreach (var row in thread.Records) row["ts"] = now - 5 * day;
            var snapshot = new JsonObject
            {
                ["state"] = state, [state + "_at"] = DateTimeOffset.FromUnixTimeMilliseconds(now - 2 * day).ToString("O")
            };
            thread.Meta["pull_requests"] = new JsonArray(new JsonObject { ["source"] = "tracked", ["snapshot"] = snapshot });
            return thread;
        }
        var merged = Reviewed("merged-here", "merged");
        var other = Reviewed("merged-away", "merged", true);
        var closed = Reviewed("closed", "closed", true);
        var reopened = Reviewed("continued", "closed");
        reopened.Records.Add(new JsonObject
        {
            ["ts"] = now - day, ["origin"] = "human",
            ["event"] = Data("""{"type":"item_completed","id":"later","content":{"kind":"user_message","text":"Continue"}}""")
        });
        await f.Host.StartAsync();
        Assert.IsNotNull(merged.Meta["settled_at"]);
        Assert.IsNotNull(closed.Meta["settled_at"]);
        Assert.IsNull(other.Meta["settled_at"]);
        Assert.IsNull(reopened.Meta["settled_at"]);
    }

    [TestMethod]
    public async Task InactivityHonorsFollowUpOverridesOpenReviewsAndARecentHumanMessage()
    {
        await using var f = new SessionFixture();
        const long day = 86_400_000;
        var now = Wire.Now;
        SessionState Old(string name)
        {
            var s = f.Add(name);
            s.Meta["created_at"] = (now - 12 * day) / 1000;
            s.Meta["updated_at"] = (now - 5 * day) / 1000;
            AddTurn(s, 1);
            foreach (var row in s.Records) row["ts"] = now - 5 * day;
            return s;
        }
        var eligible = Old("eligible");
        var followed = Old("followed");
        followed.Meta["follow_up"] = Data("""{"since":1,"note":"keep"}""");
        var open = Old("open");
        open.Meta["pull_requests"] = JsonNode.Parse("""[{"source":"manual","snapshot":{"state":"open"}}]""");
        var dismissed = Old("dismissed");
        dismissed.Meta["settle_suggestion_dismissed_at"] = now / 1000;
        var deferred = Old("deferred");
        deferred.Records.Add(new JsonObject
        {
            ["ts"] = now, ["origin"] = "human",
            ["event"] = JsonNode.Parse("""{"type":"item_completed","id":"new","content":{"kind":"user_message","text":"Later"}}""")
        });
        await f.Host.StartAsync();
        Assert.AreEqual((now - 5 * day) / 1000, (long?)eligible.Meta["settled_at"]);
        foreach (var retained in new[] { followed, open, dismissed, deferred }) Assert.IsNull(retained.Meta["settled_at"]);
        await f.Command("set_follow_up", followed.Id, """{"on":false}""");
        Assert.IsNotNull(followed.Meta["settled_at"]);
        await f.Command("unsettle_session", followed.Id);
        Assert.IsNull(followed.Meta["settled_at"]);
        Assert.AreEqual("active", (string?)followed.Meta["settled_override"]);
    }

    [TestMethod]
    public async Task ColdStartRepairsOrphanedTurnsAndRecoversUnacceptedSteeringOnce()
    {
        await using var f = new SessionFixture();
        var thread = f.Add("orphan");
        var now = Wire.Now;
        void Record(string json) => thread.Records.Add(new JsonObject { ["ts"] = now, ["event"] = JsonNode.Parse(json) });
        Record("""{"type":"turn_started","turn_id":"t1"}""");
        Record("""{"type":"item_started","id":"cmd","content":{"kind":"command_execution","command":"build","status":"in_progress"}}""");
        Record("""{"type":"item_backgrounded","item_id":"cmd"}""");
        Record("""{"type":"steer_requested","request_id":"pending","text":"correct this"}""");
        thread.Extras = Data("""{"queue_held":true,"pending_steers":{"pending":{"id":9,"origin":"human","text":"correct this","attachments":[]}}}""");
        await f.Host.StartAsync();
        var timeline = f.Sessions.Timeline(thread);
        Assert.AreEqual("interrupted", timeline.Current?.Status);
        Assert.AreEqual("interrupted", (string?)timeline.Last("cmd")?.Content["status"]);
        Assert.IsNull(timeline.Last("pending"));
        Assert.AreEqual(1, thread.Extras["queue"]!.AsArray().Count);
        Assert.AreEqual(0, thread.Extras["pending_steers"]!.AsObject().Count);
        var count = thread.Records.Count;
        await f.Host.OnHostAsync(() => f.Sessions.Restore(thread));
        Assert.AreEqual(count, thread.Records.Count);
        Assert.AreEqual(1, thread.Extras["queue"]!.AsArray().Count);
    }
}
