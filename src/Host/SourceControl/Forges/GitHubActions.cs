using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;
using static Tcode.Host.Forges.ReviewWire;

namespace Tcode.Host.Forges;

internal sealed partial class GitHubForge
{
    private async Task<JsonObject> MutationAsync(string operation, JsonObject input, string returned = "clientMutationId")
    {
        string type = char.ToUpperInvariant(operation[0]) + operation[1..] + "Input";
        var data = await GraphAsync($"mutation Update($input:{type}!) {{ {operation}(input:$input) {{ {returned} }} }}",
            new() { ["input"] = input }, mutation: true);
        return data[operation]?.AsObject() ?? throw new ForgeFailure("failed", "The operation could not be confirmed.", uncertain: true);
    }

    private async Task<string> SubjectTypeAsync(string id)
    {
        var result = await QueryAsync("id", ",$subject:ID!", new() { ["subject"] = id }, extra: """
            node(id:$subject) { __typename id
                ... on IssueComment { pullRequest {id} }
                ... on PullRequestReviewComment { pullRequest {id} }
                ... on PullRequestReview { pullRequest {id} }
                ... on PullRequestReviewThread { pullRequest {id} }
            }
            """);
        var node = result["node"];
        if ((node?["pullRequest"].Field("id") ?? node.Field("id")) != Pr(result).Required("id")) throw ForgeFailure.Foreign();
        return node.Text("__typename");
    }

    internal override async Task<JsonObject> ActionStateAsync()
    {
        var observed = await ObserveAsync();
        var data = await QueryAsync("""
            id headRefOid isMergeQueueEnabled mergeStateStatus viewerCanUpdate viewerCanUpdateBranch
            autoMergeRequest { mergeMethod } mergeQueueEntry { position } baseRef { compare(headRef:$head) { behindBy } }
            """, ",$head:String!", new() { ["head"] = $"refs/pull/{Number}/head" },
            "viewerPermission mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed autoMergeAllowed");
        var repo = data["repository"];
        var pr = Pr(data);
        if (observed.Head != pr.Field("headRefOid")) throw ReviewPage.ChangedHead();
        var methods = new List<string>();
        if (repo.Yes("mergeCommitAllowed")) methods.Add("merge");
        if (repo.Yes("squashMergeAllowed")) methods.Add("squash");
        if (repo.Yes("rebaseMergeAllowed")) methods.Add("rebase");
        return ActionState(observed, Capabilities(Kind), pr.Text("mergeStateStatus", "UNKNOWN").ToLowerInvariant(),
            methods, pr.Yes("viewerCanUpdate"), pr.Yes("viewerCanUpdateBranch"), Writes(repo), repo.Yes("autoMergeAllowed"),
            pr["autoMergeRequest"].Field("mergeMethod")?.ToLowerInvariant(), pr["baseRef"]?["compare"].CountValue("behindBy"),
            pr.Yes("isMergeQueueEnabled"), pr["mergeQueueEntry"] != null, pr["mergeQueueEntry"].CountValue("position"));
    }

    private async Task<JsonObject> MergeAsync(JsonObject args)
    {
        var state = await ActionStateAsync();
        var head = args.Required("head");
        if (head != state.Field("head")) return Stale(state.Required("head"));
        var method = args.Required("method");
        var input = new JsonObject
        {
            ["pullRequestId"] = (await ObserveAsync()).Source.Required("id"),
            ["mergeMethod"] = method.ToUpperInvariant(), ["expectedHeadOid"] = head
        };
        if (args.Yes("remove_credits") && method != "rebase" && !state.Yes("merge_queue"))
        {
            var pr = Pr(await QueryAsync("headRefOid isMergeQueueEnabled viewerMergeBodyText(mergeType:$method)",
                ",$method:PullRequestMergeMethod!", new() { ["method"] = method.ToUpperInvariant() }));
            if (head != pr.Field("headRefOid")) return Stale(pr.Required("headRefOid"));
            if (!pr.Yes("isMergeQueueEnabled") && pr.Field("viewerMergeBodyText") is { } original)
            {
                var updated = MergeCredits.Remove(original);
                if (updated != original) input["commitBody"] = updated;
            }
        }
        bool auto = state.Yes("merge_queue") || args.Yes("auto") && state.Field("merge_state") is not ("clean" or "has_hooks" or "unstable");
        var result = await MutationAsync(auto ? "enablePullRequestAutoMerge" : "mergePullRequest",
            input, "pullRequest { merged mergeQueueEntry {position} autoMergeRequest {mergeMethod} }");
        var pull = result["pullRequest"];
        if (pull.Yes("merged")) return Applied();
        if (pull?["mergeQueueEntry"] is { } queued) return Wire.Tag("queued", new JsonObject { ["position"] = queued.CountValue("position") });
        if (pull?["autoMergeRequest"].Field("mergeMethod") is { } pending) return AutoMerge(pending.ToLowerInvariant());
        return Wire.Tag("uncertain");
    }

    private async Task<JsonObject> SubmitAsync(JsonObject args, JsonObject? draft)
    {
        var comments = new JsonArray();
        foreach (var item in draft?["comments"].Rows() ?? [])
        {
            var side = item.Field("side") == "old" ? "LEFT" : "RIGHT";
            var comment = new JsonObject
            {
                ["path"] = item.Required("path"), ["line"] = item.CountValue("end_line"), ["side"] = side, ["body"] = item.Required("body")
            };
            if (item.CountValue("start_line") < item.CountValue("end_line"))
            {
                comment["start_line"] = item.CountValue("start_line");
                comment["start_side"] = side;
            }
            comments.Add(comment);
        }
        await Write(HttpMethod.Post, $"{Pull}/reviews", new JsonObject
        {
            ["event"] = args.Required("verdict").ToUpperInvariant(), ["commit_id"] = args.Required("head"),
            ["comments"] = comments, ["body"] = draft.Text("body")
        });
        return Applied();
    }

