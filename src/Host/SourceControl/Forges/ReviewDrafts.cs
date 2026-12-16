using System.Text.Json.Nodes;

namespace Tcode.Host.Forges;

internal static class ReviewDrafts
{
    internal static JsonObject? Find(SessionState session, PullKey key, string account)
        => session.Meta["pull_request_reviews"].Rows()
            .FirstOrDefault(item => PullKey.Parse(item["key"]) == key && item.Text("account") == account);

    internal static void Update(SessionState session, PullKey key, string account, JsonObject edit, ReviewPage? page = null)
    {
        var type = edit.Required("type");
        var data = edit["content"]?.AsObject() ?? new();
        var draft = Find(session, key, account);
        if (type == "discard")
        {
            if (draft != null) session.Meta["pull_request_reviews"]!.AsArray().Remove(draft);
            return;
        }
        if (type == "add_comment")
        {
            if (page == null || page.Head != data.Required("head") || page.Revision(data) != data.Required("revision"))
                throw ReviewPage.ChangedHead();
            if (!page.Complete && page.Find(data) == null)
                throw new ForgeFailure("too_large", "The file is missing from the incomplete diff.");
            if (!page.InDiff(data))
                throw new ForgeFailure("not_in_diff", "Choose a range inside the current diff.");
            if (draft?["comments"].Rows().Any() == true && draft.Field("head") != page.Head) throw ReviewPage.ChangedHead();
            if (string.IsNullOrWhiteSpace(data.Field("body"))) throw ForgeFailure.Invalid("Enter a review comment.");
        }
        if (draft == null)
        {
            if (type != "add_comment" && (type != "set_body" || data.Text("body").Length == 0)) return;
            draft = new JsonObject
            {
                ["key"] = key.ToJson(), ["account"] = account, ["head"] = "", ["body"] = "",
                ["comments"] = new JsonArray(), ["next_id"] = 1L, ["uncertain"] = false
            };
            PullRequestLinks.Array(session.Meta, "pull_request_reviews").Add(draft);
        }
        var comments = PullRequestLinks.Array(draft, "comments");
        switch (type)
        {
            case "set_body":
                draft["body"] = data.Text("body");
                break;
            case "add_comment":
                var next = draft.CountValue("next_id") ?? 1;
                draft["head"] = data.Required("head");
                comments.Add(new JsonObject
                {
                    ["id"] = next, ["revision"] = data.Required("revision"), ["path"] = data.Required("path"),
                    ["side"] = data.Required("side"), ["start_line"] = data.CountValue("start_line"),
                    ["end_line"] = data.CountValue("end_line"), ["body"] = data.Required("body"), ["placed"] = true
                });
                draft["next_id"] = next + 1;
                break;
            case "edit_comment":
            case "remove_comment":
                var id = data.CountValue("id") ?? throw ForgeFailure.Invalid();
                var comment = comments.Rows().FirstOrDefault(item => item.CountValue("id") == id);
                if (comment == null) throw ForgeFailure.Invalid("The draft comment was removed.");
                if (type == "remove_comment") comments.Remove(comment);
                else comment["body"] = data.Required("body");
                break;
            default:
                throw ForgeFailure.Invalid("Unknown draft operation.");
        }
        ClearEmpty(session, draft);
    }

    private static string? SelectedLines(JsonObject content, JsonObject anchor)
    {
        if (content.Field("type") != "text") return null;
        using var reader = new StringReader(content.Text("content"));
        var start = anchor.CountValue("start_line") ?? 0;
        var end = anchor.CountValue("end_line") ?? 0;
        if (start < 1 || end < start) return null;
        var lines = new List<string>();
        for (long i = 1; i <= end; ++i)
        {
            if (reader.ReadLine() is not { } line) return null;
            if (i >= start) lines.Add(line);
        }
        return string.Join('\n', lines);
    }

    internal static async Task<Dictionary<long, string?>> ReanchorAsync(JsonObject draft, ReviewPage page,
        Func<string, string, Task<JsonObject>> text)
    {
        var moved = new Dictionary<long, string?>();
        var cache = new Dictionary<(string, string), JsonObject>();
        async Task<string?> Excerpt(string revision, JsonObject comment)
        {
            string path = comment.Required("path");
            if (comment.Field("side") == "old" && page.Find(comment)?.Previous is { } previous) path = previous;
            var key = (revision, path);
            if (!cache.TryGetValue(key, out var content)) cache[key] = content = await text(revision, path);
            return SelectedLines(content, comment);
        }

        foreach (var comment in draft["comments"].Rows())
        {
            long id = comment.CountValue("id") ?? throw ForgeFailure.Invalid();
            if (!page.Complete && page.Find(comment) == null)
                throw new ForgeFailure("too_large", "Could not check all draft comments against the incomplete diff.");
            moved[id] = null;
            if (!comment.Yes("placed", true) || !page.InDiff(comment)) continue;
            var previous = comment.Required("revision");
            var revision = page.Revision(comment);
            if (previous == revision || await Excerpt(previous, comment) is { } before && before == await Excerpt(revision, comment))
                moved[id] = revision;
        }
        return moved;
    }

    internal static void Move(SessionState session, PullKey key, string account, string original, string head,
        Dictionary<long, string?> moved)
    {
        var draft = Find(session, key, account);
        if (draft == null || draft.Field("head") == head) return;
        if (draft.Text("head") != original) throw ReviewPage.ChangedHead();
        draft["head"] = head;
        foreach (var comment in draft["comments"].Rows())
        {
            if (comment.Yes("placed", true) && moved.GetValueOrDefault(comment.CountValue("id") ?? -1) is { } revision)
                comment["revision"] = revision;
            else comment["placed"] = false;
        }
    }

    internal static string CommentName(JsonObject comment) => $"{comment.Field("path")}:{comment.Field("end_line")}";

    internal static void Submitted(SessionState session, PullKey key, string account, JsonObject submitted, JsonObject outcome)
    {
        var draft = Find(session, key, account);
        if (draft == null || outcome.Field("type") == "rejected") return;
        bool all = outcome.Field("type") == "applied";
        var posted = outcome["content"]?["applied"]?.AsArray().Select(value => (string)value!).ToList() ?? [];
        foreach (var item in submitted["comments"].Rows())
        {
            if (!all && !posted.Remove(CommentName(item))) continue;
            var original = draft["comments"].Rows().FirstOrDefault(comment => comment.CountValue("id") == item.CountValue("id"));
            if (original != null && JsonNode.DeepEquals(original, item)) draft["comments"]!.AsArray().Remove(original);
        }
        if ((all || posted.Contains("summary")) && draft.Text("body") == submitted.Text("body")) draft["body"] = "";
        draft["uncertain"] = outcome.Field("type") == "uncertain" ||
            outcome["content"]?["failure"].Field("type") == "uncertain";
        ClearEmpty(session, draft);
    }

    private static void ClearEmpty(SessionState session, JsonObject draft)
    {
        if (draft.Text("body").Length == 0 && !draft["comments"].Rows().Any()) session.Meta["pull_request_reviews"]!.AsArray().Remove(draft);
    }
}
