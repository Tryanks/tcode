using System.Globalization;
using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;

namespace Tcode.Host.Forges;

internal sealed partial class AzureForge
{
    private static ulong NumericId(string input) =>
        ulong.TryParse(input, NumberStyles.None, CultureInfo.InvariantCulture, out var n) && n > 0 ? n : throw ForgeFailure.Invalid();

    private static string IdentityPath(string id) => id.Length != 0 && id.All(ch => char.IsAsciiHexDigit(ch) || ch == '-')
        ? id : throw ForgeFailure.Invalid("Invalid Azure DevOps identity.");

    private async Task<string> VoterAsync() => IdentityPath(ViewerId(await ViewerAsync()) ?? throw ForgeFailure.NoCredential());

    internal static JsonObject CompletionOptions(JsonNode pr, string number, string method, bool removeCredits)
    {
        var options = pr["completionOptions"]?.DeepClone().AsObject() ?? [];
        options.Remove("bypassPolicy");
        options.Remove("bypassReason");
        options.Remove("squashMerge");
        options["mergeStrategy"] = method switch
        {
            "merge" => "noFastForward", "squash" => "squash", "rebase" => "rebase", _ => throw ForgeFailure.Invalid()
        };
        if (removeCredits && method != "rebase")
        {
            var message = $"Merged PR {number}: {pr.Field("title")}";
            if (!string.IsNullOrWhiteSpace(pr.Field("description"))) message += "\n\n" + pr.Field("description");
            options["mergeCommitMessage"] = MergeCredits.Remove(message);
        }
        return options;
    }

    private async Task<JsonObject> MergeAsync(JsonObject args)
    {
        string method = args.Required("method");
        var options = CompletionOptions((await ObserveAsync()).Source, Number, method, args.Yes("remove_credits"));
        if (args.Yes("auto"))
        {
            var viewer = await VoterAsync();
            await SendAsync(HttpMethod.Patch, Versioned(Pull), new JsonObject
            {
                ["autoCompleteSetBy"] = new JsonObject { ["id"] = viewer }, ["completionOptions"] = options
            });
            return AutoMerge(method);
        }
        var result = await Write(HttpMethod.Patch, Versioned(Pull), new JsonObject
        {
            ["status"] = "completed", ["lastMergeSourceCommit"] = new JsonObject { ["commitId"] = args.Required("head") },
            ["completionOptions"] = options
        });
        return result.Field("status") == "completed" ? Applied() : Wire.Tag("uncertain");
    }

    private async Task<JsonObject> ChangeReviewersAsync(JsonObject args)
    {
        var pr = await Get(Versioned(Pull));
        var held = pr["reviewers"].Rows().Select(user => user.Field("id")).ToHashSet(StringComparer.OrdinalIgnoreCase);
        var steps = new List<(string, Func<Task>)>();
        foreach (var (add, person) in Changes(args))
        {
            string id = IdentityPath(person.AsObject().Required("id"));
            if (add && held.Contains(id)) continue;
            string path = Versioned($"{Pull}/reviewers/{id}");
            var body = new JsonObject { ["id"] = id, ["vote"] = 0, ["isRequired"] = false };
            steps.Add((person.AsObject().Required("login"), () => add ? SendAsync(HttpMethod.Put, path, body) : SendAsync(HttpMethod.Delete, path)));
        }
        return await SequentialAsync(steps);
    }

    private Task<JsonObject> ChangeLabelsAsync(JsonObject args)
    {
        var steps = new List<(string, Func<Task>)>();
        foreach (var (add, raw) in Changes(args))
        {
            string name = raw.GetValue<string>();
            if (string.IsNullOrWhiteSpace(name)) throw ForgeFailure.Invalid();
            string path = Versioned(add ? $"{Pull}/labels" : $"{Pull}/labels/{Escape(name)}", true);
            steps.Add((name, () => add
                ? SendAsync(HttpMethod.Post, path, new JsonObject { ["name"] = name })
                : SendAsync(HttpMethod.Delete, path)));
        }
        return SequentialAsync(steps);
    }

    private static JsonObject NewThread(string body) => new()
    {
        ["comments"] = new JsonArray(new JsonObject { ["parentCommentId"] = 0, ["content"] = body, ["commentType"] = 1 }),
        ["status"] = 1
    };

