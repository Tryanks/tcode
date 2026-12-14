using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;
using static Tcode.Host.Forges.ReviewWire;

namespace Tcode.Host.Forges;

internal sealed partial class ForgejoForge
{
    private static string? Verdict(JsonObject review) => review.Yes("dismissed") ? "dismissed" : review.Field("state") switch
    {
        "APPROVED" => "approved", "REQUEST_CHANGES" => "changes_requested", "COMMENT" => "commented", "PENDING" => "pending", _ => null
    };

    private static IEnumerable<JsonObject> Reviewers(JsonNode pr, IEnumerable<JsonObject> reviews)
    {
        var assigned = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var user in pr["requested_reviewers"].Rows())
        {
            var login = user.Required("login");
            assigned.Add(login);
            yield return Requested(Reviewer(login, login), user.Field("avatar_url"));
        }
        foreach (var group in reviews.Where(review => Verdict(review) is not (null or "pending" or "dismissed"))
                     .GroupBy(review => review["user"].Field("login")))
        {
            if (group.Key == null || assigned.Contains(group.Key)) continue;
            var latest = group.Last();
            yield return Requested(Reviewer(group.Key, group.Key), latest["user"].Field("avatar_url"), Verdict(latest));
        }
    }

    private static JsonObject Message(JsonObject raw, bool update = false, bool react = false, JsonArray? reactions = null)
        => Comment(raw.Identity(), User(raw["user"]), raw.Text("body"), raw.Text("created_at"), raw.Field("updated_at"),
            raw.Field("html_url"), update, react, reactions: reactions);

    internal static IEnumerable<JsonObject> Threads(IEnumerable<JsonObject> lines, bool reply, bool resolve)
    {
        static (string Path, string Side, long? Line) Location(JsonObject row)
        {
            var current = row.CountValue("position") is > 0;
            var line = row.CountValue(current ? "position" : "original_position");
            return (row.Text("path"), current ? "new" : "old", line is > 0 ? line : null);
        }
        foreach (var group in lines.Where(row => row.Field("path") != null).GroupBy(Location))
        {
            var ordered = group.OrderBy(row => row.CountValue("id")).ToList();
            var root = ordered[0];
            var (path, side, line) = group.Key;
            var revision = root.Field(side == "new" ? "commit_id" : "original_commit_id");
            var hunk = root.Field("diff_hunk");
            if (hunk != null)
                hunk = string.Join('\n', hunk.TrimEnd('\n').Split('\n').Where(s => !s.StartsWith("@@", StringComparison.Ordinal)).TakeLast(4));
            yield return Discussion(root.Identity(), path, Items(ordered.Select(row => Message(row))), Anchor(revision, path, side, line, line),
                root["resolver"] != null, false, reply, resolve, hunk);
        }
    }

    private async Task<JsonArray> ReactionsAsync(string path, string? viewer)
    {
        var reactions = await Get($"{path}/reactions");
        return Items(reactions.Rows().GroupBy(row => ReactionName(row.Text("content"))).Where(group => group.Key != null)
            .Select(group => Reaction(group.Key!, group.LongCount(),
                viewer != null && group.Any(row => row["user"].Field("login") == viewer))));
    }

    private async Task<List<JsonObject>> LinesAsync(IEnumerable<JsonObject> reviews)
    {
        var lines = new List<JsonObject>();
        foreach (var batch in reviews.Where(review => review.CountValue("comments_count") is > 0).Chunk(4))
        {
            var pages = await Task.WhenAll(batch.Select(review => Get($"{Pull}/reviews/{Escape(review.Identity())}/comments")));
            foreach (var page in pages) lines.AddRange(page.Rows());
        }
        return lines;
    }

    internal override async Task<JsonObject> ConversationAsync()
    {
        var pr = await Get(Pull);
        var repo = await Get(Repository);
        string? viewer = ViewerId(await ViewerAsync());
        bool author = viewer != null && viewer == pr["user"].Field("login");
        bool signed = viewer != null && !repo.Yes("archived");
        bool writes = signed && Writes(repo);
        bool update = signed && (author || writes);
        bool threads = await GiteaAsync();
        var (issues, complete) = await ListAsync($"{Issue}/comments");
        var (reviews, reviewsComplete) = await ListAsync($"{Pull}/reviews");
        var lines = await LinesAsync(reviews);
        var description = Comment("pr", User(pr["user"]), pr.Text("body"), pr.Text("created_at"), null, pr.Field("html_url"),
            update, signed, reactions: await ReactionsAsync(Issue, viewer));
        var comments = new List<JsonObject>();
        foreach (var batch in issues.Chunk(4))
        {
            var messages = await Task.WhenAll(batch.Select(async issue =>
            {
                bool edit = signed && (writes || viewer == issue["user"].Field("login"));
                return Message(issue, edit, signed, await ReactionsAsync($"{Repository}/issues/comments/{Escape(issue.Identity())}", viewer));
            }));
            comments.AddRange(messages);
        }
        foreach (var review in reviews)
        {
            string? state = Verdict(review);
            if (state == null || state is "commented" or "pending" && string.IsNullOrWhiteSpace(review.Field("body"))) continue;
            comments.Add(Comment("review-" + review.Identity(), User(review["user"]), review.Text("body"), review.Text("submitted_at"),
                null, review.Field("html_url"), review: state));
        }
        return Conversation(Api.AccountId(viewer), Capabilities(Kind, threads),
            Permissions(update, Verdicts(signed, author), writes, update), description, comments,
            Threads(lines, signed && threads, update && threads), complete && reviewsComplete,
            pr["labels"].Rows().Select(IssueLabel), Reviewers(pr, reviews));
    }
}
