using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class PullRequestLinkTests
{
    [TestMethod]
    public async Task ResolvesNamesAndUrlsWithoutConfusingForgeMountsAndNestedProjects()
    {
        await using var repo = new TemporaryCheckout();
        repo.Host.Settings["source_control"] = new JsonObject
        {
            ["hosts"] = new JsonObject
            {
                ["review.example.test/git"] = new JsonObject { ["kind"] = "forgejo" },
                ["review.example.test:8443"] = new JsonObject { ["kind"] = "gitlab" }
            }
        };
        foreach (var url in new[]
        {
            "https://github.com/owner/repo/pull/10",
            "https://github.com/owner/pull/pull/10",
            "https://gitlab.com/group/merge_requests/repo/-/merge_requests/10",
            "https://review.example.test:8443/a/b/c/-/merge_requests/10",
            "https://review.example.test/git/group/pkg/pulls/10",
            "https://gitea.com/owner/repo/pulls/10",
            "https://bitbucket.org/owner/repo/pull-requests/10",
            "https://dev.azure.com/org/project%20name/_git/my%20repo/pullrequest/10"
        })
        {
            var target = await repo.Host.Git!.ResolvePullRequestAsync(repo.Session, new() { ["url"] = url + "?tab=file" }, CancellationToken.None);
            Assert.AreEqual(url, (string?)target["url"]);
            var named = await repo.Host.Git.ResolvePullRequestAsync(repo.Session, target["key"]!.AsObject(), CancellationToken.None);
            Assert.IsTrue(JsonNode.DeepEquals(target, named));
        }
        Assert.Throws<ProtocolException>(() => ForgeHosts.Normalize("github.example.test/sub", "github"));
        Assert.Throws<ProtocolException>(() => ForgeHosts.Normalize("gitlab.example.test:99999", "gitlab"));
        Assert.AreEqual("dev.azure.com/org", ForgeHosts.Normalize("ORG.visualstudio.com", "azure"));
        Assert.AreEqual("dev.azure.com/org", ForgeHosts.Normalize("https://dev.azure.com/ORG/project/_git/foo", "azure"));
        Assert.AreEqual("dev.azure.com/org", ForgeHosts.Normalize("https://ORG.visualstudio.com/defaultcollection/foo", "azure"));
        var hosts = new ForgeHosts(repo.Host.Settings);
        foreach (var invalid in new[]
        {
            "https://github.com/owner/repo/issues/33",
            "https://github.com/owner/repo/pull/0",
            "https://gitlab.com@other.test/org/repo/-/merge_requests/7",
            "https://dev.azure.com/org/project%2Fwrong/_git/repo/pullrequest/10",
            "https://dev.azure.com/org/repo/_git/repo/commit/10"
        }) Assert.Throws<ProtocolException>(() => hosts.ParseUrl(invalid));
    }

    [TestMethod]
    public async Task NumberUsesTheProjectUpstreamAndDuplicateLinksPreserveTheOriginalSource()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        async Task<string> Refused(string reference)
            => (await Assert.ThrowsAsync<ProtocolException>(() => repo.Command("link_pull_request", new() { ["reference"] = reference }))).Code;
        Assert.AreEqual("pull_request_invalid_reference", await Refused("0"));
        Assert.AreEqual("pull_request_invalid_reference", await Refused("##2"));
        Assert.AreEqual("pull_request_unknown_host", await Refused("https://review.example.test/org/repo/pull/3"));
        Assert.AreEqual("pull_request_no_repository", await Refused("#7"));
        await repo.Git("remote", "add", "origin", "https://github.com/example-fork/repo.git");
        await repo.Git("remote", "add", "upstream", "git@github.com:Example/Repo.git");
        repo.Session.Meta["pull_requests"] = new JsonArray(new JsonObject { ["source"] = "created" });
        var first = await repo.Command("link_pull_request", new() { ["reference"] = "#7", ["source"] = "agent" });
        Assert.AreEqual("example/repo", (string?)first["content"]?["key"]?["repository"]);
        Assert.IsFalse((bool)first["content"]!["already_linked"]!);
        var again = await repo.Command("link_pull_request", new() { ["reference"] = "https://github.com/EXAMPLE/Repo/pull/7" });
        Assert.IsTrue((bool)again["content"]!["already_linked"]!);
        Assert.AreEqual("agent", (string?)PullRequestLinks.Visible(repo.Session).Single()["source"]);
        repo.Session.Meta["native_subagent"] = new JsonObject();
        Assert.AreEqual("pull_request_failed", await Refused("8"));
    }

    [TestMethod]
    public async Task NativeAndDerivedGroupsUnlinkAndExplicitlyRestoreDismissedStackMembers()
    {
        await using var repo = new TemporaryCheckout();
        var key = new PullKey("github.com", "org/repo", 1);
        foreach (var number in Enumerable.Range(1, 4))
        {
            var item = key with { Number = (ulong)number };
            PullRequestLinks.Add(repo.Session, item, item.Page("github"), number == 2 ? "stack" : "manual", true);
            PullRequestLinks.Find(repo.Session, item)!["snapshot"] = new JsonObject
            {
                ["base_branch"] = "b" + (number - 1), ["head_branch"] = "b" + number
            };
        }
        var stack = new JsonObject
        {
            ["number"] = 10, ["id"] = "native-stack", ["base"] = "b0",
            ["layers"] = new JsonArray(new JsonObject { ["number"] = 1 }, new JsonObject { ["number"] = 2 })
        };
        PullRequestLinks.Find(repo.Session, key)!["stack"] = new JsonObject { ["status"] = "native", ["stack"] = stack };
        var groups = repo.Host.Git!.PullRequestGroups(repo.Session);
        Assert.AreEqual(2, groups.Count);
        Assert.AreEqual(2, groups.Single(item => (string?)item!["kind"] == "native")!["keys"]!.AsArray().Count);
        Assert.AreEqual(2, groups.Single(item => (string?)item!["kind"] == "derived")!["keys"]!.AsArray().Count);
        var second = key with { Number = 2 };
        await repo.Command("unlink_pull_request", new() { ["key"] = second.ToJson() });
        Assert.IsFalse(PullRequestLinks.Add(repo.Session, second, second.Page("github"), "stack", false));
        Assert.IsNull(PullRequestLinks.Find(repo.Session, second));
        await repo.Command("link_pull_request", new() { ["reference"] = second.Page("github") });
        Assert.AreEqual("manual", (string?)PullRequestLinks.Find(repo.Session, second)!["source"]);
    }

    [TestMethod]
    public async Task WatchRefusesSettledOrArchivedThreadsAndAcknowledgesOnlyTheDeliveredPrefix()
    {
        await using var repo = new TemporaryCheckout();
        var key = new PullKey("github.com", "org/repo", 12);
        Task<JsonObject> Watch(bool enabled) => repo.Command("watch_pull_request",
            new() { ["key"] = key.ToJson(), ["watching"] = enabled, ["source"] = "agent" });
        foreach (var field in new[] { "parent_session_id", "settled_at", "archived_at" })
        {
            repo.Session.Meta[field] = "1";
            Assert.AreEqual("pull_request_watch_refused", (await Assert.ThrowsAsync<ProtocolException>(() => Watch(true))).Code);
            repo.Session.Meta.Remove(field);
            Assert.IsNull(PullRequestLinks.Find(repo.Session, key));
        }
        await Watch(true);
        var link = PullRequestLinks.Find(repo.Session, key)!;
        var watch = link["watch"]!.AsObject();
        await repo.Command("set_pull_request_watches_paused", new() { ["paused"] = true });
        watch["pending_wake"] = new JsonObject { ["id"] = "first", ["text"] = "initial\n\nlate", ["last"] = true };
        repo.Host.Git!.AcknowledgeWake(repo.Session, "first", key.ToJson(), "initial");
        var remaining = watch["pending_wake"]!.AsObject();
        Assert.AreEqual("late", (string?)remaining["text"]);
        Assert.AreNotEqual("first", remaining.Required("id"));
        repo.Host.Git.AcknowledgeWake(repo.Session, "first", key.ToJson(), "late");
        Assert.IsNotNull(link["watch"]);
        repo.Host.Git.AcknowledgeWake(repo.Session, remaining.Required("id"), key.ToJson(), "late");
        Assert.IsNull(link["watch"]);
        await Watch(true);
        await Watch(false);
        Assert.IsNull(link["watch"]);
        link["snapshot"] = new JsonObject { ["state"] = "merged" };
        await Assert.ThrowsAsync<ProtocolException>(() => Watch(true));
    }
}
