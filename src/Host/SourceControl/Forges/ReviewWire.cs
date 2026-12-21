using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;

namespace Tcode.Host.Forges;

internal static class ReviewWire
{
    internal static JsonObject Capabilities(string kind, bool? threads = null)
    {
        var github = kind == "github";
        var both = github || kind is "gitlab" or "azure";
        var fork = kind is "forgejo" or "gitea";
        return new JsonObject
        {
            ["reply"] = threads ?? (!fork || kind == "gitea"),
            ["resolve"] = threads ?? (!fork || kind == "gitea"),
            ["reactions"] = github || fork || kind == "gitlab", ["labels"] = kind != "bitbucket",
            ["request_changes"] = kind != "gitlab", ["draft"] = !fork, ["reopen"] = kind != "bitbucket",
            ["auto_merge"] = both, ["update_branch"] = github || fork || kind == "gitlab",
            ["update_merge"] = github || fork, ["revert"] = github, ["host_viewed_marks"] = github, ["merge_message"] = both
        };
    }

    internal static PullObservation Observation(JsonObject source, string state, string title, string head, string headBranch,
        string baseBranch, bool draft, string? updated, string? closed, string? merged, JsonObject? author,
        IReadOnlyList<PullCheck> checks, string mergeability = "unknown", string? decision = null,
        long? additions = null, long? deletions = null, long? files = null, JsonObject? stack = null)
    {
        var snapshot = new JsonObject
        {
            ["state"] = state, ["title"] = title, ["head_branch"] = headBranch, ["base_branch"] = baseBranch,
            ["is_draft"] = draft, ["updated_at"] = updated, ["closed_at"] = closed, ["merged_at"] = merged,
            ["synced_at"] = Wire.Now / 1000, ["author"] = author, ["additions"] = additions, ["deletions"] = deletions,
            ["changed_files"] = files, ["review_decision"] = decision,
            ["checks_state"] = PullCheck.Overall(checks), ["mergeability"] = mergeability
        };
        return new(snapshot, head, stack ?? new JsonObject { ["status"] = "none" }, checks, source);
    }

    internal static JsonObject? Actor(string? login, string? avatar)
        => string.IsNullOrWhiteSpace(login) ? null : new JsonObject { ["login"] = login, ["avatar_url"] = avatar };

    internal static JsonObject Label(string id, string name, string? color = null, string? description = null)
        => new() { ["id"] = id, ["name"] = name, ["color"] = color?.TrimStart('#'), ["description"] = description };

    internal static JsonObject Reviewer(string id, string login, bool team = false)
        => new() { ["id"] = id, ["login"] = login, ["kind"] = team ? "team" : "user" };

    internal static JsonObject Requested(JsonObject reviewer, string? avatar = null, string? verdict = null)
        => new() { ["reviewer"] = reviewer, ["avatar_url"] = avatar, ["verdict"] = verdict };

    internal static JsonObject Candidate(JsonObject reviewer, string? name, string? avatar, bool requested)
        => new() { ["reviewer"] = reviewer, ["name"] = name, ["avatar_url"] = avatar, ["requested"] = requested };

    internal static JsonObject Candidates(string kind, IEnumerable<JsonObject> values, bool complete)
        => new() { [kind] = Items(values), ["complete"] = complete };

    internal static JsonObject Comment(string id, JsonObject? author, string body, string created, string? edited,
        string? url, bool update = false, bool react = false, string? review = null, JsonArray? reactions = null)
        => new()
        {
            ["id"] = id, ["author"] = author, ["body"] = body, ["created_at"] = created,
            ["edited_at"] = edited == created ? null : edited, ["url"] = url, ["review_state"] = review,
            ["reactions"] = reactions ?? [], ["viewer_can_update"] = update, ["viewer_can_react"] = react
        };

    internal static JsonObject? Anchor(string? revision, string? path, string side, long? start, long? end)
    {
        if (string.IsNullOrEmpty(path) || string.IsNullOrEmpty(revision) || end is not > 0) return null;
        return new JsonObject
        {
            ["revision"] = revision, ["path"] = path, ["side"] = side, ["start_line"] = start is > 0 && start < end ? start : end, ["end_line"] = end
        };
    }

