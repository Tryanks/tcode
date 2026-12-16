using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ReviewIntegrationTests
{
    private static readonly PullKey Key = new("github.com", "org/project", 18);

    private static void Disable(TemporaryCheckout repo)
    {
        repo.Host.Settings["source_control"] = new JsonObject
        {
            ["hosts"] = new JsonObject { ["github.com"] = new JsonObject { ["kind"] = "github", ["enabled"] = false } }
        };
    }

    [TestMethod]
    public async Task DisabledForgeAppliesToReadsDraftChangesAndWritesWithoutDroppingUserContent()
    {
        await using var repo = new TemporaryCheckout();
        Disable(repo);
        var args = new JsonObject { ["session_id"] = repo.Session.Id, ["key"] = Key.ToJson(), ["read"] = Wire.Tag("conversation") };
        Task<JsonObject> Query() => repo.Host.InvokeAsync(HostPeer.Local, "query", "pull_request", args);
        Assert.AreEqual("pull_request_not_linked", (await Assert.ThrowsAsync<ProtocolException>(Query)).Code);
        await repo.Command("link_pull_request", new() { ["reference"] = Key.Page("github") });
        Assert.AreEqual("pull_request_host_disabled", (await Assert.ThrowsAsync<ProtocolException>(Query)).Code);
        var error = await Assert.ThrowsAsync<ProtocolException>(() => repo.Command("edit_pull_request_review_draft", new()
        {
            ["key"] = Key.ToJson(), ["edit"] = Wire.Tag("set_body", new JsonObject { ["body"] = "Draft" })
        }));
        Assert.AreEqual("pull_request_host_disabled", error.Code);
        var response = await repo.Command("run_pull_request_action", new()
        {
            ["key"] = Key.ToJson(), ["action"] = Wire.Tag("comment", new JsonObject { ["body"] = "Must not post" })
        });
        Assert.AreEqual("rejected", (string?)response["content"]?["type"]);
        Assert.AreEqual("host_disabled", (string?)response["content"]?["content"]?["type"]);
        var denied = await repo.Command("run_pull_request_action", new()
        {
            ["key"] = Key.ToJson(), ["action"] = Wire.Tag("merge", new JsonObject { ["method"] = "merge", ["head"] = "outdated" })
        });
        Assert.AreEqual("stack_unknown", (string?)denied["content"]?["content"]?["type"]);
        Assert.IsNull(repo.Session.Meta["pull_request_reviews"]);
    }

    [TestMethod]
    public async Task RestartOfAnExpiredAdoptedMergeChecksTheTargetBeforeAcceptingALateResult()
    {
        await using var repo = new TemporaryCheckout();
        Disable(repo);
        PullRequestLinks.Add(repo.Session, Key, Key.Page("github"), "manual", true);
        var stack = new JsonObject
        {
            ["id"] = "id", ["number"] = 5, ["base"] = "main",
            ["layers"] = new JsonArray(new JsonObject { ["number"] = Key.Number })
        };
        PullRequestLinks.Find(repo.Session, Key)!["stack"] = new JsonObject { ["status"] = "native", ["stack"] = stack };
        var persisted = new JsonObject
        {
            ["host"] = Key.Host, ["repository"] = Key.Repository, ["stack"] = 5, ["started_at"] = Wire.Now / 1000 - 301,
            ["kind"] = Wire.Tag("merging", new JsonObject
            {
                ["id"] = "adopted", ["target"] = Key.Number, ["layers"] = new JsonArray(Key.Number), ["adopted"] = true
            })
        };
        repo.Session.Meta["pull_request_operations"] = new JsonArray(persisted);
        repo.Session.Meta = JsonNode.Parse(repo.Session.Meta.ToJsonString())!.AsObject();
        var second = new SessionState("other") { Meta = repo.Session.Meta.DeepClone().AsObject() };
        repo.Host.Sessions[second.Id] = second;
        var notices = new List<JsonObject>();
        repo.Host.Topic("runtime_events", static _ => (JsonObject?)null);
        var subscription = repo.Host.Subscribe(new(HostPeer.Local, "runtime_events", new(), CancellationToken.None), notices.Add);
        await repo.Host.StartAsync();
        await repo.Host.OnHostAsync(() =>
        {
            JsonObject? Current(SessionState session) =>
                session.Meta["pull_request_operations"]!.AsArray().SingleOrDefault()?["kind"]?.AsObject();
            Assert.AreEqual("merge_unconfirmed", Current(repo.Session)?.Required("type"));
            Assert.IsFalse((bool)Current(second)!["content"]!["checked"]!);
            repo.Module.ReconcileStacks(Key with { Number = 17 }, "merged");
            Assert.IsNotNull(Current(repo.Session));
            repo.Module.ReconcileStacks(Key, "open");
            Assert.IsTrue((bool)Current(repo.Session)!["content"]!["checked"]!);
            repo.Module.ReconcileStacks(Key, "merged");
            repo.Module.ReconcileStacks(Key, "merged");
            Assert.IsNull(Current(repo.Session));
            Assert.IsNull(Current(second));
            subscription.Dispose();
        });
        var events = notices.Select(item => item["content"]!["content"]!["content"]!.AsObject()).ToList();
        Assert.AreEqual(2, events.Count);
        Assert.AreEqual("merge_unconfirmed", (string?)events[0]["result"]?["type"]);
        Assert.IsTrue((bool)events[1]["late"]!);
        Assert.AreEqual("applied", (string?)events[1]["result"]?["type"]);
    }

    [TestMethod]
    public async Task RepeatedReadFailurePersistsOneFinalWakeAndPausingDefersIt()
    {
        await using var repo = new TemporaryCheckout();
        Disable(repo);
        await repo.Command("watch_pull_request", new() { ["key"] = Key.ToJson(), ["source"] = "agent", ["watching"] = true });
        var link = PullRequestLinks.Find(repo.Session, Key)!;
        Task Sync(SourceControlModule.PullPass pass = SourceControlModule.PullPass.Watches) =>
            repo.Host.OnHostAsync(() => repo.Module.SyncPullsAsync(pass, CancellationToken.None));
        for (int n = 0; n < 7; ++n)
        {
            await Sync();
            await Sync(SourceControlModule.PullPass.Status);
        }
        Assert.AreEqual("host_disabled", (string?)link["sync_error"]?["reason"]);
        Assert.IsNull(link["watch"]?["pending_wake"]);
        await repo.Command("set_pull_request_watches_paused", new() { ["paused"] = true });
        await Sync();
        Assert.IsNull(link["watch"]?["pending_wake"]);
        await repo.Command("set_pull_request_watches_paused", new() { ["paused"] = false });
        await Sync();
        var pending = link["watch"]!["pending_wake"]!.AsObject();
        Assert.IsTrue((bool)pending["last"]!);
        await Sync();
        Assert.AreEqual(pending.ToJsonString(), link["watch"]!["pending_wake"]!.ToJsonString());
        repo.Module.AcknowledgeWake(repo.Session, pending.Required("id"), Key.ToJson(), pending.Required("text"));
        Assert.IsNull(link["watch"]);
    }
}