    internal static JsonObject LineThread(JsonObject item, ReviewFile file, long iteration, long? tracking)
    {
        var thread = NewThread(item.Required("body"));
        var side = item.Required("side");
        var end = item.CountValue("end_line") ?? throw ForgeFailure.Invalid();
        var line = file.Line(side, end) ?? throw ForgeFailure.Invalid("The selected line is outside the patch.");
        string prefix = side == "new" ? "right" : "left";
        thread["threadContext"] = new JsonObject
        {
            ["filePath"] = "/" + file.Path,
            [prefix + "FileStart"] = new JsonObject { ["line"] = item.CountValue("start_line"), ["offset"] = 1 },
            [prefix + "FileEnd"] = new JsonObject { ["line"] = end, ["offset"] = line.Text.EnumerateRunes().Count() }
        };
        var context = new JsonObject
        {
            ["iterationContext"] = new JsonObject { ["firstComparingIteration"] = iteration, ["secondComparingIteration"] = iteration }
        };
        if (tracking != null) context["changeTrackingId"] = tracking;
        thread["pullRequestThreadContext"] = context;
        return thread;
    }

    private async Task<JsonObject> SubmitAsync(JsonObject args, JsonObject? draft)
    {
        var steps = new List<(string, Func<Task>)>();
        foreach (var item in draft?["comments"].Rows() ?? [])
        {
            var source = await LatestAsync();
            if (source.Iteration.Head != args.Field("head")) return Stale(source.Iteration.Head);
            var file = anchors?.Find(item) ?? throw ForgeFailure.Invalid();
            var tracking = source.Changes.FirstOrDefault(change => change.Path == file.Path)?.Tracking;
            var thread = LineThread(item, file, source.Iteration.Id, tracking);
            steps.Add((ReviewDrafts.CommentName(item), () => SendAsync(HttpMethod.Post, Versioned($"{Pull}/threads"), thread)));
        }
        if (!string.IsNullOrWhiteSpace(draft.Field("body")))
            steps.Add(("summary", () => SendAsync(HttpMethod.Post, Versioned($"{Pull}/threads"), NewThread(draft.Text("body")))));
        if (args.Field("verdict") != "comment")
        {
            var viewer = await VoterAsync();
            bool approve = args.Field("verdict") == "approve";
            steps.Add((approve ? "approval" : "request changes", () => SendAsync(HttpMethod.Put, Versioned($"{Pull}/reviewers/{viewer}"),
                new JsonObject { ["vote"] = approve ? 10 : -5 })));
        }
        return await SequentialAsync(steps);
    }

    protected override async Task<JsonObject> ExecuteAsync(string action, JsonObject args, JsonObject? draft)
    {
        Task Patch(JsonObject body) => SendAsync(HttpMethod.Patch, Versioned(Pull), body);
        switch (action)
        {
            case "comment": await SendAsync(HttpMethod.Post, Versioned($"{Pull}/threads"), NewThread(args.Required("body"))); break;
            case "submit_review": return await SubmitAsync(args, draft);
            case "reply_to_thread":
                await SendAsync(HttpMethod.Post, Versioned($"{Pull}/threads/{NumericId(args.Required("thread_id"))}/comments"),
                    new JsonObject { ["parentCommentId"] = 1, ["content"] = args.Required("body"), ["commentType"] = 1 });
                break;
            case "resolve_thread":
                await SendAsync(HttpMethod.Patch, Versioned($"{Pull}/threads/{NumericId(args.Required("thread_id"))}"),
                    new JsonObject { ["status"] = args.Yes("resolved") ? "fixed" : "active" });
                break;
            case "edit_comment":
                if (args.Required("comment_id").Split(':') is not [var thread, var comment]) throw ForgeFailure.Invalid();
                await SendAsync(HttpMethod.Patch, Versioned($"{Pull}/threads/{NumericId(thread)}/comments/{NumericId(comment)}"),
                    new JsonObject { ["content"] = args.Required("body") });
                break;
            case "edit": await Patch(EditFields(args, "description")); break;
            case "set_labels": return await ChangeLabelsAsync(args);
            case "set_reviewers": return await ChangeReviewersAsync(args);
            case "ready_for_review":
            case "convert_to_draft": await Patch(new JsonObject { ["isDraft"] = action == "convert_to_draft" }); break;
            case "close":
            case "reopen": await Patch(new JsonObject { ["status"] = action == "close" ? "abandoned" : "active" }); break;
            case "merge": return await MergeAsync(args);
            case "disable_auto_merge":
                await Patch(new JsonObject { ["autoCompleteSetBy"] = new JsonObject { ["id"] = Guid.Empty.ToString("D") } });
                break;
            default: throw ForgeFailure.Unsupported();
        }
        return Applied();
    }
}
