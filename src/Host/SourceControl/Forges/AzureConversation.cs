using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;
using static Tcode.Host.Forges.ReviewWire;

namespace Tcode.Host.Forges;

internal sealed partial class AzureForge
{
    private static JsonObject? Placement(JsonNode thread, string path, IReadOnlyList<Iteration> iterations)
    {
        if (iterations.Count == 0 || thread["threadContext"] is not JsonObject context) return null;
        var compared = thread["pullRequestThreadContext"]?["iterationContext"];
        long second = compared.CountValue("secondComparingIteration") ?? iterations[^1].Id;
        long first = compared.CountValue("firstComparingIteration") ?? second;
        bool right = context["rightFileStart"].CountValue("line") is > 0;
        var start = context[right ? "rightFileStart" : "leftFileStart"].CountValue("line");
        if (start is not > 0) return null;
        var end = context[right ? "rightFileEnd" : "leftFileEnd"].CountValue("line") ?? start;
        var revision = right ? iterations.FirstOrDefault(item => item.Id == second)?.Head
            : first == second ? iterations.FirstOrDefault(item => item.Id == second)?.Base
            : iterations.FirstOrDefault(item => item.Id == first)?.Head;
        return Anchor(revision, path, right ? "new" : "old", start, end < start ? start : end);
    }

    internal static (List<JsonObject> Messages, List<JsonObject> Threads) DiscussionView(IEnumerable<JsonObject> rows,
        string? viewer, string url, IReadOnlyList<Iteration> iterations, bool votes)
    {
        var comments = new List<JsonObject>();
        var threads = new List<JsonObject>();
        var latest = iterations.LastOrDefault()?.Id;
        foreach (var row in rows.Where(thread => !thread.Yes("isDeleted")))
        {
            var id = row.Identity();
            string link = $"{url}?discussionId={id}";
            var properties = row["properties"];
            if (votes && properties?["CodeReviewThreadType"].Field("$value") == "VoteUpdate")
            {
                var vote = properties["CodeReviewVoteResult"].CountValue("$value") ?? 0;
                if (vote == 0) continue;
                var index = properties["CodeReviewVotedByIdentity"].Text("$value");
                comments.Add(Comment($"vote:{id}", User(row["identities"]?[index]), "", row.Text("publishedDate"),
                    null, link, review: vote > 0 ? "APPROVED" : "CHANGES_REQUESTED"));
                continue;
            }
            var shown = row["comments"].Rows().Where(item => !item.Yes("isDeleted") && item.Field("commentType") == "text")
                .OrderBy(item => item.Field("publishedDate"), StringComparer.Ordinal)
                .Select(item => Comment($"{id}:{item.Identity()}", User(item["author"]), item.Text("content"), item.Text("publishedDate"),
                    item.Field("lastContentUpdatedDate"), link, viewer != null && item["author"].Field("id") == viewer)).ToList();
            if (shown.Count == 0) continue;
            var path = row["threadContext"].Field("filePath")?.TrimStart('/');
            if (path == null)
            {
                comments.AddRange(shown);
                continue;
            }
            var compared = row["pullRequestThreadContext"]?["iterationContext"].CountValue("secondComparingIteration");
            bool resolved = row.Field("status") is "fixed" or "wontFix" or "closed" or "byDesign";
            threads.Add(Discussion(id, path, Items(shown), Placement(row, path, iterations), resolved, compared < latest,
                viewer != null, viewer != null));
        }
        return (comments, threads);
    }

    internal override async Task<JsonObject> ConversationAsync()
    {
        var pr = await Get(Versioned(Pull));
        var rows = await Get(Versioned($"{Pull}/threads"));
        string? viewer = ViewerId(await ViewerAsync());
        bool signed = viewer != null;
        var (messages, threads) = DiscussionView(rows["value"].Rows(), viewer, Url, signed ? await IterationsAsync() : [], false);
        var labels = signed ? await AssignedLabelsAsync() : [];
        var reviewers = pr["reviewers"].Rows().Select(user => Requested(Assignee(user), Avatar(user), Verdict(user)));
        var description = Comment("pr", User(pr["createdBy"]), pr.Text("description"), pr.Text("creationDate"), null, Url, signed);
        return Conversation(Api.AccountId(viewer), Capabilities(Kind), Permissions(signed, Verdicts(signed, false), signed, signed),
            description, messages, threads, true, labels, reviewers);
    }

    internal override async Task<JsonObject?> ActivityAsync()
    {
        var rows = await Get(Versioned($"{Pull}/threads"));
        var (messages, threads) = DiscussionView(rows["value"].Rows(), null, Url, [], true);
        return new JsonObject { ["comments"] = Items(messages), ["threads"] = Items(threads) };
    }
}
