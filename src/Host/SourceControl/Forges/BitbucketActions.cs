using System.Globalization;
using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;

namespace Tcode.Host.Forges;

internal sealed partial class BitbucketForge
{
    private static ulong Id(string value) => ulong.TryParse(value, NumberStyles.None, CultureInfo.InvariantCulture, out var id) && id > 0
        ? id : throw ForgeFailure.Invalid();

    private static JsonObject Body(string text) => new() { ["content"] = new JsonObject { ["raw"] = text } };

    internal static JsonObject ReviewerResult(JsonObject args, JsonNode result)
    {
        if (result["reviewers"] == null) return Wire.Tag("uncertain");
        var held = result["reviewers"].Rows().Select(person => person.Field("uuid")).ToHashSet();
        var applied = new JsonArray();
        var unapplied = new JsonArray();
        foreach (var (add, person) in Changes(args))
            (held.Contains(person.Field("id")) == add ? applied : unapplied).Add(person.Text("login"));
        if (unapplied.Count == 0) return Applied();
        var failure = ForgeFailure.Reject("refused", new JsonObject { ["messages"] = new JsonArray() });
        return applied.Count == 0 ? failure : Wire.Tag("partial", new JsonObject
        {
            ["applied"] = applied, ["unapplied"] = unapplied, ["failure"] = failure
        });
    }

    private async Task<JsonObject> RequestReviewersAsync(JsonObject args)
    {
        var current = await DetailsAsync();
        var wanted = current["reviewers"].Rows().Select(user => user.Required("uuid")).ToHashSet();
        foreach (var (add, item) in Changes(args).OrderBy(pair => pair.Added))
        {
            string id = item.AsObject().Required("id");
            if (add) wanted.Add(id);
            else wanted.Remove(id);
        }
        var body = new JsonObject { ["reviewers"] = Items(wanted.Select(id => new JsonObject { ["uuid"] = id })) };
        return ReviewerResult(args, await Write(HttpMethod.Put, Pull, body));
    }

    private async Task<JsonObject> MergeAsync(JsonObject args)
    {
        if (args.Yes("auto")) throw ForgeFailure.Unsupported();
        var pr = (await ObserveAsync()).Source;
        var body = new JsonObject
        {
            ["type"] = "pullrequest", ["merge_strategy"] = Strategy(args.Required("method")),
            ["close_source_branch"] = pr.Yes("close_source_branch")
        };
        var result = (await Api.SendAsync(HttpMethod.Post, $"{Pull}/merge", Cancel, body)).Check(true);
        if (result.Status == 202) return Wire.Tag("uncertain");
        try { return result.Json().Field("state") == "MERGED" ? Applied() : Wire.Tag("uncertain"); }
        catch (ForgeFailure) { return Wire.Tag("uncertain"); }
    }

    internal static JsonObject InlineBody(JsonObject comment)
    {
        var message = Body(comment.Required("body"));
        string field = comment.Field("side") == "new" ? "to" : "from";
        var range = new JsonObject { ["path"] = comment.Required("path"), [field] = comment.CountValue("end_line") };
        if (comment.CountValue("start_line") < comment.CountValue("end_line")) range["start_" + field] = comment.CountValue("start_line");
        message["inline"] = range;
        return message;
    }

    private Task<JsonObject> ReviewAsync(JsonObject args, JsonObject? draft)
    {
        var steps = new List<(string, Func<Task>)>();
        foreach (var comment in draft?["comments"].Rows() ?? [])
        {
            var body = InlineBody(comment);
            steps.Add((ReviewDrafts.CommentName(comment), () => SendAsync(HttpMethod.Post, $"{Pull}/comments", body)));
        }
        if (!string.IsNullOrWhiteSpace(draft.Field("body")))
            steps.Add(("summary", () => SendAsync(HttpMethod.Post, $"{Pull}/comments", Body(draft.Text("body")))));
        switch (args.Field("verdict"))
        {
            case "approve": steps.Add(("approval", () => SendAsync(HttpMethod.Post, $"{Pull}/approve"))); break;
            case "request_changes": steps.Add(("request changes", () => SendAsync(HttpMethod.Post, $"{Pull}/request-changes"))); break;
        }
        return SequentialAsync(steps);
    }

    protected override async Task<JsonObject> ExecuteAsync(string action, JsonObject args, JsonObject? draft)
    {
        switch (action)
        {
            case "comment": await SendAsync(HttpMethod.Post, $"{Pull}/comments", Body(args.Required("body"))); break;
            case "submit_review": return await ReviewAsync(args, draft);
            case "reply_to_thread":
                var body = Body(args.Required("body"));
                body["parent"] = new JsonObject { ["id"] = Id(args.Required("thread_id")) };
                await SendAsync(HttpMethod.Post, $"{Pull}/comments", body);
                break;
            case "resolve_thread":
                await SendAsync(args.Yes("resolved") ? HttpMethod.Post : HttpMethod.Delete,
                    $"{Pull}/comments/{Id(args.Required("thread_id"))}/resolve");
                break;
            case "edit_comment":
                await SendAsync(HttpMethod.Put, $"{Pull}/comments/{Id(args.Required("comment_id"))}", Body(args.Required("body")));
                break;
            case "edit": await SendAsync(HttpMethod.Put, Pull, EditFields(args, "description")); break;
            case "set_reviewers": return await RequestReviewersAsync(args);
            case "ready_for_review":
            case "convert_to_draft":
                await SendAsync(HttpMethod.Put, Pull, new JsonObject { ["draft"] = action == "convert_to_draft" });
                break;
            case "close": await SendAsync(HttpMethod.Post, $"{Pull}/decline"); break;
            case "merge": return await MergeAsync(args);
            default: throw ForgeFailure.Unsupported();
        }
        return Applied();
    }
}
