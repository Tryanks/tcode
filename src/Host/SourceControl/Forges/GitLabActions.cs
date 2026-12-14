using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;
using static Tcode.Host.Forges.ReviewWire;

namespace Tcode.Host.Forges;

internal sealed partial class GitLabForge
{
    internal static List<string> Methods(JsonNode project)
    {
        var methods = new List<string>();
        if (project.Field("squash_option") != "always")
        {
            if (project.Field("merge_method") == "merge") methods.Add("merge");
            if (project.Field("merge_method") is "ff" or "rebase_merge") methods.Add("rebase");
        }
        if (project.Field("squash_option") is "always" or "default_on" or "default_off") methods.Add("squash");
        return methods;
    }

    internal override async Task<JsonObject> ActionStateAsync()
    {
        var summary = await ObserveAsync();
        var mr = summary.Source;
        var methods = Methods(await Get(Project));
        JsonNode? permissions = Api.Authorization == null ? null :
            (await FieldsAsync("userPermissions { updateMergeRequest pushToSourceBranch }"))["userPermissions"];
        bool auto = summary.Snapshot.Field("state") == "open" && mr.Yes("merge_when_pipeline_succeeds");
        var method = mr.Yes("squash_on_merge") ? "squash" : methods.FirstOrDefault(m => m != "squash") ?? "merge";
        var state = mr.Yes("draft") ? "draft" : summary.Snapshot.Field("mergeability") == "conflicting" ? "dirty" :
            mr.Field("detailed_merge_status") switch
            {
                "mergeable" => summary.Checks.Any(check => check.Status != "success") ? "unstable" : "clean",
                "draft_status" => "draft", "need_rebase" => "behind",
                "checking" or "unchecked" or "preparing" or "approvals_syncing" or "not_open" or "" or null => "unknown",
                _ => "blocked"
            };
        return ActionState(summary, Capabilities(Kind), state, methods, permissions.Yes("updateMergeRequest"),
            permissions.Yes("pushToSourceBranch"), mr["user"].Yes("can_merge"), true, auto ? method : null,
            mr.CountValue("diverged_commits_count"));
    }

    private async Task<JsonObject> MergeAsync(JsonObject args)
    {
        string method = args.Required("method"), head = args.Required("head");
        if (!Methods(await Get(Project)).Contains(method)) throw ForgeFailure.Invalid();
        bool squash = method == "squash";
        var body = new JsonObject { ["sha"] = head, ["squash"] = squash, ["auto_merge"] = args.Yes("auto") };
        if (args.Yes("remove_credits") && method != "rebase")
        {
            var message = await FieldsAsync("diffHeadSha defaultMergeCommitMessage defaultSquashCommitMessage");
            if (message.Field("diffHeadSha") != head) return Stale(message.Text("diffHeadSha"));
            var original = message.Field(squash ? "defaultSquashCommitMessage" : "defaultMergeCommitMessage")
                ?? throw new ForgeFailure("failed", "Missing default merge commit message.");
            string cleaned = MergeCredits.Remove(original);
            if (cleaned != original) body[squash ? "squash_commit_message" : "merge_commit_message"] = cleaned;
        }
        var result = await Write(HttpMethod.Put, $"{MergeRequest}/merge", body);
        return result.Field("state") != "merged" && result.Yes("merge_when_pipeline_succeeds") ? AutoMerge(method) : Applied();
    }

    internal static JsonObject Position(JsonNode refs, ReviewFile file, JsonObject item)
    {
        var coordinate = file.Line(item.Required("side"), item.CountValue("end_line") ?? 0) ?? throw ForgeFailure.Invalid();
        var position = new JsonObject
        {
            ["position_type"] = "text", ["base_sha"] = refs.Identity("base_sha"), ["start_sha"] = refs.Identity("start_sha"),
            ["head_sha"] = refs.Identity("head_sha"), ["old_path"] = file.Previous ?? file.Path, ["new_path"] = file.Path
        };
        if (coordinate.Old != null) position["old_line"] = coordinate.Old;
        if (coordinate.New != null) position["new_line"] = coordinate.New;
        return position;
    }

    private async Task<JsonObject> ReviewAsync(JsonObject args, JsonObject? draft)
    {
        if (args.Field("verdict") == "request_changes") throw ForgeFailure.Invalid();
        var steps = new List<(string, Func<Task>)>();
        foreach (var item in draft?["comments"].Rows() ?? [])
        {
            var refs = (await DetailsAsync())["diff_refs"] ?? throw ForgeFailure.Invalid();
            if (refs.Field("head_sha") != args.Field("head")) return Stale(refs.Text("head_sha"));
            var file = (await EntireDiffAsync()).Find(item) ?? throw ForgeFailure.Invalid();
            var comment = new JsonObject { ["body"] = item.Required("body"), ["position"] = Position(refs, file, item) };
            steps.Add((ReviewDrafts.CommentName(item), () => Write(HttpMethod.Post, $"{MergeRequest}/discussions", comment)));
        }
        if (!string.IsNullOrWhiteSpace(draft.Field("body")))
            steps.Add(("summary", () => Write(HttpMethod.Post, $"{MergeRequest}/notes", new JsonObject { ["body"] = draft.Text("body") })));
        if (args.Field("verdict") == "approve")
            steps.Add(("approval", () => Write(HttpMethod.Post, $"{MergeRequest}/approve", new JsonObject { ["sha"] = args.Text("head") })));
        return await SequentialAsync(steps);
    }

