using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Forges;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class GitLabReviewTests
{
    [TestMethod]
    public void MergeStatusAndProjectOptionsRetainTheirMeaning()
    {
        var mr = JsonNode.Parse("""
            {"title":"Add parser","state":"opened","source_branch":"parser","target_branch":"main",
             "detailed_merge_status":"checking","changes_count":"1000+","head_pipeline":{"status":"running"},
             "author":{"username":"ada"}}
            """)!.AsObject();
        var summary = GitLabForge.Describe(mr, new JsonObject { ["additions"] = 12, ["deletions"] = 3 });
        Assert.AreEqual("open", summary.Snapshot.Field("state"));
        Assert.AreEqual("pending", summary.Snapshot.Field("mergeability"));
        Assert.AreEqual("pending", summary.Snapshot.Field("checks_state"));
        Assert.AreEqual(1000L, summary.Snapshot.CountValue("changed_files"));
        Assert.AreEqual(12L, summary.Snapshot.CountValue("additions"));
        mr["has_conflicts"] = true;
        Assert.AreEqual("conflicting", GitLabForge.Describe(mr, null).Snapshot.Field("mergeability"));
        var project = new JsonObject { ["merge_method"] = "ff", ["squash_option"] = "default_on" };
        CollectionAssert.AreEqual(new[] { "rebase", "squash" }, GitLabForge.Methods(project));
        project["squash_option"] = "always";
        CollectionAssert.AreEqual(new[] { "squash" }, GitLabForge.Methods(project));
        Assert.AreEqual("Draft: Add parser", GitLabForge.DraftTitle("[DRAFT] Draft: (Draft) Add parser", true));
    }

    [TestMethod]
    public void DiscussionUploadsAvoidCodeAndCreditsRespectReactions()
    {
        var mr = JsonNode.Parse("""
            {"description":"![x](/uploads/42/demo.png) \u0060![x](/uploads/42/demo.png)\u0060\n~~~\n[doc]: /uploads/doc\n~~~",
             "userPermissions":{"createNote":true,"canApprove":true},
             "awardEmoji":{"nodes":[{"name":"laughing","user":{"username":"ada"}}]},
             "reviewers":{"nodes":[{"id":"gid://gitlab/User/42","username":"ada"}]},
             "approvedBy":{"nodes":[{"id":"gid://gitlab/User/42","username":"ada"}]}}
            """)!;
        var thread = JsonNode.Parse("""
            {"id":"gid://gitlab/Discussion/abcd","resolvable":true,"notes":{"nodes":[
              {"system":true},{"id":"gid://gitlab/Note/7","body":"look","userPermissions":{"resolveNote":true},
               "position":{"positionType":"text","oldPath":"old","oldLine":6,"diffRefs":{"baseSha":"abc"}}}]}}
            """)!.AsObject();
        var result = GitLabForge.DiscussionView(new("gitlab.com", "org/sub/app", 1), mr, "ada", [thread], true);
        Assert.AreEqual("![x](https://gitlab.com/org/sub/app/uploads/42/demo.png) \u0060![x](/uploads/42/demo.png)\u0060\n~~~\n[doc]: /uploads/doc\n~~~",
            result["description"].Field("body"));
        Assert.IsTrue(result["description"]!["reactions"]![0].Yes("viewer_reacted"));
        Assert.AreEqual("approved", result["reviewers"]![0].Field("verdict"));
        Assert.AreEqual("old", result["threads"]![0]!["anchor"].Field("side"));
        Assert.IsTrue(result["threads"]![0].Yes("viewer_can_resolve"));
        Assert.AreEqual("7", result["threads"]![0]!["comments"]![0].Field("id"));
    }

    [TestMethod]
    public void MultilineDiffPositionsKeepBothPathsAndBothContextLines()
    {
        var refs = new JsonObject { ["base_sha"] = "old", ["start_sha"] = "start", ["head_sha"] = "new" };
        var file = GitLabForge.FileFrom(new()
        {
            ["new_path"] = "new", ["old_path"] = "old", ["renamed_file"] = true,
            ["diff"] = "@@ -10,3 +10,4 @@ fn x\n a\n-b\n+c\n+d\n e\n"
        });
        JsonObject At(string side, int line) => GitLabForge.Position(refs, file, new() { ["side"] = side, ["end_line"] = line });
        Assert.AreEqual("rename", file.Kind);
        Assert.AreEqual(2L, file.Additions);
        Assert.AreEqual("old", At("new", 12).Field("old_path"));
        Assert.IsNull(At("new", 12)["old_line"]);
        Assert.IsNull(At("old", 11)["new_line"]);
        Assert.AreEqual(12L, At("new", 13).CountValue("old_line"));
        Assert.Throws<ForgeFailure>(() => At("new", 20));
    }
}
