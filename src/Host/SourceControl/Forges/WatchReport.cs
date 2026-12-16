using System.Globalization;
using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;

namespace Tcode.Host.Forges;

internal sealed record WatchReport(JsonObject Watch, JsonObject? Notice, string? Message, bool Last)
{
    internal const int FailureLimit = 8;
    private const int WakeLimit = 10;

    private static long? Timestamp(string? date) =>
        DateTimeOffset.TryParse(date, CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var when)
            ? when.ToUnixTimeMilliseconds() : null;

    private static string Clean(string input)
    {
        int start;
        while ((start = input.IndexOf("<!--", StringComparison.Ordinal)) >= 0 &&
            input.IndexOf("-->", start + 4, StringComparison.Ordinal) is var end && end >= 0)
            input = string.Concat(input.AsSpan(0, start), " ", input.AsSpan(end + 3));
        return string.Join(' ', input.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries));
    }

    internal static WatchReport End(JsonObject link, string reason)
    {
        var key = PullKey.Parse(link["key"]);
        var target = $"#{key.Number} ({link.Field("url")})";
        var text = reason switch
        {
            "merged" => $"Pull request {target} was merged, so Tcode stopped watching it.",
            "closed" => $"Pull request {target} was closed, so Tcode stopped watching it. Call watch_pull_request if it reopens.",
            _ => $"Tcode stopped watching pull request {target} because it failed to read it from the host {FailureLimit} times in a row. Check it yourself, and call watch_pull_request to watch it again."
        };
        return new(link["watch"]!.DeepClone().AsObject(), Wire.Tag(reason), text, true);
    }

    internal static WatchReport Evaluate(JsonObject link, PullObservation current, string? viewer, JsonObject? conversation)
    {
        if (current.Snapshot.Field("state") is "merged" or "closed") return End(link, current.Snapshot.Required("state"));
        var key = PullKey.Parse(link["key"]);
        var next = link["watch"]!.DeepClone().AsObject();
        var notices = new List<string>();
        var lines = new List<string>
        {
            $"Update on pull request #{key.Number} ({link.Field("url")}), which Tcode is watching for you:"
        };
        bool moved = next.Field("head_sha") != current.Head;
        next["head_sha"] = current.Head;
        if (moved)
        {
            next["failed_checks"] = new JsonArray();
            next["passed_checks"] = new JsonArray();
            next["passed"] = false;
        }
        if (current.Checks.Count != 0)
        {
            string commit = current.Head.Length == 0 ? "" : $" on {current.Head[..Math.Min(7, current.Head.Length)]}";
            var before = Names(next, "failed_checks");
            var failures = current.Checks.Where(check => check.Failed).ToList();
            var fresh = failures.Where(check => !before.Contains(check.Name)).ToList();
            next["failed_checks"] = Strings(failures.Select(check => check.Name));
            if (fresh.Count != 0)
            {
                notices.Add("checks_failed");
                lines.Add($"- Checks failed{commit}:");
                foreach (var check in fresh)
                {
                    var suffix = check.Status switch { "cancelled" => " (cancelled)", "action_required" => " (action-required)", _ => "" };
                    lines.Add($"  - {Clean(check.Name)}{suffix} {check.Url}".TrimEnd());
                }
            }
            var required = current.Checks.Where(check => check.Required == true).ToArray();
            var gate = required.Length > 0 ? required : current.Checks;
            bool passed = gate.All(check => check.Status != "pending" && !check.Failed);
            var seen = Names(next, "passed_checks");
            if (passed && (!next.Yes("passed") || seen.Count > 0 && required.Any(check => !seen.Contains(check.Name))))
            {
                notices.Add("checks_passed");
                lines.Add($"- All {gate.Count} {(required.Length > 0 ? "required " : "")}{(gate.Count == 1 ? "check" : "checks")} passed{commit}.");
            }
            next["passed"] = passed;
            next["passed_checks"] = passed ? Strings(gate.Select(check => check.Name)) : new JsonArray();
        }
        if (conversation != null)
        {
            var remarks = NewRemarks(next, conversation, viewer ?? current.Snapshot["author"].Field("login"));
            if (remarks.Count != 0)
            {
                notices.Add("new_comments");
                lines.Add($"- {remarks.Count} new {(remarks.Count == 1 ? "comment" : "comments")}:");
                lines.AddRange(remarks);
            }
        }
        if (current.Snapshot.Field("mergeability") == "conflicting" && !next.Yes("conflicting"))
        {
            notices.Add("merge_conflict");
            lines.Add($"- The branch now conflicts with {current.Snapshot.Field("base_branch")}.");
            next["conflicting"] = true;
        }
        if (current.Snapshot.Field("mergeability") == "clean") next["conflicting"] = false;
        var feedback = notices is ["new_comments"];
        long count = moved || notices.Count > 0 && !feedback ? 0 : next.CountValue("wakes") ?? 0;
        if (feedback) count++;
        next["wakes"] = count;
        if (notices.Count == 0) return new(next, null, null, false);
        bool exhausted = feedback && count >= WakeLimit;
        lines.Add("");
        lines.Add(exhausted
            ? $"Tcode stopped watching after {WakeLimit} comment-only updates in a row. Call watch_pull_request to watch it again."
            : "Look into each item and act on it as your task requires. Tcode keeps watching and wakes you on the next change, so end your turn when you are done. When you hand the work back to the user, call unwatch_pull_request first.");
        return new(next, new JsonObject { ["type"] = "update", ["kinds"] = Strings(notices), ["stopped"] = exhausted },
            string.Join('\n', lines), exhausted);
    }

    private static HashSet<string> Names(JsonObject source, string field)
        => source[field]?.AsArray().Select(value => value!.ToString()).ToHashSet(StringComparer.Ordinal) ?? [];

    private static List<string> NewRemarks(JsonObject next, JsonObject discussion, string? own)
    {
        var remarks = discussion["comments"].Rows().Select(item => (Comment: item, Path: (string?)null))
            .Concat(discussion["threads"].Rows().SelectMany(thread =>
                thread["comments"].Rows().Select(item => (Comment: item, Path: thread.Field("path")))));
        var output = new List<string>();
        if (Timestamp(next.Field("remarks_through")) is not { } through) return output;
        long latest = through;
        var seen = Names(next, "remark_ids");
        var added = new HashSet<string>(StringComparer.Ordinal);
        foreach (var (comment, path) in remarks)
        {
            var when = comment.Field("edited_at") ?? comment.Field("created_at");
            var id = comment.Text("id");
            string? author = comment["author"].Field("login");
            if (Timestamp(when) is not { } at || at < through || at == through && seen.Contains(id) ||
                string.Equals(author, own, StringComparison.OrdinalIgnoreCase)) continue;
            if (at > latest)
            {
                latest = at;
                next["remarks_through"] = when;
                added.Clear();
            }
            if (at == latest) added.Add(id);
            var location = string.IsNullOrWhiteSpace(path) ? "" : $" on {Clean(path)}";
            var body = Clean(comment.Text("body"));
            var text = body.Length == 0 ? comment.Text("review_state", "reviewed") : $"\"{body}\"";
            output.Add($"  - {Clean(author ?? "someone")}{location}: {text} {comment.Field("url")}".TrimEnd());
        }
        if (latest == through) added.UnionWith(seen);
        next["remark_ids"] = Strings(added.Order(StringComparer.Ordinal));
        return output;
    }

    internal JsonObject? Record()
    {
        if (Message == null) return Watch["pending_wake"]?.AsObject();
        var pending = Watch["pending_wake"];
        var text = pending.Field("text") is { } previous ? $"{previous}\n\n{Message}" : Message;
        var combined = new JsonObject
        {
            ["id"] = pending.Field("id") ?? Guid.NewGuid().ToString("D"), ["text"] = text, ["last"] = Last
        };
        Watch["pending_wake"] = combined;
        return combined;
    }
}
