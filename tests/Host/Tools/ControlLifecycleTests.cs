using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.SessionFixture;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Tests;

public sealed partial class ControlTests
{
    [TestMethod]
    public async Task ARepeatedBatchForksAtANativeCheckpointOnceAndDropsOnlyTheRequestedQueueItem()
    {
        await using var profile = new SessionFixture();
        var lead = profile.Add("lead");
        var work = profile.Add("work");
        work.Meta["resume_cursor"] = Data("""{"thread_id":"current"}""");
        AddTurn(work, 1);
        AddTurn(work, 2);
        var connection = new Connection(profile.Host);
        await profile.Host.StartAsync();
        using var client = await connection.Open(lead);
        var batch = Data("""
            {"request_id":"native-forks","changes":[
                {"thread_id":"work","op":{"set_model":{"model":"editor"}}},
                {"thread_id":"work","op":{"set_option":{"id":"reasoningEffort","value":"high"}}},
                {"thread_id":"work","op":{"fork_at":{"turn":0}}},
                {"thread_id":"work","op":"fork"},
                {"thread_id":"work","op":{"fork_at":{"turn":9}}}
            ]}
            """);
        var receipt = await client.Data("control_thread", batch);
        var replies = Objects(receipt["results"]).ToArray();
        Assert.HasCount(5, replies);
        Assert.IsTrue(replies[..4].All(r => Text(r["outcome"]) == "applied"), receipt.ToJsonString());
        Assert.AreEqual("skipped", Text(replies[4]["outcome"]));
        Assert.IsTrue(JsonNode.DeepEquals(receipt, await client.Data("control_thread", batch)));
        await profile.Host.OnHostAsync(() =>
        {
            Assert.HasCount(4, profile.Host.Sessions);
            Assert.AreEqual("editor", Text(work.Meta["model"]));
            Assert.AreEqual("high", Text(Objects(work.Meta["option_selections"]).Single(r =>
                Text(r["id"]) == "reasoningEffort")["value"]));
            var partial = profile.Host.Session(replies[2].Required("new_thread_id"));
            var tail = profile.Host.Session(replies[3].Required("new_thread_id"));
            Assert.AreEqual("c2", Text(partial.Meta["pending_fork"]?["before"]?["checkpoint_id"]));
            Assert.AreEqual("tail", Text(tail.Meta["pending_fork"]));
            Assert.HasCount(1, profile.Sessions.Timeline(partial).Turns);
            Assert.HasCount(2, profile.Sessions.Timeline(tail).Turns);
        });
        foreach (var text in new[] { "First", "Second" })
            await client.Data("send_message", new()
            {
                ["thread_ids"] = new JsonArray("work"), ["text"] = text,
                ["mode"] = new JsonObject { ["schedule"] = new JsonObject { ["at"] = Wire.Now / 1000 + 7200 } }
            });
        var message = await profile.Host.OnHostAsync(() => Number(work.Extras["queue"]?[0]?["id"]));
        var drop = Data("""{"changes":[{"thread_id":"work","op":{"drop_queued":{"id":0}}}]}""");
        drop["changes"]![0]!["op"]!["drop_queued"]!["id"] = message;
        Assert.AreEqual("applied", Text((await client.Data("control_thread", drop))["results"]?[0]?["outcome"]));
        Assert.AreEqual("Second", await profile.Host.OnHostAsync(() => Text(Objects(work.Extras["queue"]).Single()["text"])));
    }

    [TestMethod]
    public async Task RewindUsesLocalJournalFilesAndWaitsForTheRecordedOutcome()
    {
        await using var profile = new SessionFixture();
        var caller = profile.Add("lead");
        var target = profile.Add("work", "antigravity");
        AddTurn(target, 1);
        AddTurn(target, 2);
        string path = Path.Join(profile.Project, "journal.txt");
        await File.WriteAllTextAsync(path, "after");
        var journal = new Tcode.Host.Providers.AntigravityJournal(profile.Host.DataDirectory, target.Id);
        await journal.RecordAsync("c1", path, "before", "after", true);
        var connection = new Connection(profile.Host);
        await profile.Host.StartAsync();
        using var client = await connection.Open(caller);
        var restore = Data("""{"thread_id":"work","turn":0,"mode":"files_and_conversation"}""");
        var result = await client.Data("rewind", restore);
        Assert.AreEqual("completed", Text(result["status"]));
        Assert.AreEqual("files_and_conversation", Text(result["restored"]));
        Assert.AreEqual("Prompt 1", Text(result["restored_prompt"]));
        Assert.AreEqual("before", await File.ReadAllTextAsync(path));
        var log = await profile.Query("control_activity", """{"filter":{"action":"rewind"}}""");
        Assert.AreEqual(target.Id, Text(Objects(log["entries"]).Single()["target_thread_id"]));
        Assert.IsTrue(Flag((await client.Call("rewind", restore))["isError"]));
    }

    [TestMethod]
    public async Task OrganizingAndRemovingADisposableThreadLeavesTheLeadAndCheckoutIntact()
    {
        await using var profile = new SessionFixture();
        var lead = profile.Add("lead");
        var parent = profile.Add("work");
        var child = profile.Add("worker");
        child.Meta["parent_session_id"] = parent.Id;
        child.Meta["settled_at"] = Wire.Now / 1000;
        string file = Path.Join(profile.Project, "kept");
        await File.WriteAllTextAsync(file, "file");
        AddTurn(parent, 1);
        var connection = new Connection(profile.Host);
        await profile.Host.StartAsync();
        using var client = await connection.Open(lead);
        async Task Change(JsonNode operation)
        {
            var receipt = await client.Data("update_threads", new()
            {
                ["changes"] = new JsonArray(new JsonObject { ["thread_id"] = "work", ["op"] = operation })
            });
            Assert.AreEqual("applied", Text(receipt["results"]?[0]?["outcome"]), receipt.ToJsonString());
        }
        foreach (string op in new[] { "pin", "unpin", "mark_read", "mark_unread" }) await Change(op);
        foreach (string op in new[] { "keep", "park", "follow_up" })
        {
            await Change(new JsonObject { [op] = new JsonObject { ["on"] = true } });
            var status = await client.Data("get_thread", new() { ["thread_id"] = parent.Id });
            Assert.Contains(op == "park" ? "parked" : op, Strings(status["settlement"]?["reasons"]));
            await Change(new JsonObject { [op] = new JsonObject { ["on"] = false } });
        }
        foreach (string op in new[] { "settle", "unsettle", "archive", "unarchive" }) await Change(op);
        var deletion = new JsonObject { ["thread_ids"] = new JsonArray(parent.Id), ["dry_run"] = true };
        var dry = await client.Data("delete_threads", deletion);
        Assert.AreEqual("would_apply", Text(dry["results"]?[0]?["outcome"]));
        Assert.Contains("1 descendant", Text(dry["results"]?[0]?["side_effects"]?[0]) ?? "");
        Assert.HasCount(3, profile.Host.Sessions);
        deletion["dry_run"] = false;
        Assert.AreEqual("applied", Text((await client.Data("delete_threads", deletion))["results"]?[0]?["outcome"]));
        Assert.AreEqual(lead.Id, profile.Host.Sessions.Keys.Single());
        Assert.AreEqual("file", await File.ReadAllTextAsync(file));
    }
}
