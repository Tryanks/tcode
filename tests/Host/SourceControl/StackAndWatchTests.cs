using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Forges;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class StackAndWatchTests
{
    private static async Task<(string Remote, RebaseLayer[] Layers)> StackAsync(TemporaryCheckout repo, bool conflict)
    {
        await repo.InitializeAsync();
        var remote = Path.Combine(repo.Home.FullName, "stack.git");
        await repo.Git("init", "--bare", remote);
        await repo.Git("remote", "add", "origin", remote);
        var layers = new List<RebaseLayer>();
        foreach (var branch in new[] { "one", "two", "three" })
        {
            await repo.Git("checkout", "-b", branch);
            await File.WriteAllTextAsync(repo.FilePath(branch), branch);
            await repo.Git("add", branch);
            await repo.Git("commit", "-m", branch);
            layers.Add(new RebaseLayer(layers.Count + 1, branch, await repo.Git("rev-parse", "HEAD")));
        }
        await repo.Git("checkout", "main");
        var filename = conflict ? "two" : "another";
        await File.WriteAllTextAsync(repo.FilePath(filename), "on main");
        await repo.Git("add", filename);
        await repo.Git("commit", "-m", "Advance main");
        await repo.Git("push", "origin", "main", "one", "two", "three");
        return (remote, layers.ToArray());
    }

    [TestMethod]
    public async Task StackRebaseUsesExpectedRemoteHeadsAndLeavesTheOriginalCheckoutAlone()
    {
        await using var repo = new TemporaryCheckout();
        var (remote, layers) = await StackAsync(repo, false);
        var plan = new StackRebase(remote, "main", layers, new("Tcode Tests", "tests@example.invalid"));
        var progress = new List<string>();
        var result = await plan.RunAsync((_, step) => progress.Add(step.Required("type")), CancellationToken.None);
        Assert.AreEqual("rebased", (string?)result["type"], result.ToJsonString());
        Assert.AreEqual(3, result["content"]!["pushed"]!.AsArray().Count);
        CollectionAssert.AreEqual(Enumerable.Repeat(new[] { "rebasing", "pushing", "pushed" }, 3).SelectMany(item => item).ToList(), progress);
        Assert.AreEqual("main", await repo.Git("branch", "--show-current"));
        Assert.AreEqual("", await repo.Git("status", "--porcelain"));
        await repo.Git("fetch", "origin");
        Assert.AreEqual(await repo.Git("rev-parse", "main"), await repo.Git("rev-parse", "origin/one^"));
        Assert.AreEqual(await repo.Git("rev-parse", "origin/one"), await repo.Git("rev-parse", "origin/two^"));
        Assert.AreEqual(await repo.Git("rev-parse", "origin/two"), await repo.Git("rev-parse", "origin/three^"));
        var stale = await plan.RunAsync((_, _) => { }, CancellationToken.None);
        Assert.AreEqual("lease_refused", (string?)stale["content"]?["reason"]?["type"]);
        Assert.AreEqual(2, stale["content"]!["untouched"]!.AsArray().Count);
    }

    [TestMethod]
    public async Task AConflictOrStopLeavesUpperLayersUntouched()
    {
        await using var repo = new TemporaryCheckout();
        var (remote, layers) = await StackAsync(repo, true);
        var plan = new StackRebase(remote, "main", layers, new("Tcode Tests", "tests@example.invalid"));
        var result = await plan.RunAsync((_, _) => { }, CancellationToken.None);
        Assert.AreEqual("conflict", (string?)result["content"]?["reason"]?["type"], result.ToJsonString());
        Assert.AreEqual(2L, (long)result["content"]!["failed"]!);
        Assert.AreEqual(1L, (long)result["content"]!["pushed"]!.AsArray().Single()!);
        Assert.AreEqual(3L, (long)result["content"]!["untouched"]!.AsArray().Single()!);
        await repo.Git("fetch", "origin");
        var first = await repo.Git("rev-parse", "origin/one");
        Assert.AreNotEqual(layers[0].Head, first);
        layers[0] = layers[0] with { Head = first };
        using var stop = new CancellationTokenSource();
        var interrupted = await plan.RunAsync((index, step) =>
        {
            if (index == 1 && step.Required("type") == "rebasing") stop.Cancel();
        }, stop.Token);
        Assert.AreEqual("stopped", (string?)interrupted["content"]?["reason"]?["type"]);
        await repo.Git("fetch", "origin");
        foreach (var layer in layers) Assert.AreEqual(layer.Head, await repo.Git("rev-parse", "origin/" + layer.Branch));
    }

    [TestMethod]
    public async Task AChangedRemoteAfterFetchIsProtectedByThePushLease()
    {
        await using var repo = new TemporaryCheckout();
        var (remote, layers) = await StackAsync(repo, false);
        var plan = new StackRebase(remote, "main", layers, new("Tcode Tests", "tests@example.invalid"));
        var moved = await repo.Git("rev-parse", "main");
        var result = await plan.RunAsync((index, step) =>
        {
            if (index != 0 || step.Required("type") != "pushing") return;
            repo.Git("-C", remote, "update-ref", "refs/heads/one", moved, layers[0].Head).GetAwaiter().GetResult();
        }, CancellationToken.None);
        Assert.AreEqual("lease_refused", (string?)result["content"]?["reason"]?["type"], result.ToJsonString());
        await repo.Git("fetch", "origin");
        Assert.AreEqual(moved, await repo.Git("rev-parse", "origin/one"));
        Assert.AreEqual(layers[1].Head, await repo.Git("rev-parse", "origin/two"));
        Assert.AreEqual(layers[2].Head, await repo.Git("rev-parse", "origin/three"));
        Assert.AreEqual("", await repo.Git("status", "--porcelain"));
    }

    [TestMethod]
    public void StackScopeValidatesEveryUnmergedPredecessorAndEveryHeadBeforeWriting()
    {
        var first = new JsonObject { ["number"] = 3, ["state"] = "open", ["head"] = "first", ["push"] = "denied" };
        var second = new JsonObject { ["number"] = 4, ["state"] = "open", ["head"] = "second", ["push"] = "write" };
        var state = new JsonObject { ["stack"] = 2, ["layers"] = new JsonArray(
            new JsonObject { ["number"] = 1, ["state"] = "merged" }, first, second) };
        var args = new JsonObject { ["stack"] = 2, ["heads"] = new JsonArray(first.DeepClone(), second.DeepClone()) };
        string? Rejected(ulong? target = 4) => (string?)GitHubForge.ValidateLayerHeads(state, args, target, out _)?["content"]?["type"];
        Assert.IsNull(Rejected());
        Assert.AreEqual("no_push_access", Rejected(null));
        first["draft"] = true;
        Assert.AreEqual("layer_draft", Rejected());
        first["draft"] = false;
        first["head"] = "moved";
        Assert.AreEqual("layer_changed", Rejected());
        first["head"] = "first";
        first["state"] = "closed";
        Assert.AreEqual("layer_not_open", Rejected());
        Assert.AreEqual("stack_changed", Rejected(5));
        var queued = GitHubForge.MergeOutcome(new JsonObject { ["status"] = "enqueued" });
        Assert.AreEqual("queued", (string?)queued["type"]);
    }

    [TestMethod]
    public void AgentCreditRemovalPreservesFencesQuotedExamplesAndHumanCoauthors()
    {
        const string original = "Text\r\n\r\n~~~\r\nGenerated with Codex\r\n~~~\r\n    Generated with Codex\r\n" +
            "> Generated with Copilot\r\nCo-authored-by: Human <noreply@github.com>\r\n";
        var text = original + "* Co-authored-by: Copilot <noreply@github.com>\r\n" +
            "Generated with [Claude Code](https://claude.ai/).\r\n🤖 Generated by Codex!\r\n";
        Assert.AreEqual(original.TrimEnd(), MergeCredits.Remove(text));
        Assert.AreEqual(original, MergeCredits.Remove(original));
        Assert.AreEqual("Generated by [Codex](https://example.org)", MergeCredits.Remove("Generated by [Codex](https://example.org)"));
    }

    [TestMethod]
    public void GitHubCheckRerunsReplaceObsoleteFailuresAndDisambiguateWorkflows()
    {
        static JsonObject Run(int run, int workflow, string name, string status, string? conclusion) => new()
        {
            ["name"] = name, ["status"] = status, ["conclusion"] = conclusion, ["isRequired"] = true,
            ["checkSuite"] = new JsonObject
            {
                ["workflowRun"] = new JsonObject
                {
                    ["runNumber"] = run, ["workflow"] = new JsonObject { ["name"] = "Job" + workflow, ["databaseId"] = workflow }
                }
            }
        };
        var checks = GitHubForge.Checks([
            Run(1, 1, "build", "COMPLETED", "FAILURE"), Run(2, 1, "build", "IN_PROGRESS", null),
            Run(1, 2, "build", "COMPLETED", "SUCCESS"), Run(2, 1, "lint", "COMPLETED", "STARTUP_FAILURE"),
            new JsonObject { ["context"] = "preview", ["state"] = "EXPECTED", ["isRequired"] = false }
        ]);
        Assert.AreEqual(4, checks.Count);
        Assert.AreEqual("pending", checks.Single(item => item.Name == "Job1 / build").Status);
        Assert.AreEqual("success", checks.Single(item => item.Name == "Job2 / build").Status);
        Assert.IsTrue(checks.Single(item => item.Name == "lint").Failed);
        Assert.AreEqual(false, checks.Single(item => item.Name == "preview").Required);
    }

    [TestMethod]
    public void LongReviewThreadsKeepOnlyNewRepliesAfterTheVisiblePage()
    {
        var comments = new JsonArray();
        for (int i = 0; i < 10; i++) comments.Add(new JsonObject { ["id"] = $"c{i}" });
        var thread = ReviewWire.Discussion("id", "file.cs", comments, null, false, false, true, false,
            total: 11, cursor: "page");
        var page = new JsonObject
        {
            ["comments"] = new JsonArray(comments[9]!.DeepClone(), new JsonObject { ["id"] = "c10" }),
            ["after"] = null
        };
        GitHubForge.AddReplies(thread, page);
        Assert.AreEqual(11, comments.Count);
        Assert.AreEqual("c10", (string?)comments[^1]?["id"]);
        Assert.IsNull(thread["replies_after"]);
    }

    [TestMethod]
    public async Task WatchTracksNewRequiredJobsAndLateCommentsWithoutRepeatingFailedChecks()
    {
        await using var repo = new TemporaryCheckout();
        var key = new PullKey("github.com", "org/example", 7);
        await repo.Command("watch_pull_request", new() { ["source"] = "agent", ["key"] = key.ToJson(), ["watching"] = true });
        var link = PullRequestLinks.Find(repo.Session, key)!;
        link["watch"]!["remarks_through"] = "2026-10-08T10:00:00Z";
        var comments = new JsonArray();
        var conversation = new JsonObject { ["comments"] = comments };
        var status = new JsonObject { ["state"] = "open", ["mergeability"] = "clean" };
        WatchReport Observe(string sha, params PullCheck[] checks)
        {
            var report = WatchReport.Evaluate(link, new(status, sha, new(), checks, new()), "author", conversation);
            report.Record();
            link["watch"] = report.Watch;
            return report;
        }
        var ci = new PullCheck("ci", "success", Required: true);
        var deploy = new PullCheck("deploy", "success", Required: true);
        var optional = new PullCheck("optional", "failure", Required: false);
        Assert.AreEqual(2, Observe("first", ci, optional).Notice!["kinds"]!.AsArray().Count);
        Assert.IsNull(Observe("first", ci, optional).Notice);
        Assert.AreEqual("checks_passed", (string?)Observe("first", ci, deploy, optional).Notice!["kinds"]![0]);
        Assert.IsNull(Observe("first").Notice);
        Assert.IsNull(Observe("second", new PullCheck("ci", "pending")).Notice);
        Assert.IsEmpty(link["watch"]!["failed_checks"]!.AsArray());
        void Comment(string id, string who, string when) => comments.Add(ReviewWire.Comment(id, ReviewWire.Actor(who, null),
            "look at this <!-- internal --> edit", when, null, null));
        Comment("mine", "AUTHOR", "2026-10-08T10:05:00Z");
        Assert.IsNull(Observe("second").Notice);
        Comment("other", "reviewer", "2026-10-08T10:05:00Z");
        var first = Observe("second");
        Assert.AreEqual("new_comments", (string?)first.Notice!["kinds"]![0]);
        Assert.IsFalse(first.Message!.Contains("internal", StringComparison.Ordinal));
        Comment("late", "reviewer", "2026-10-08T10:05:00Z");
        Assert.IsNotNull(Observe("second").Notice);
        Assert.IsNull(Observe("second").Notice);
        for (int i = 1; i <= 7; ++i)
        {
            comments[1]!["edited_at"] = $"2026-10-08T10:06:0{i}Z";
            Assert.IsFalse(Observe("second").Last);
        }
        comments[1]!["edited_at"] = "2026-10-08T10:06:08Z";
        Assert.IsTrue(Observe("second").Last);
    }
}
