using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;
using static Tcode.Host.Forges.ReviewWire;

namespace Tcode.Host.Forges;

internal sealed partial class GitHubForge
{
    private const string CommentFields = """
        id body createdAt lastEditedAt url author { login avatarUrl(size:64) }
        viewerCanUpdate viewerCanReact reactionGroups { content viewerHasReacted reactors { totalCount } }
        """;

    private const string ReviewerFields = """
        reviewRequests(first:100) { nodes { requestedReviewer {
            ... on User { login name avatarUrl(size:64) }
            ... on Bot { login avatarUrl(size:64) }
            ... on Team { slug combinedSlug name avatarUrl }
        } } }
        """;

    private static JsonObject ReadComment(JsonObject item, bool review = false)
    {
        var reactions = new JsonArray();
        foreach (var group in item["reactionGroups"].Rows())
        {
            var count = group["reactors"].CountValue("totalCount") ?? 0;
            if (ReactionName(group.Text("content")) is { } name && count > 0)
                reactions.Add(Reaction(name, count, group.Yes("viewerHasReacted")));
        }
        return Comment(item.Required("id"), User(item["author"]), item.Text("body"),
            item.Field("submittedAt") ?? item.Text("createdAt"), item.Field("lastEditedAt"), item.Field("url"),
            item.Yes("viewerCanUpdate"), item.Yes("viewerCanReact"), review ? item.Field("state")?.ToLowerInvariant() : null, reactions);
    }

    private static JsonObject ReadDiscussion(JsonObject item)
    {
        string path = item.Text("path");
        var comments = Nodes(item["comments"]).ToList();
        var first = comments.FirstOrDefault();
        var side = item.Field("diffSide") switch { "LEFT" => "old", "RIGHT" => "new", _ => null };
        var stale = item["line"] == null;
        var anchor = side == null ? null : Anchor(first?[stale ? "originalCommit" : "commit"].Field("oid"), path, side,
            item.CountValue(stale ? "originalStartLine" : "startLine"), item.CountValue(stale ? "originalLine" : "line"));
        bool resolved = item.Yes("isResolved");
        return Discussion(item.Required("id"), path, Items(comments.Select(comment => ReadComment(comment))), anchor, resolved,
            item.Yes("isOutdated"), item.Yes("viewerCanReply"), item.Yes(resolved ? "viewerCanUnresolve" : "viewerCanResolve"),
            first.Field("diffHunk"), item["comments"].CountValue("totalCount"), Cursor(item["comments"]));
    }

    private static JsonObject? ParseReviewer(JsonNode? entry) =>
        entry.Field("slug") is { } slug && entry.Field("combinedSlug") is { } display ? Reviewer(slug, $"@{display}", true)
        : entry.Field("login") is { } login ? Reviewer(login, login) : null;

    private static IEnumerable<JsonObject> ParseReviewers(JsonObject pr)
    {
        var known = new Dictionary<string, JsonObject>(StringComparer.OrdinalIgnoreCase);
        foreach (var entry in Nodes(pr["latestReviews"]))
        {
            if (entry.Field("state") is not ("APPROVED" or "CHANGES_REQUESTED" or "COMMENTED")) continue;
            var user = entry["author"];
            if (ParseReviewer(user) is not { } person) continue;
            known[person.Required("login")] = Requested(person, user.Field("avatarUrl"), entry.Field("state")?.ToLowerInvariant());
        }
        foreach (var entry in Nodes(pr["reviewRequests"]))
        {
            var user = entry["requestedReviewer"];
            if (ParseReviewer(user) is not { } person) continue;
            known[person.Required("login")] = Requested(person, user.Field("avatarUrl"));
        }
        return known.Values;
    }

    private static JsonObject ParseLabel(JsonObject row)
        => Label(row.Required("name"), row.Required("name"), row.Field("color"), row.Field("description"));

