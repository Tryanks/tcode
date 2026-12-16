using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Forges;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ForgejoReviewTests
{
    [TestMethod]
    public async Task UnifiedDiffReadsRealGitRenamesEscapedNamesAndBinaryRevisions()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        const string renamed = "应用 1.txt";
        await repo.Git("mv", "file.txt", renamed);
        await File.WriteAllBytesAsync(repo.FilePath("image.bin"), [0, 1, 2]);
        Directory.CreateDirectory(repo.FilePath("folder b"));
        await File.WriteAllTextAsync(repo.FilePath("folder b/name 日本.md"), "first\nsecond\n");
        await repo.Git("add", "-A");
        var raw = await repo.Git("-c", "core.quotepath=true", "diff", "--cached", "--find-renames", "--full-index", "HEAD");
        var files = UnifiedDiff.Read(raw).ToDictionary(file => file.Path);
        Assert.AreEqual("rename", files[renamed].Kind);
        Assert.AreEqual("file.txt", files[renamed].Previous);
        Assert.AreEqual("", files[renamed].Patch.Field("content"));
        Assert.AreEqual("binary", files["image.bin"].Patch.Field("type"));
        Assert.AreEqual(await repo.Git("rev-parse", ":image.bin"), files["image.bin"].Revision);
        Assert.AreEqual("create", files["folder b/name 日本.md"].Kind);
        Assert.AreEqual(2L, files["folder b/name 日本.md"].Additions);
        Assert.Throws<ForgeFailure>(() => UnifiedDiff.Read("unexpected response").ToList());
    }

    [TestMethod]
    public void GiteaOnlyEnablesThreadActionsOnGitea()
    {
        Assert.IsFalse(ForgejoForge.IsGitea("11.0.0+gitea-1.22.0"));
        Assert.IsTrue(ForgejoForge.IsGitea("1.24.4"));
        Assert.IsFalse(ForgejoForge.IsGitea(null));
        var rows = JsonNode.Parse("""
            [{"id":13,"body":"reply","path":"item","original_position":4},
             {"id":11,"body":"old","path":"item","original_position":4,"original_commit_id":"abc","resolver":{"login":"ada"}},
             {"id":12,"body":"new","path":"item","position":4,"commit_id":"def"}]
            """)!;
        var threads = ForgejoForge.Threads(rows.Rows(), true, true).ToArray();
        Assert.AreEqual(2, threads.Length);
        Assert.AreEqual("11", threads[0].Field("id"));
        Assert.AreEqual(2L, threads[0].CountValue("total_comments"));
        Assert.IsTrue(threads[0].Yes("resolved"));
        Assert.AreEqual("abc", threads[0]["anchor"].Field("revision"));
        Assert.AreEqual("new", threads[1]["anchor"].Field("side"));
        Assert.IsFalse(ForgejoForge.Threads(rows.Rows(), false, false).First().Yes("viewer_can_reply"));
    }

    [TestMethod]
    public void WarningsFailChecksWithoutConflatingMergeabilityAndConflict()
    {
        var pr = JsonNode.Parse("""
            {"state":"open","mergeable":false,"head":{"ref":"refs/pull/43/head","label":"ada:fix/parser"}}
            """)!.AsObject();
        var checks = JsonNode.Parse("""{"statuses":[{"context":"build","status":"warning"}]}""")!;
        var observed = ForgejoForge.Describe(pr, checks);
        Assert.AreEqual("fix/parser", observed.Snapshot.Field("head_branch"));
        Assert.AreEqual("unknown", observed.Snapshot.Field("mergeability"));
        Assert.AreEqual("failing", observed.Snapshot.Field("checks_state"));
        var draft = JsonNode.Parse("""
            {"comments":[{"path":"name","body":"change","side":"old","end_line":42}]}
            """)!.AsObject();
        var body = ForgejoForge.ReviewBody(new() { ["verdict"] = "request_changes", ["head"] = "abc" }, draft);
        Assert.AreEqual("REQUEST_CHANGES", body.Field("event"));
        Assert.AreEqual(42L, body["comments"]![0].CountValue("old_position"));
        Assert.IsNull(body["comments"]![0]!["new_position"]);
    }
}
