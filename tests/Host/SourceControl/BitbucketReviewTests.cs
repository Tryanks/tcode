using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Forges;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class BitbucketReviewTests
{
    [TestMethod]
    public void FollowOnlyPaginationWithinTheBitbucketApi()
    {
        using var http = new ForgeHttp();
        var api = new ForgeConnection(http, "bitbucket.org", "bitbucket", null);
        Assert.AreEqual("/repositories/o/r?page=2", api.PagePath("https://api.bitbucket.org/2.0/repositories/o/r?page=2"));
        foreach (var next in new[] { "https://api.bitbucket.org.evil.invalid/2.0/page", "https://api.bitbucket.org/2.0/../page",
                     "https://api.bitbucket.org/2.0x/page", "http://api.bitbucket.org/2.0/page", "https://api.bitbucket.org:8000/2.0/page" })
            Assert.Throws<ForgeFailure>(() => api.PagePath(next));
    }

    [TestMethod]
    public void ForkComparisonAndLatestActivityUseTheCorrectHeadAndState()
    {
        var pr = JsonNode.Parse("""
            {"state":"MERGED","source":{"repository":{"full_name":"fork/repo"},"commit":{"hash":"aaa111"}},
             "destination":{"commit":{"hash":"bbb222"},"branch":{"merge_strategies":["merge_commit","squash","fast_forward","rebase_fast_forward"],
               "default_merge_strategy":"squash"}}}
            """)!.AsObject();
        Assert.AreEqual("fork/repo:aaa111..bbb222", BitbucketForge.Comparison(new("bitbucket.org", "root/repo", 1), pr));
        CollectionAssert.AreEqual(new[] { "squash", "merge", "rebase" }, BitbucketForge.Methods(pr["destination"]!["branch"]!).ToArray());
        var statuses = JsonNode.Parse("""{"values":[{"key":"test","state":"FAILED"},{"key":"test","state":"SUCCESSFUL"}]}""");
        var history = JsonNode.Parse("""
            {"values":[{"update":{"date":"2026-01-01","state":"MERGED"}},{"update":{"date":"2026-02-01","state":"MERGED"}},
                       {"update":{"date":"2026-03-01","state":"OPEN"}}]}
            """);
        var snapshot = BitbucketForge.Describe(pr, statuses, history).Snapshot;
        Assert.AreEqual("2026-02-01", snapshot.Field("merged_at"));
        Assert.AreEqual("passing", snapshot.Field("checks_state"));
    }

    [TestMethod]
    public void RepliesKeepRootLocationAcrossPendingAndDeletedComments()
    {
        var rows = JsonNode.Parse("""
            [{"id":10,"deleted":true,"inline":{"path":"src/item","start_from":4,"from":6},"resolution":{"created_on":"2026-01-02"},
               "links":{"code":{"href":"https://bitbucket.org/owner/repo/diff/owner/repo:aa..bb?path=src/item"}}},
             {"id":12,"parent":{"id":11},"content":{"raw":"visible"},"user":{"uuid":"me","nickname":"Pat"}},
             {"id":11,"parent":{"id":10},"pending":true}]
            """)!;
        var pr = JsonNode.Parse("""
            {"reviewers":[{"uuid":"me","nickname":"Pat"}],
             "participants":[{"user":{"uuid":"me","nickname":"Pat"},"state":"changes_requested"}]}
            """)!;
        var result = BitbucketForge.DiscussionView(pr, rows.Rows(), "account", "me", true, true);
        var thread = result["threads"]![0]!;
        Assert.AreEqual("10", thread.Field("id"));
        Assert.AreEqual("bb", thread["anchor"].Field("revision"));
        Assert.AreEqual(4L, thread["anchor"].CountValue("start_line"));
        Assert.IsTrue(thread.Yes("resolved"));
        Assert.AreEqual(1L, thread.CountValue("total_comments"));
        Assert.IsTrue(thread["comments"]![0].Yes("viewer_can_update"));
        Assert.AreEqual("changes_requested", result["reviewers"]![0].Field("verdict"));
        Assert.IsFalse(result["capabilities"].Yes("labels"));
        Assert.IsFalse(result["capabilities"].Yes("reopen"));
        Assert.IsTrue(result["capabilities"].Yes("request_changes"));
    }

    [TestMethod]
    public void ReviewerRefusalsReportOnlyConfirmedChanges()
    {
        var args = JsonNode.Parse("""
            {"add":[{"id":"new","login":"New person"}],"remove":[{"id":"old","login":"Old person"}]}
            """)!.AsObject();
        var answer = JsonNode.Parse("""{"reviewers":[{"uuid":"old"},{"uuid":"new"}]}""")!;
        var result = BitbucketForge.ReviewerResult(args, answer);
        Assert.AreEqual("partial", result.Field("type"));
        Assert.AreEqual("New person", (string?)result["content"]!["applied"]![0]);
        Assert.AreEqual("Old person", (string?)result["content"]!["unapplied"]![0]);
        var body = BitbucketForge.InlineBody(new()
        {
            ["path"] = "file", ["body"] = "check", ["side"] = "new", ["start_line"] = 8, ["end_line"] = 11
        });
        Assert.AreEqual(8L, body["inline"].CountValue("start_to"));
        Assert.AreEqual(11L, body["inline"].CountValue("to"));
    }
}
