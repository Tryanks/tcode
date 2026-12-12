using System.Text.Json;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.GitHubReviews;

namespace Tcode.Tests;

[TestClass]
public sealed class GitHubReviewsTests
{
    private static readonly Pull Original = new(45, "First draft", new("author"), null, "open", false,
        new("author:feature", "98f7574f78903a6eed23532fcabd22ff92887544"),
        new("upstream:main", "d851da76050fe8b8923a80b812d8bdae7bcad018"), null, 2, 30, 1);

    [TestMethod]
    public void ApprovalCannotAdvanceToAnUnreviewedRevision()
    {
        foreach (var current in new[]
        {
            Original with { Head = Original.Head with { Sha = "a774f2b" } },
            Original with { Base = Original.Base with { Label = "upstream:stable" } },
            Original with { State = "closed" }
        })
            Assert.Throws<InvalidOperationException>(() => ReviewBody(Original, current, Verdict.Approve, ""));
    }

    [TestMethod]
    public void ReviewPinsItsCommitAndCarriesTheVerbatimMarkdown()
    {
        const string comment = "Check \"quoted\" output.\n\n```csharp\nvar name = \"测试\";\n```";
        using var body = JsonDocument.Parse(ReviewBody(Original, Original, Verdict.RequestChanges, comment));
        var payload = body.RootElement;
        Assert.AreEqual("REQUEST_CHANGES", payload.GetProperty("event").GetString());
        Assert.AreEqual(Original.Head.Sha, payload.GetProperty("commit_id").GetString());
        Assert.AreEqual(comment, payload.GetProperty("body").GetString());
    }
}