    private Task<JsonObject> ApplyChoicesAsync(string action, JsonObject args)
    {
        var requests = new List<(string, Func<Task>)>();
        foreach (var op in new[] { "add", "remove" })
        {
            bool add = op == "add";
            foreach (var item in args[op]?.AsArray() ?? [])
            {
                if (action == "set_labels")
                {
                    string label = item?.GetValue<string>() ?? throw ForgeFailure.Invalid();
                    requests.Add((label, () => add ? Write(HttpMethod.Post, $"{Issue}/labels", new JsonObject { ["labels"] = new JsonArray(label) })
                                                   : Write(HttpMethod.Delete, $"{Issue}/labels/{Escape(label)}")));
                }
                else
                {
                    var person = item?.AsObject() ?? throw ForgeFailure.Invalid();
                    var payload = new JsonObject
                    {
                        [person.Field("kind") == "team" ? "team_reviewers" : "reviewers"] = new JsonArray(person.Required("id"))
                    };
                    requests.Add((person.Required("login"), () => Write(add ? HttpMethod.Post : HttpMethod.Delete,
                        $"{Pull}/requested_reviewers", payload)));
                }
            }
        }
        if (requests.Count == 0) throw ForgeFailure.Invalid();
        return SequentialAsync(requests);
    }

    protected override async Task<JsonObject> ExecuteAsync(string action, JsonObject args, JsonObject? draft)
    {
        async Task<string> Id() => Pr(await QueryAsync("id")).Required("id");
        switch (action)
        {
            case "comment":
                await MutationAsync("addComment", new() { ["subjectId"] = await Id(), ["body"] = args.Required("body") });
                break;
            case "reply_to_thread":
            case "resolve_thread":
                var thread = args.Required("thread_id");
                if (await SubjectTypeAsync(thread) != "PullRequestReviewThread") throw ForgeFailure.Foreign();
                if (action == "reply_to_thread")
                    await MutationAsync("addPullRequestReviewThreadReply", new()
                    {
                        ["pullRequestReviewThreadId"] = thread, ["body"] = args.Required("body")
                    });
                else await MutationAsync(args.Yes("resolved") ? "resolveReviewThread" : "unresolveReviewThread", new() { ["threadId"] = thread });
                break;
            case "react":
                var subject = args.Required("subject_id");
                if (await SubjectTypeAsync(subject) is not ("PullRequest" or "IssueComment" or "PullRequestReviewComment" or "PullRequestReview"))
                    throw ForgeFailure.Foreign();
                var reaction = ReactionName(args.Required("content")) ?? throw ForgeFailure.Invalid();
                await MutationAsync(args.Yes("reacted") ? "addReaction" : "removeReaction",
                    new() { ["subjectId"] = subject, ["content"] = reaction.ToUpperInvariant() });
                break;
            case "edit_comment":
                var comment = args.Required("comment_id");
                var kind = await SubjectTypeAsync(comment);
                if (kind is not ("IssueComment" or "PullRequestReviewComment")) throw ForgeFailure.Foreign();
                await MutationAsync("update" + kind, new JsonObject
                {
                    [kind == "IssueComment" ? "id" : "pullRequestReviewCommentId"] = comment, ["body"] = args.Required("body")
                });
                break;
            case "edit":
                var input = new JsonObject { ["pullRequestId"] = await Id() };
                if (args["title"] != null) input["title"] = args.Required("title");
                if (args["body"] != null) input["body"] = args.Text("body");
                await MutationAsync("updatePullRequest", input);
                break;
            case "set_labels":
            case "set_reviewers":
                return await ApplyChoicesAsync(action, args);
            case "ready_for_review":
            case "convert_to_draft":
            case "close":
            case "reopen":
            case "disable_auto_merge":
                var operation = action switch
                {
                    "ready_for_review" => "markPullRequestReadyForReview", "convert_to_draft" => "convertPullRequestToDraft",
                    "close" => "closePullRequest", "reopen" => "reopenPullRequest", _ => "disablePullRequestAutoMerge"
                };
                await MutationAsync(operation, new() { ["pullRequestId"] = await Id() });
                break;
            case "revert":
                var result = await MutationAsync("revertPullRequest", new() { ["pullRequestId"] = await Id() },
                    "revertPullRequest { number url }");
                var opened = result["revertPullRequest"];
                if (opened.CountValue("number") is not > 0 || opened.Field("url") == null) return Wire.Tag("uncertain");
                return Wire.Tag("opened", opened);
            case "update_branch":
                var state = await ActionStateAsync();
                if (state.CountValue("behind_by") == 0) return Wire.Tag("up_to_date");
                await MutationAsync("updatePullRequestBranch", new()
                {
                    ["pullRequestId"] = (await ObserveAsync()).Source.Required("id"), ["expectedHeadOid"] = args.Required("head"),
                    ["updateMethod"] = args.Yes("rebase") ? "REBASE" : "MERGE"
                });
                break;
            case "submit_review": return await SubmitAsync(args, draft);
            case "merge": return await MergeAsync(args);
            default: throw ForgeFailure.Unsupported();
        }
        return Applied();
    }
}
