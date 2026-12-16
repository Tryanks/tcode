using System.Globalization;
using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;
using static Tcode.Host.Forges.ReviewWire;

namespace Tcode.Host.Forges;

internal sealed partial class ForgejoForge
{
    private static ulong NumericId(string id) => ulong.TryParse(id, NumberStyles.None, CultureInfo.InvariantCulture, out var n) && n > 0
        ? n : throw ForgeFailure.Invalid();

    private async Task<string> IssueCommentAsync(string raw)
    {
        string path = $"{Repository}/issues/comments/{NumericId(raw)}";
        var comment = await OptionalGet(path, 404);
        bool OnPull(string field) => comment.Field(field)?.EndsWith($"/{Number}", StringComparison.Ordinal) == true;
        return OnPull("issue_url") || OnPull("pull_request_url") ? path : throw ForgeFailure.Foreign();
    }

    private async Task<ulong> OwnedLineAsync(string raw)
    {
        var id = NumericId(raw);
        if (!await GiteaAsync()) throw ForgeFailure.Unsupported();
        var (reviews, _) = await ListAsync($"{Pull}/reviews");
        var matches = (await LinesAsync(reviews)).Any(line => line.Field("id") == raw);
        return matches ? id : throw ForgeFailure.Foreign();
    }

    internal static JsonObject ReviewBody(JsonObject args, JsonObject? draft)
    {
        var comments = new JsonArray();
        foreach (var row in draft?["comments"].Rows() ?? [])
        {
            comments.Add(new JsonObject
            {
                ["path"] = row.Required("path"), ["body"] = row.Required("body"),
                [row.Field("side") == "new" ? "new_position" : "old_position"] = row.CountValue("end_line")
            });
        }
        return new()
        {
            ["event"] = args.Field("verdict") switch
            {
                "approve" => "APPROVED", "comment" => "COMMENT", "request_changes" => "REQUEST_CHANGES", _ => throw ForgeFailure.Invalid()
            },
            ["commit_id"] = args.Required("head"), ["body"] = draft.Text("body"), ["comments"] = comments
        };
    }

    private Task<JsonObject> ChooseAsync(string action, JsonObject args)
    {
        var operations = new List<(string, Func<Task>)>();
        foreach (var (add, item) in Changes(args))
        {
            if (action == "set_labels")
            {
                string label = item.GetValue<string>();
                ulong id = NumericId(label);
                operations.Add((label, () => add
                    ? SendAsync(HttpMethod.Post, $"{Issue}/labels", new JsonObject { ["labels"] = new JsonArray(id) })
                    : SendAsync(HttpMethod.Delete, $"{Issue}/labels/{id}")));
            }
            else
            {
                string login = item.AsObject().Required("id");
                operations.Add((login, () => SendAsync(add ? HttpMethod.Post : HttpMethod.Delete, $"{Pull}/requested_reviewers",
                    new JsonObject { ["reviewers"] = new JsonArray(login) })));
            }
        }
        return SequentialAsync(operations);
    }

    protected override async Task<JsonObject> ExecuteAsync(string action, JsonObject args, JsonObject? draft)
    {
        var body = new JsonObject { ["body"] = args.Field("body") };
        switch (action)
        {
            case "comment": await SendAsync(HttpMethod.Post, $"{Issue}/comments", body); break;
            case "submit_review": await SendAsync(HttpMethod.Post, $"{Pull}/reviews", ReviewBody(args, draft)); break;
            case "reply_to_thread":
                var root = await OwnedLineAsync(args.Required("thread_id"));
                await SendAsync(HttpMethod.Post, $"{Pull}/comments/{root}/replies", body);
                break;
            case "resolve_thread":
                var id = await OwnedLineAsync(args.Required("thread_id"));
                var verb = args.Yes("resolved") ? "resolve" : "unresolve";
                await SendAsync(HttpMethod.Post, $"{Repository}/pulls/comments/{id}/{verb}");
                break;
            case "react":
                var subject = args.Required("subject_id");
                var path = subject == "pr" ? Issue : await IssueCommentAsync(subject);
                await SendAsync(args.Yes("reacted") ? HttpMethod.Post : HttpMethod.Delete, $"{path}/reactions",
                    new JsonObject { ["content"] = ReactionApi(args.Required("content")) });
                break;
            case "edit_comment": await SendAsync(HttpMethod.Patch, await IssueCommentAsync(args.Required("comment_id")), body); break;
            case "edit": await SendAsync(HttpMethod.Patch, Pull, EditFields(args, "body")); break;
            case "set_labels":
            case "set_reviewers": return await ChooseAsync(action, args);
            case "close":
            case "reopen": await SendAsync(HttpMethod.Patch, Pull, new JsonObject { ["state"] = action == "close" ? "closed" : "open" }); break;
            case "update_branch":
                var pr = (await ObserveAsync()).Source;
                if (pr.Field("merge_base") is { } mergeBase && mergeBase == pr["base"].Field("sha")) return Wire.Tag("up_to_date");
                await SendAsync(HttpMethod.Post, $"{Pull}/update?style={(args.Yes("rebase") ? "rebase" : "merge")}");
                break;
            case "merge":
                if (args.Yes("auto")) throw ForgeFailure.Unsupported();
                await SendAsync(HttpMethod.Post, $"{Pull}/merge", new JsonObject
                {
                    [await GiteaAsync() ? "do" : "Do"] = args.Required("method"), ["head_commit_id"] = args.Required("head")
                });
                break;
            default: throw ForgeFailure.Unsupported();
        }
        return Applied();
    }
}