    internal static JsonObject Discussion(string id, string path, JsonArray comments, JsonObject? anchor,
        bool resolved, bool outdated, bool reply, bool resolve, string? hunk = null, long? total = null, string? cursor = null)
        => new()
        {
            ["id"] = id, ["path"] = path, ["resolved"] = resolved, ["outdated"] = outdated,
            ["anchor"] = anchor, ["diff_hunk"] = hunk, ["comments"] = comments, ["total_comments"] = total ?? comments.Count,
            ["replies_after"] = cursor, ["viewer_can_reply"] = reply, ["viewer_can_resolve"] = resolve
        };

    internal static JsonObject Permissions(bool update, IEnumerable<string> verdicts, bool labels, bool reviewers)
        => new() { ["update"] = update, ["verdicts"] = Strings(verdicts), ["label"] = labels, ["request_reviewers"] = reviewers };

    internal static string[] Verdicts(bool canReview, bool commentOnly)
        => !canReview ? [] : commentOnly ? ["comment"] : ["comment", "approve", "request_changes"];

    internal static JsonObject Conversation(string account, JsonObject capabilities, JsonObject permissions,
        JsonObject description, IEnumerable<JsonObject> comments, IEnumerable<JsonObject> threads, bool complete,
        IEnumerable<JsonObject> labels, IEnumerable<JsonObject> reviewers)
        => new()
        {
            ["description"] = description, ["comments"] = Items(comments.OrderBy(c => c.Field("created_at"), StringComparer.Ordinal)),
            ["threads"] = Items(threads), ["complete"] = complete, ["account"] = account, ["permissions"] = permissions,
            ["labels"] = Items(labels), ["reviewers"] = Items(reviewers), ["capabilities"] = capabilities
        };

    internal static JsonObject ActionState(PullObservation observed, JsonObject capabilities, string mergeState,
        IEnumerable<string> methods, bool update, bool updateBranch, bool merge, bool autoAllowed = false, string? auto = null,
        long? behind = null, bool mergeQueue = false, bool queued = false, long? position = null)
        => new()
        {
            ["head"] = observed.Head, ["merge_state"] = mergeState, ["behind_by"] = behind, ["merge_queue"] = mergeQueue,
            ["merge_methods"] = Strings(methods), ["auto_merge_allowed"] = autoAllowed, ["auto_merge"] = auto,
            ["queued"] = queued, ["queue_position"] = position,
            ["failing_checks"] = Strings(observed.Checks.Where(check => check.Failed).Select(check => check.Name)),
            ["pending_checks"] = observed.Checks.Count(check => check.Status == "pending"), ["can_update"] = update,
            ["can_update_branch"] = updateBranch, ["can_merge"] = merge, ["capabilities"] = capabilities
        };

    internal static string MergeState(PullObservation observed)
    {
        if (observed.Snapshot.Yes("is_draft")) return "draft";
        if (observed.Snapshot.Field("state") != "open") return "unknown";
        if (observed.Snapshot.Field("mergeability") == "conflicting") return "dirty";
        if (observed.Snapshot.Field("mergeability") != "clean") return "unknown";
        if (observed.Snapshot.Field("checks_state") is "pending" or "failing") return "unstable";
        return "clean";
    }

    internal static string? ReactionName(string input) => input.ToLowerInvariant() switch
    {
        "+1" or "thumbsup" or "thumbs_up" => "thumbs_up", "-1" or "thumbsdown" or "thumbs_down" => "thumbs_down",
        "laugh" or "smile" or "laughing" => "laugh", "hooray" or "tada" => "hooray", "confused" => "confused",
        "heart" => "heart", "rocket" => "rocket", "eyes" => "eyes", _ => null
    };

    internal static string ReactionApi(string content) => content switch
    {
        "thumbs_up" => "+1", "thumbs_down" => "-1", _ when ReactionName(content) != null => content,
        _ => throw ForgeFailure.Invalid("Unknown reaction.")
    };

    internal static JsonObject Reaction(string name, long count, bool reacted)
        => new() { ["content"] = name, ["count"] = count, ["viewer_reacted"] = reacted };

    internal static string Status(string? raw) => raw?.ToLowerInvariant() switch
    {
        "succeeded" or "success" or "successful" or "passed" => "success",
        "failed" or "failure" or "error" or "timed_out" or "broken" or "startup_failure" => "failure",
        "cancelled" or "canceled" or "stopped" => "cancelled", "action_required" or "manual" => "action_required",
        "skipped" => "skipped", "neutral" or "ignored" or "notapplicable" => "neutral", _ => "pending"
    };
}