    private async Task ChangeReviewerAsync(bool add, string username)
    {
        const string query = """
            mutation($input:MergeRequestSetReviewersInput!) {
                mergeRequestSetReviewers(input:$input) { errors mergeRequest { reviewers { nodes { username } } } }
            }
            """;
        var data = await GraphAsync(query, new()
        {
            ["input"] = new JsonObject
            {
                ["projectPath"] = Key.Repository, ["iid"] = Number, ["reviewerUsernames"] = new JsonArray(username),
                ["operationMode"] = add ? "APPEND" : "REMOVE"
            }
        }, mutation: true);
        var result = data["mergeRequestSetReviewers"];
        var assigned = result?["mergeRequest"]?["reviewers"]?["nodes"];
        if (assigned == null || assigned.Rows().Any(user => string.Equals(user.Field("username"), username,
            StringComparison.OrdinalIgnoreCase)) != add)
            throw new ForgeFailure("refused", result?["errors"]?.AsArray().FirstOrDefault()?.ToString() ?? "Reviewer could not be changed.");
    }

    private async Task ReactAsync(JsonObject args)
    {
        var id = args.Required("subject_id");
        Subject(await ConversationAsync(), id, includeDescription: true);
        var path = id == "pr" ? $"{MergeRequest}/award_emoji" : $"{MergeRequest}/notes/{Escape(id)}/award_emoji";
        var name = args.Required("content") switch
        {
            "thumbs_up" => "thumbsup", "thumbs_down" => "thumbsdown", "laugh" => "laughing", "hooray" => "tada",
            "confused" or "heart" or "rocket" or "eyes" => args.Required("content"), _ => throw ForgeFailure.Invalid()
        };
        if (args.Yes("reacted"))
        {
            await Write(HttpMethod.Post, path, new JsonObject { ["name"] = name });
            return;
        }
        var viewer = ViewerId(await ViewerAsync()) ?? throw ForgeFailure.NoCredential();
        var awards = await Get($"{path}?per_page=100");
        var mine = awards.Rows().FirstOrDefault(row => row.Field("name") == name &&
            string.Equals(viewer, row["user"].Field("username"), StringComparison.OrdinalIgnoreCase));
        if (mine != null) await Write(HttpMethod.Delete, $"{path}/{Escape(mine.Identity())}");
    }

    internal static string DraftTitle(string title, bool draft)
    {
        string[] markers = ["Draft:", "[Draft]", "(Draft)", "Draft - "];
        title = title.TrimStart();
        while (markers.FirstOrDefault(marker => title.StartsWith(marker, StringComparison.OrdinalIgnoreCase)) is { } prefix)
            title = title[prefix.Length..].TrimStart();
        return draft ? "Draft: " + title : title;
    }

    protected override async Task<JsonObject> ExecuteAsync(string action, JsonObject args, JsonObject? draft)
    {
        var body = new JsonObject { ["body"] = args.Field("body") };
        switch (action)
        {
            case "comment": await Write(HttpMethod.Post, $"{MergeRequest}/notes", body); break;
            case "submit_review": return await ReviewAsync(args, draft);
            case "reply_to_thread":
            case "resolve_thread":
                string id = args.Required("thread_id");
                Thread(await ConversationAsync(), id);
                var path = $"{MergeRequest}/discussions/{Escape(id)}";
                if (action == "reply_to_thread") await Write(HttpMethod.Post, $"{path}/notes", body);
                else await Write(HttpMethod.Put, path, new JsonObject { ["resolved"] = args.Yes("resolved") });
                break;
            case "edit_comment":
                string note = args.Required("comment_id");
                Subject(await ConversationAsync(), note);
                await Write(HttpMethod.Put, $"{MergeRequest}/notes/{Escape(note)}", body);
                break;
            case "react": await ReactAsync(args); break;
            case "edit": await Write(HttpMethod.Put, MergeRequest, EditFields(args, "description")); break;
            case "set_labels":
                var fields = new JsonObject();
                foreach (var group in Changes(args).GroupBy(pair => pair.Added))
                {
                    var names = group.Select(pair => pair.Value.GetValue<string>()).ToList();
                    if (names.Any(name => string.IsNullOrWhiteSpace(name) || name.Contains(','))) throw ForgeFailure.Invalid();
                    fields[group.Key ? "add_labels" : "remove_labels"] = string.Join(',', names);
                }
                await Write(HttpMethod.Put, MergeRequest, fields);
                break;
            case "set_reviewers":
                return await SequentialAsync(Changes(args).Select(pair =>
                {
                    string login = pair.Value.AsObject().Required("login");
                    return (login, (Func<Task>)(() => ChangeReviewerAsync(pair.Added, login)));
                }));
            case "ready_for_review":
            case "convert_to_draft":
                var current = await DetailsAsync();
                var desired = action == "convert_to_draft";
                if (current.Yes("draft") != desired)
                    await Write(HttpMethod.Put, MergeRequest, new JsonObject { ["title"] = DraftTitle(current.Text("title"), desired) });
                break;
            case "close":
            case "reopen": await Write(HttpMethod.Put, MergeRequest, new JsonObject { ["state_event"] = action }); break;
            case "update_branch" when args.Yes("rebase"):
                if ((await DetailsAsync()).CountValue("diverged_commits_count") == 0) return Wire.Tag("up_to_date");
                await Write(HttpMethod.Put, $"{MergeRequest}/rebase");
                return Wire.Tag("rebase_started");
            case "merge": return await MergeAsync(args);
            case "disable_auto_merge": await Write(HttpMethod.Post, $"{MergeRequest}/cancel_merge_when_pipeline_succeeds"); break;
            default: throw ForgeFailure.Unsupported();
        }
        return Applied();
    }
}
