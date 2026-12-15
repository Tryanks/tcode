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
    public async Task ControlFiltersModelsPerAccountAndViewerSnapshotsOmitAccountCatalogs()
    {
        await using var profile = new SessionFixture();
        var caller = profile.Add("lead");
        var host = profile.Host;
        host.Settings["control"] = Data("""
            {"enabled":true,"agents":{"type":"only","content":[
                {"profile_id":"codex","models":{"type":"only","content":["home"]}},
                {"profile_id":"work","models":{"type":"only","content":["travel","local"]}}
            ]}}
            """);
        host.Settings["profiles"] = Data("""
            {"work":{"kind":"codex","custom_models":["local","not-shared"],"hidden_models":["other"]}}
            """);
        await File.WriteAllTextAsync(Path.Combine(host.DataDirectory, "models-codex.json"),
            """[{"id":"home"},{"id":"travel","display_name":"Home travel"}]""");
        await File.WriteAllTextAsync(Path.Combine(host.DataDirectory, "models-profile-776f726b.json"),
            """[{"id":"travel","display_name":"Work travel"},{"id":"private"}]""");
        host.Register(new ProviderModule());
        var connection = new Connection(host);
        await host.StartAsync();
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(10));
        async Task<JsonObject> State(HostPeer peer) =>
            (await host.InvokeAsync(peer, "subscribe", "providers", new(), timeout.Token))["content"]!.AsObject();
        while (true)
        {
            var state = await State(new("full", DeviceId: "tablet"));
            if (state["profile_model_catalogs"]?["work"] is JsonArray && state["model_catalogs"]?["codex"] is JsonArray) break;
            await Task.Delay(10, timeout.Token);
        }
        Assert.IsEmpty((await State(new("viewer", ViewOnly: true)))["profile_model_catalogs"]!.AsObject());
        using var client = await connection.Open(caller);
        var provider = Objects((await client.Data("list_providers"))["providers"]).Single();
        var models = Objects(provider["models"]).ToDictionary(row => Text(row["id"])!);
        CollectionAssert.AreEquivalent(new[] { "home", "travel", "local" }, models.Keys.ToArray());
        Assert.AreEqual("Work travel", Text(models["travel"]["display_name"]));
        var work = Objects(provider["profiles"]).Single(p => Text(p["id"]) == "work");
        Assert.AreEqual("local", Strings(work["custom_models"]).Single());
        Assert.IsEmpty(Strings(work["hidden_models"]).ToArray());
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

    [TestMethod]
    public async Task TargetedGitOperationsRespectDirtyTreesAndPublishPullAndMergeTheExpectedRevision()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        var origin = Path.Join(repo.Home.FullName, "origin.git");
        await repo.Git("init", "--bare", "--initial-branch=main", origin);
        await repo.Git("remote", "add", "origin", origin);
        await repo.Git("branch", "other");
        var caller = new SessionState("lead");
        caller.Meta["cwd"] = repo.Data;
        caller.Meta["provider"] = "codex";
        caller.Meta["project_id"] = "project";
        repo.Host.Sessions.Add(caller.Id, caller);
        var connection = new Connection(repo.Host);
        await repo.Host.StartAsync();
        using var client = await connection.Open(caller);
        async Task Run(JsonNode op, string expected = "applied")
        {
            var result = await client.Data("git", new() { ["thread_id"] = repo.Session.Id, ["op"] = op });
            Assert.AreEqual(expected, Text(result["outcome"]), result.ToJsonString());
        }
        static JsonObject Checkout(string branch) => new() { ["checkout_branch"] = new JsonObject { ["branch"] = branch } };
        await Run("publish_branch");
        await File.WriteAllTextAsync(repo.FilePath("file.txt"), "change\n");
        await Run(Checkout("other"), "failed");
        Assert.AreEqual("main", await repo.Git("branch", "--show-current"));
        await Run(Data("""{"commit_push":{"message":"Published on main"}}"""));
        var published = await repo.Git("rev-parse", "HEAD");
        Assert.AreEqual(published, await repo.Git("--git-dir", origin, "rev-parse", "main"));
        await Run(Checkout("other"));
        Assert.AreEqual("other", await repo.Git("branch", "--show-current"));
        await Run(Checkout("main"));
        var peer = Path.Join(repo.Home.FullName, "peer");
        await repo.Git("clone", "--quiet", origin, peer);
        await repo.Git("-C", peer, "-c", "user.name=Peer", "-c", "user.email=peer@example.invalid",
            "-c", "commit.gpgsign=false", "commit", "--allow-empty", "-m", "From peer");
        await repo.Git("-C", peer, "push");
        await repo.Git("fetch", "--quiet", "origin");
        await Run("pull");
        Assert.AreEqual(await repo.Git("-C", peer, "rev-parse", "HEAD"), await repo.Git("rev-parse", "HEAD"));
        var source = await repo.Host.OnHostAsync(() => repo.Module.CreateWorktreeAsync(repo.Session, null, CancellationToken.None));
        var tree = source.Required("path");
        await File.WriteAllTextAsync(Path.Join(tree, "change.txt"), "source\n");
        await Run("merge_worktree", "failed");
        await Run(Data("""{"commit":{"message":"Source change"}}"""));
        var revision = await repo.Git("-C", tree, "rev-parse", "HEAD");
        await Run("merge_worktree");
        Assert.AreEqual(revision, await repo.Git("rev-parse", "HEAD"));
        Assert.AreEqual("source\n", await File.ReadAllTextAsync(repo.FilePath("change.txt")));
        await Run("publish_branch");
        await File.WriteAllTextAsync(Path.Join(tree, "change.txt"), "second\n");
        await Run(Data("""{"commit":{"message":"More work"}}"""));
        await Run("push");
        var branch = await repo.Git("-C", tree, "branch", "--show-current");
        Assert.AreEqual(await repo.Git("-C", tree, "rev-parse", "HEAD"), await repo.Git("--git-dir", origin, "rev-parse", branch));
        Assert.AreEqual(revision, await repo.Git("rev-parse", "HEAD"));
        Assert.AreEqual(repo.Data, caller.Cwd);
    }
}