    internal override async Task<JsonObject> ConversationAsync()
    {
        var comments = new List<JsonObject>();
        var threads = new List<JsonObject>();
        string? commentCursor = null, reviewCursor = null, threadCursor = null;
        JsonObject? repository = null;
        for (int page = 0; page < 10; page++)
        {
            var data = await QueryAsync(CommentFields + ReviewerFields +
                " viewerDidAuthor labels(first:100) { nodes { name color description } } " +
                " latestReviews(first:100) { nodes { state author { login avatarUrl(size:64) } } } " +
                " comments(first:100, after:$comments) @include(if:$withComments) { pageInfo { hasNextPage endCursor } nodes { " +
                CommentFields + " } } " +
                " reviews(first:100, after:$reviews) @include(if:$withReviews) { pageInfo { hasNextPage endCursor } nodes { " +
                CommentFields + " state submittedAt } }",
                ",$comments:String,$reviews:String,$withComments:Boolean!,$withReviews:Boolean!",
                new()
                {
                    ["comments"] = commentCursor, ["reviews"] = reviewCursor, ["withComments"] = page == 0 || commentCursor != null,
                    ["withReviews"] = page == 0 || reviewCursor != null
                }, "viewerPermission");
            var pr = Pr(data);
            repository ??= data["repository"]!.AsObject();
            comments.AddRange(Nodes(pr["comments"]).Select(item => ReadComment(item)));
            comments.AddRange(Nodes(pr["reviews"]).Where(item => item.Field("state") is not ("PENDING" or "COMMENTED") ||
                !string.IsNullOrWhiteSpace(item.Field("body"))).Select(item => ReadComment(item, true)));
            commentCursor = Cursor(pr["comments"]);
            reviewCursor = Cursor(pr["reviews"]);
            if (commentCursor == null && reviewCursor == null) break;
        }
        for (int page = 0; page < 10; page++)
        {
            var data = await QueryAsync("reviewThreads(first:100,after:$after) { pageInfo {hasNextPage endCursor} nodes { " +
                "id isResolved isOutdated path line startLine originalLine originalStartLine diffSide viewerCanReply viewerCanResolve viewerCanUnresolve " +
                "comments(first:10) { totalCount pageInfo {hasNextPage endCursor} nodes { " + CommentFields +
                " diffHunk commit {oid} originalCommit {oid} } } } }", ",$after:String", new() { ["after"] = threadCursor });
            var collection = Pr(data)["reviewThreads"];
            threads.AddRange(Nodes(collection).Select(ReadDiscussion));
            threadCursor = Cursor(collection);
            if (threadCursor == null) break;
        }
        var header = repository!["pullRequest"]!.AsObject();
        bool write = Writes(repository);
        var rights = Permissions(header.Yes("viewerCanUpdate"),
            header.Yes("viewerDidAuthor") ? ["comment"] : ["comment", "approve", "request_changes"],
            write || repository.Field("viewerPermission") == "TRIAGE", write);
        var complete = commentCursor == null && reviewCursor == null && threadCursor == null;
        return Conversation(await AccountAsync(), Capabilities(Kind), rights, ReadComment(header), comments, threads,
            complete, Nodes(header["labels"]).Select(ParseLabel), ParseReviewers(header));
    }

    protected override async Task<JsonObject> RepliesAsync(JsonObject args)
    {
        var response = await QueryAsync("id", ",$thread:ID!,$cursor:String", new()
        {
            ["thread"] = args.Required("thread_id"), ["cursor"] = args.Required("after")
        }, extra: "node(id:$thread) { ... on PullRequestReviewThread { pullRequest { id } " +
            " comments(first:100,after:$cursor) { pageInfo { hasNextPage endCursor } nodes { " + CommentFields + " } } } }");
        if (response["node"]?["pullRequest"].Field("id") != Pr(response).Required("id")) throw ForgeFailure.Foreign();
        var collection = response["node"]!["comments"];
        return new JsonObject { ["comments"] = Items(Nodes(collection).Select(row => ReadComment(row))), ["after"] = Cursor(collection) };
    }

    internal static void AddReplies(JsonObject thread, JsonObject replies)
    {
        var comments = thread["comments"]!.AsArray();
        var received = comments.Rows().Select(row => row.Required("id")).ToHashSet(StringComparer.Ordinal);
        foreach (var reply in replies["comments"].Rows())
            if (received.Add(reply.Required("id"))) comments.Add(reply.DeepClone());
        thread["replies_after"] = replies.Field("after");
    }

