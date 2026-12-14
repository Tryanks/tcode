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
        var files = UnifiedDiff.Read(diff).ToList();
        return new ReviewPage(await checkout.Git("rev-parse", "main"), await checkout.Git("rev-parse", "HEAD"),
            files, null, true, files.Count);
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
        var missing = next with { Complete = false, Files = [] };
        Assert.AreEqual("too_large", Assert.Throws<ForgeFailure>(() =>
            ReviewDrafts.Update(restored, Key, "one", Add(missing, "new", 1), missing)).Reason);
        var unavailable = await Assert.ThrowsAsync<ForgeFailure>(() => ReviewDrafts.ReanchorAsync(draft,
            missing, (_, _) => throw new InvalidOperationException()));
        Assert.AreEqual("too_large", unavailable.Reason);
        Assert.AreEqual(first.Head, draft.Field("head"));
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
        Uri? Target(string kind, string host, string url) =>
            ForgeMedia.Target(new ForgeConnection(transport, host, kind, null), new PullKey(host, "org/repo", 12), url);
        Uri? GitHub(string url) => Target("github", "github.com", url);
        Assert.AreEqual("https://raw.githubusercontent.com/org/repo/main/file.png",
            GitHub("https://github.com/org/repo/blob/main/file.png")?.AbsoluteUri);
        Assert.IsNotNull(GitHub("https://avatars.githubusercontent.com/u/2"));
        Assert.IsNotNull(GitHub("https://github.com/user-attachments/assets/image-id"));
        Assert.IsNull(GitHub("http://github.com/user-attachments/assets/id"));
        Assert.IsNull(GitHub("https://unrelated.example.test/image.png"));
        Assert.IsNull(Target("forgejo", "example.test/code", "https://example.test/other/image.png"));
        Assert.IsNotNull(Target("forgejo", "example.test/code", "https://example.test/code/org/repo/attachments/image.png"));
        Assert.IsNull(Target("gitea", "example.test/code", "https://example.test/code/org/other/attachments/image.png"));
        Assert.IsNotNull(Target("gitlab", "gitlab.com", "https://gitlab.com/org/repo/uploads/id/recording.webm"));
        Assert.IsNull(Target("gitlab", "gitlab.com", "https://gitlab.com/org/other/uploads/id/recording.webm"));
        Assert.IsNotNull(Target("bitbucket", "bitbucket.org", "https://bitbucket.org/org/repo/images/d.png"));
        Assert.IsNull(Target("bitbucket", "bitbucket.org", "https://bitbucket.org/org/other/images/d.png"));
        const string attachment = "/Project/_apis/git/repositories/repo/pullrequests/12/attachments/d.png";
        Assert.IsNotNull(Target("azure", "dev.azure.com/test", "https://dev.azure.com/test" + attachment));
        Assert.IsNull(Target("azure", "dev.azure.com/test", "https://dev.azure.com/another" + attachment));
        Assert.AreEqual("video/webm", ForgeMedia.Mime("application/octet-stream", "recording.webm"));
        Assert.IsNull(ForgeMedia.Mime("image/fake data", "media"));
    }

    [TestMethod]
    public void MediaLinksAreBoundToTheCurrentPullAndAccountIncludingLoadedReplies()
    {
        const string url = "https://github.com/user-attachments/assets/file";
        const string avatar = "https://avatars.githubusercontent.com/u/123";
        var key = new PullKey("github.com", "org/repo", 123);
        var media = new ConversationMedia();
        var discussion = new JsonObject
        {
            ["description"] = new JsonObject { ["body"] = avatar },
            ["reviewers"] = new JsonArray(new JsonObject { ["avatar_url"] = avatar + "4" })
        };
        media.Remember(key, "alice", "github", discussion);
        Assert.IsFalse(media.Names(key, "alice", avatar, true));
        Assert.IsTrue(media.Names(key, "alice", avatar + "4", true));
        Assert.IsFalse(media.Names(key, "alice", url, false));
        var reply = new JsonObject
        {
            ["body"] = $"![image]({url})",
            ["author"] = new JsonObject { ["avatar_url"] = avatar }
        };
        media.Remember(key, "alice", "github", new JsonObject { ["comments"] = new JsonArray(reply) });
        Assert.IsTrue(media.Names(key, "alice", url, false));
        Assert.IsTrue(media.Names(key, "alice", avatar, true));
        Assert.IsFalse(media.Names(key, "bob", url, false));
        Assert.IsFalse(media.Names(key with { Number = 100 }, "alice", url, false));
    }
}
