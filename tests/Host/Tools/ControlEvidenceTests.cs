using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.SessionFixture;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Tests;

public sealed partial class ControlTests
{
    [TestMethod]
    public async Task PagesAndReviewUseScopedThreadActivityAndIdentifyUnattributedDirtyCheckouts()
    {
        await using var repository = new TemporaryCheckout();
        await repository.InitializeAsync();
        await File.AppendAllTextAsync(repository.FilePath("file.txt"), "change\n");
        await using var profile = new SessionFixture();
        var host = profile.Host;
        host.Settings["settlement_automation"] = "off";
        host.Projects.Add("other", new() { ["id"] = "other", ["name"] = "Other", ["root"] = repository.Root });
        const long day = 86_400_000;
        long now = Wire.Now;
        var lead = profile.Add("lead");
        AddTurn(lead, 1);
        var old = profile.Add("old");
        AddTurn(old, 1);
        foreach (var entry in old.Records) entry["ts"] = now - 2 * day;
        old.Meta["settled_override"] = "active";
        old.Meta["follow_up"] = new JsonObject { ["since"] = now / 1000, ["note"] = "Discuss" };
        var child = profile.Add("worker");
        child.Meta["parent_session_id"] = lead.Id;
        child.Meta["created_at"] = (now - 14 * day) / 1000;
        child.Meta["settled_at"] = (now - 14 * day) / 1000;
        var idle = profile.Add("idle");
        idle.Meta["created_at"] = (now - 3 * day) / 1000;
        var connection = new Connection(host);
        await host.StartAsync();
        using var client = await connection.Open(lead);
        var args = Data("""{"limit":1,"include_worktree":true,"active_before":0}""");
        args["active_before"] = now - day;
        var page = await client.Data("list_threads", args);
        Assert.AreEqual(2L, Number(page["total"]));
        var shown = Objects(page["threads"]).Single();
        Assert.AreEqual(old.Id, Text(shown["id"]));
        Assert.AreEqual("checkout", Text(shown["worktree"]?["kind"]));
        Assert.AreEqual(now - 2 * day, Number(shown["last_human_message_at"]));
        args["cursor"] = page.Required("next_cursor");
        var second = await client.Data("list_threads", args);
        Assert.AreEqual(idle.Id, Text(Objects(second["threads"]).Single()["id"]));
        Assert.IsNull(second["next_cursor"]);
        var marked = await client.Data("list_threads", new() { ["follow_up"] = true });
        Assert.AreEqual(old.Id, Text(Objects(marked["threads"]).Single()["id"]));
        var review = await client.Data("review_candidates", new() { ["scope"] = "host" });
        var pending = Objects(review["candidates"]).Single(row => Text(row["id"]) == old.Id);
        Assert.IsTrue(Flag(pending["manual_unsettle"]));
        Assert.AreEqual(2L, Number(pending["idle_days"]));
        Assert.Contains("Result 1", Text(pending["last_turn"]?["assistant_message"]) ?? "");
        Assert.Contains("follow_up", Strings(pending["settlement"]?["reasons"]));
        Assert.AreEqual(1L, Number(review["coverage"]?["without_enough_data"]));
        Assert.AreEqual("other", Text(Objects(review["unattributed_dirty_worktrees"]).Single()["project_id"]));
        var collapsed = Objects(review["collapsed"]).ToDictionary(r => r.Required("id"), r => r.Required("reason"));
        Assert.AreEqual("just_active", collapsed[lead.Id]);
        Assert.AreEqual("orchestrate_child", collapsed[child.Id]);
        var local = await client.Data("review_candidates");
        Assert.IsEmpty(Objects(local["unattributed_dirty_worktrees"]));
    }

    [TestMethod]
    public async Task FileHistoryAndAnchoredReadsRetainUnicodeAndSkipDifferentFiles()
    {
        await using var profile = new SessionFixture();
        var caller = profile.Add("lead");
        var thread = profile.Add("edit");
        AddTurn(thread, 1);
        var changes = new JsonArray();
        foreach (string name in new[] { "src/file.cs", "src/other.cs", Path.Join(profile.Project, "src", "file.cs") })
            changes.Add(new JsonObject { ["path"] = name, ["kind"] = "update", ["diff"] = "modified " + new string('改', 3000) });
        thread.Records.Add(new()
        {
            ["ts"] = Wire.Now, ["event"] = new JsonObject
            {
                ["type"] = "item_completed", ["id"] = "patch",
                ["content"] = new JsonObject { ["kind"] = "file_change", ["changes"] = changes, ["status"] = "completed" }
            }
        });
        var connection = new Connection(profile.Host);
        await profile.Host.StartAsync();
        using var client = await connection.Open(caller);
        var edits = await client.Data("file_history", new() { ["thread_id"] = thread.Id, ["path"] = "src/file.cs" });
        Assert.AreEqual(profile.Project, Text(edits["project_root"]));
        var rows = Objects(edits["edits"]).ToArray();
        Assert.HasCount(2, rows);
        Assert.IsTrue(rows.All(edit => Text(edit["anchor"]) == "edit#5" && !edit.Required("diff_head").Contains('�')));
        Assert.DoesNotContain("other.cs", edits.ToJsonString());
        var entries = await client.Data("read", new() { ["from"] = "edit#0", ["to"] = "edit#4" });
        Assert.IsTrue(Objects(entries["entries"]).Any(item => Text(item["anchor"]) == "edit#0"));
        Assert.IsFalse(Objects(entries["entries"]).Any(item => Text(item["anchor"]) == "edit#5"));
        var search = await client.Data("search", new() { ["query"] = "file.cs", ["kinds"] = new JsonArray("file_change") });
        Assert.AreEqual("edit#5", Text(Objects(search["hits"]).Single()["anchor"]));
        var hidden = await client.Data("search", new() { ["query"] = "modified" });
        Assert.AreEqual(0L, Number(hidden["total"]));
    }

    [TestMethod]
    public async Task InstalledNativeDuplicatesStayHiddenUnderAnAcpGrant()
    {
        await using var profile = new SessionFixture();
        var caller = profile.Add("lead");
        profile.Host.Settings["control"] = Data("""
            {"enabled":true,"agents":{"type":"only","content":[{"profile_id":"acp","acp_agents":["codex-acp","approved"]}]}}
            """);
        profile.Host.Settings["acp_agents"] = Data("""
            {"codex-acp":{"name":"Native equivalent"},"approved":{"name":"Approved"},"other":{"name":"Other"}}
            """);
        var connection = new Connection(profile.Host);
        await profile.Host.StartAsync();
        using var client = await connection.Open(caller);
        var response = await client.Data("list_providers");
        var provider = Objects(response["providers"]).Single();
        Assert.AreEqual("acp", Text(provider["kind"]));
        Assert.AreEqual("approved", Text(Objects(provider["acp_agents"]).Single()["id"]));
    }
}