    internal override async Task<JsonObject?> ActivityAsync()
    {
        var activity = await ConversationAsync();
        if (!activity.Yes("complete")) return null;
        foreach (var thread in activity["threads"].Rows())
        {
            var visited = new HashSet<string>(StringComparer.Ordinal);
            while (thread.Field("replies_after") is { } after)
            {
                if (visited.Count == 10 || !visited.Add(after)) return null;
                AddReplies(thread, await RepliesAsync(new() { ["thread_id"] = thread.Required("id"), ["after"] = after }));
            }
            if (thread["comments"]!.AsArray().Count < thread.CountValue("total_comments")) return null;
        }
        return activity;
    }

    protected override async Task<JsonObject> ViewedAsync()
    {
        string? cursor = null;
        var files = new JsonArray();
        for (int page = 0; page < 5; page++)
        {
            var data = await QueryAsync("files(first:100, after:$after) { pageInfo { hasNextPage endCursor } nodes { path viewerViewedState } }",
                ",$after:String", new() { ["after"] = cursor });
            var collection = Pr(data)["files"];
            foreach (var row in Nodes(collection)) files.Add(new JsonArray(row.Required("path"), row.Text("viewerViewedState", "UNVIEWED").ToLowerInvariant()));
            cursor = Cursor(collection);
            if (cursor == null) break;
        }
        return new JsonObject { ["files"] = files, ["complete"] = cursor == null };
    }

    internal override async Task SetViewedAsync(string[] paths, bool viewed)
    {
        var id = Pr(await QueryAsync("id")).Required("id");
        foreach (var chunk in paths.Distinct().Chunk(50))
        {
            var parameters = new StringBuilder("$id:ID!");
            var actions = new StringBuilder();
            string operation = viewed ? "markFileAsViewed" : "unmarkFileAsViewed";
            var variables = new JsonObject { ["id"] = id };
            for (int i = 0; i < chunk.Length; ++i)
            {
                variables[$"p{i}"] = chunk[i];
                parameters.Append($",$p{i}:String!");
                actions.Append($"f{i}:{operation}(input:{{pullRequestId:$id,path:$p{i}}}){{clientMutationId}} ");
            }
            await GraphAsync($"mutation MarkFiles({parameters}){{{actions}}}", variables, true);
        }
    }

    protected override async Task<JsonObject> LabelsAsync()
    {
        string? cursor = null;
        var available = new List<JsonObject>();
        for (int page = 0; page < 10; page++)
        {
            var data = await QueryAsync("labels(first:100) { nodes { name } }", ",$after:String",
                new() { ["after"] = cursor }, "labels(first:100, after:$after) {pageInfo {hasNextPage endCursor} nodes {name color description}}");
            var applied = Nodes(Pr(data)["labels"]).Select(label => label.Field("name")).ToHashSet();
            var labels = data["repository"]!["labels"];
            foreach (var row in Nodes(labels))
            {
                var label = ParseLabel(row);
                label["applied"] = applied.Contains(label.Field("id"));
                available.Add(label);
            }
            cursor = Cursor(labels);
            if (cursor == null) break;
        }
        return Candidates("labels", available, cursor == null);
    }

    protected override async Task<JsonObject> ReviewersAsync()
    {
        var data = await QueryAsync("author {login} " + ReviewerFields, repository:
            "assignableUsers(first:100) { pageInfo {hasNextPage} nodes {login name avatarUrl} }");
        var pr = Pr(data);
        var assignable = data["repository"]!["assignableUsers"];
        var known = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var available = new List<JsonObject>();
        foreach (var (row, requested) in Nodes(pr["reviewRequests"]).Select(request => (request["requestedReviewer"]!, true))
            .Concat(Nodes(assignable).Select(entry => ((JsonNode)entry, false))))
        {
            if (ParseReviewer(row) is not { } person || !requested && person.Field("login") == pr["author"].Field("login")
                || !known.Add(person.Required("login"))) continue;
            available.Add(Candidate(person, row.Field("name"), row.Field("avatarUrl"), requested));
        }
        return Candidates("reviewers", available, !assignable!["pageInfo"].Yes("hasNextPage"));
    }
}
