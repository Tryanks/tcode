using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Forges;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ReviewStorageTests
{
    private static readonly PullKey Key = new("gitlab.com", "org/project", 15);

    private static async Task<ReviewPage> Page(TemporaryCheckout checkout)
    {
        var diff = await checkout.Git("diff", "-p", "--full-index", "main...HEAD");
        var patches = ReviewFile.SplitDiff(diff);
        var files = patches.Select(row => new ReviewFile(row.Key, null, "modify", null, null, row.Value.Patch, null, row.Value.Version));
        return new ReviewPage(await checkout.Git("rev-parse", "main"), await checkout.Git("rev-parse", "HEAD"),
            files.ToList(), null, true, patches.Count);
    }

    private static JsonObject Add(ReviewPage page, string side, int line) => Wire.Tag("add_comment", new JsonObject
    {
        ["path"] = "file.txt", ["head"] = page.Head, ["revision"] = side == "new" ? page.Head : page.Base,
        ["side"] = side, ["start_line"] = line, ["end_line"] = line, ["body"] = "Review this line"
    });

    private static async Task Change(TemporaryCheckout repo, string contents)
    {
        await File.WriteAllTextAsync(repo.FilePath("file.txt"), contents);
        await repo.Git("commit", "-am", "Update file");
    }

    [TestMethod]
    public async Task MovingAReviewAcrossRealCommitsPreservesMatchingLinesAndFlagsOthers()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        await repo.Git("checkout", "-b", "feature");
        await Change(repo, "replaced\nstable\n");
        var first = await Page(repo);
        var session = repo.Session;
        ReviewDrafts.Update(session, Key, "one", Add(first, "old", 1), first);
        ReviewDrafts.Update(session, Key, "one", Add(first, "new", 1), first);
        ReviewDrafts.Update(session, Key, "one", Add(first, "new", 2), first);
        Assert.AreEqual("not_in_diff", Assert.Throws<ForgeFailure>(() =>
            ReviewDrafts.Update(session, Key, "one", Add(first, "old", 2), first)).Reason);
        await Change(repo, "different\nstable\n");
        var next = await Page(repo);
        Assert.AreEqual("head_changed", Assert.Throws<ForgeFailure>(() =>
            ReviewDrafts.Update(session, Key, "one", Add(first, "new", 1), next)).Reason);
        var serialized = JsonNode.Parse(session.Meta.ToJsonString())!.AsObject();
        var restored = new SessionState("thread") { Meta = serialized };
        Assert.IsNull(ReviewDrafts.Find(restored, Key, "two"));
        var draft = ReviewDrafts.Find(restored, Key, "one")!;
        var moved = await ReviewDrafts.ReanchorAsync(draft, next, async (revision, path) =>
            Wire.Tag("text", await repo.Git("show", $"{revision}:{path}")));
        ReviewDrafts.Move(restored, Key, "one", first.Head, next.Head, moved);
        Assert.AreEqual(next.Head, (string?)draft["head"]);
        Assert.IsTrue((bool)draft["comments"]![0]!["placed"]!);
        Assert.IsFalse((bool)draft["comments"]![1]!["placed"]!);
        Assert.AreEqual(next.Head, (string?)draft["comments"]![2]!["revision"]);
    }

    [TestMethod]
    public async Task PartialSubmissionPreservesUnsentAndConcurrentlyEditedReviewText()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        await repo.Git("checkout", "-b", "feature");
        await Change(repo, "new\nmore\n");
        var page = await Page(repo);
        var state = repo.Session;
        ReviewDrafts.Update(state, Key, "account", Add(page, "new", 1), page);
        ReviewDrafts.Update(state, Key, "account", Add(page, "new", 2), page);
        ReviewDrafts.Update(state, Key, "account", Wire.Tag("set_body", new JsonObject { ["body"] = "before" }));
        var draft = ReviewDrafts.Find(state, Key, "account")!;
        var submitted = draft.DeepClone().AsObject();
        ReviewDrafts.Update(state, Key, "account", Wire.Tag("set_body", new JsonObject { ["body"] = "new version" }));
        ReviewDrafts.Submitted(state, Key, "account", submitted, Wire.Tag("partial", new JsonObject
        {
            ["applied"] = new JsonArray("file.txt:1", "summary"), ["unapplied"] = new JsonArray("file.txt:2"),
            ["failure"] = Wire.Tag("uncertain")
        }));
        Assert.AreEqual("new version", (string?)draft["body"]);
        Assert.IsTrue((bool)draft["uncertain"]!);
        Assert.AreEqual(2, (int?)draft["comments"]!.AsArray().Single()!["end_line"]!.GetValue<long>());
        ReviewDrafts.Update(state, Key, "account", Wire.Tag("discard"));
        Assert.IsNull(ReviewDrafts.Find(state, Key, "account"));
    }

    [TestMethod]
    public async Task ViewedMarksSurviveRestartAndExpireOnlyWhenThatFileChanges()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        await repo.Git("checkout", "-b", "feature");
        await Change(repo, "marked\n");
        var page = await Page(repo);
        using (var before = new ViewedMarks(repo.Data))
            await before.SetAsync("alice", Key, page, ["file.txt"], true, CancellationToken.None);
        using var after = new ViewedMarks(repo.Data);
        async Task<string?> State(string account, ReviewPage current) =>
            (string?)(await after.StatesAsync(account, Key, current, CancellationToken.None))["files"]![0]![1];
        Assert.AreEqual("viewed", await State("alice", page));
        Assert.AreEqual("unviewed", await State("bob", page));
        await repo.Git("commit", "--allow-empty", "-m", "Other work");
        Assert.AreEqual("viewed", await State("alice", await Page(repo)));
        await Change(repo, "changed\n");
        Assert.AreEqual("dismissed", await State("alice", await Page(repo)));
        await after.SetAsync("alice", Key, page, ["file.txt"], false, CancellationToken.None);
        Assert.AreEqual("unviewed", await State("alice", page));
    }

    [TestMethod]
    public void MediaTargetsOnlyFollowTheExpectedHostAndRepositoryRoutes()
    {
        using var transport = new ForgeHttp();
        var github = new ForgeConnection(transport, "github.com", "github", null);
        Assert.AreEqual("https://raw.githubusercontent.com/org/repo/main/file.png",
            ForgeMedia.Target(github, "https://github.com/org/repo/blob/main/file.png")?.AbsoluteUri);
        Assert.IsNotNull(ForgeMedia.Target(github, "https://avatars.githubusercontent.com/u/2"));
        Assert.IsNotNull(ForgeMedia.Target(github, "https://github.com/user-attachments/assets/image-id"));
        Assert.IsNull(ForgeMedia.Target(github, "http://github.com/user-attachments/assets/id"));
        Assert.IsNull(ForgeMedia.Target(github, "https://unrelated.example.test/image.png"));
        var source = new ForgeConnection(transport, "example.test/code", "forgejo", null);
        Assert.IsNull(ForgeMedia.Target(source, "https://example.test/other/image.png"));
        Assert.IsNotNull(ForgeMedia.Target(source, "https://example.test/code/image.png"));
    }
}
