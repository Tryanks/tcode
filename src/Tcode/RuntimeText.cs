using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using Fuju.Fluent;

namespace Tcode;

internal sealed class RuntimeText(Locale locale)
{
    private static readonly Regex Slot = new(@"%\{([a-z_]+)\}", RegexOptions.CultureInvariant);
    private string Format(string key, JsonNode? fields, params (string Key, string Value)[] extra)
    {
        var pattern = locale.Get(key);
        return Slot.Replace(pattern, match =>
        {
            var name = match.Groups[1].Value;
            foreach (var (field, value) in extra)
                if (field == name) return value;
            return Field(fields, name);
        });
    }

    private static string Field(JsonNode? value, string key) =>
        value is JsonObject obj ? obj[key]?.ToString() ?? "" : "";

    private static IEnumerable<JsonNode> Items(JsonNode? value) =>
        value is JsonArray array ? array.OfType<JsonNode>() : [];

    internal string OnHost(string host, string message) =>
        Format("toast.on_host", null, ("host", host), ("message", message));

    internal string Error(string kind, JsonNode? data)
    {
        if (data is JsonValue) return data.ToString();
        if (kind == "orphans_left")
        {
            var rows = Items(data?["left"]).Select(entry => entry is JsonObject
                ? Field(entry, "path") + " · " + Field(entry, "error")
                : string.Join(" · ", Items(entry)));
            return Format("errors.orphans_left", data, ("worktrees", string.Join("\n", rows)));
        }
        var key = kind switch
        {
            "dirty_tree" => "notice.dirty_tree",
            "steer_unsupported" => "composer.steer_unsupported",
            "provider_closed" when Field(data, "reason").Length > 0 => "errors.provider_closed_reason",
            _ => "errors." + kind
        };
        var message = Format(key, data);
        return message != key ? message : Field(data, "error") is { Length: > 0 } error ? error :
            Field(data, "message") is { Length: > 0 } detail ? detail : kind.Replace('_', ' ');
    }

    internal (string Message, InfoBarSeverity Severity) Notice(string kind, JsonObject? data)
    {
        if (kind == "worktree_seeded")
        {
            var skipped = Items(data?["skipped"]).Count();
            return (Format("notice.worktree_seeded", data, ("copied", Field(data, "copied_files")), ("skipped", skipped.ToString())),
                skipped > 0 ? InfoBarSeverity.Warning : InfoBarSeverity.Success);
        }
        if (kind == "worktree_merge_failed")
        {
            string reason = Field(data, "reason") switch
            {
                "missing" or "dirty_worktree" or "destination_detached" or "dirty_destination" => Field(data, "reason"),
                "diverged_conflict" => "conflict",
                _ => "git_error"
            };
            return (Format("notice.worktree_merge_" + reason, data, ("error", Field(data, "detail"))), InfoBarSeverity.Warning);
        }
        string key = "notice." + kind;
        string message = Format(key, data);
        return (message == key ? Field(data, "message") : message,
            kind == "usage_limit_reached" ? InfoBarSeverity.Warning : InfoBarSeverity.Success);
    }

    internal string Git(string action, bool finished)
    {
        var labels = action switch
        {
            "Commit" or "commit" => ("committing", "committed"),
            "CommitPush" or "commit_push" => ("committing_pushing", "committed_pushed"),
            "Push" or "push" => ("pushing", "pushed"),
            "Pull" or "pull" => ("pulling", "pulled"),
            "PublishBranch" or "publish_branch" => ("publishing", "published"),
            "InitializeGit" or "initialize_git" => ("initializing", "initialized"),
            _ => ("", "")
        };
        return labels == ("", "") ? "" : locale.Get("git.toast." + (finished ? labels.Item2 : labels.Item1));
    }

    internal string Plugin(string kind, JsonObject? target)
    {
        var args = target?["content"] as JsonObject;
        string type = Field(target, "type");
        string action = type == "plugin" ? Field(args, "action") : type;
        string name = Field(args, type switch { "plugin" => "plugin", "add_marketplace" => "source", _ => "name" });
        var verbs = action switch
        {
            "install" => ("installing", "installed"),
            "uninstall" => ("uninstalling", "uninstalled"),
            "enable" => ("enabling", "enabled"),
            "disable" => ("disabling", "disabled"),
            "update" => ("updating", "updated"),
            "add_marketplace" => ("adding_marketplace", "added_marketplace"),
            "remove_marketplace" => ("removing_marketplace", "removed_marketplace"),
            _ => ("", "")
        };
        if (verbs == ("", "")) return name;
        var key = kind switch
        {
            "plugin_operation_started" => verbs.Item1, "plugin_operation_succeeded" => verbs.Item2,
            "plugin_operation_cancelled" => "cancelled", _ => action + "_failed"
        };
        return Format("providers.plugins.toast." + key, args, ("name", name));
    }

    internal string Install(string kind, JsonObject data) => Format("providers.acp." + (kind switch
    {
        "acp_install_started" => "installing", "acp_install_succeeded" => "installed_toast",
        "acp_install_cancelled" => "install_cancelled", _ => "install_failed"
    }), data);

    internal string Updates(JsonNode[] updates) => updates.Length == 1
        ? Format("providers.updates_available_one", updates[0], ("provider", Workspace.ProviderTitle(Field(updates[0], "provider"))))
        : Format("providers.updates_available_many", null, ("count", updates.Length.ToString()));

    internal string Update(string kind, JsonObject run, out string? failure)
    {
        var provider = Workspace.ProviderTitle(Field(run, "current"));
        failure = null;
        if (kind == "provider_update_progress" && (bool?)run["stopping"] == true)
            return Format("providers.update_finishing", run, ("provider", provider));
        if (kind == "provider_update_cancelled" && (bool?)run["stopping"] == true)
            return Format("providers.update_queue_stopped", run);
        if (kind != "provider_update_finished")
            return Format(kind == "provider_update_cancelled" ? "providers.update_stopped" : "providers.update_progress",
                run, ("provider", provider));
        var failed = Items(run["failed"]).Select(p => Workspace.ProviderTitle(p.ToString())).ToArray();
        int.TryParse(Field(run, "completed"), out int completed);
        if (failed.Length == 0) return Format("providers.updated_count", run, ("count", completed.ToString()));
        string names = string.Join(", ", failed);
        failure = Format("providers.update_failures", run, ("providers", names));
        return Format("providers.update_result", run, ("failed", failed.Length.ToString()), ("providers", names),
            ("updated", Math.Max(0, completed - failed.Length).ToString()));
    }

    internal (string Message, InfoBarSeverity Severity, bool Applied) Merge(JsonNode key, JsonNode? outcome)
    {
        var code = Field(outcome, "type");
        string message = code switch
        {
            "applied" => "merged",
            "queued" => "queued",
            "auto_merge_enabled" => "auto_merge_on",
            "rejected" when Field(outcome?["content"], "type") == "stale_head" => "not_merged_stale",
            "rejected" => "merge_failed",
            _ => "uncertain_merge"
        };
        bool applied = code is "applied" or "queued" or "auto_merge_enabled";
        var severity = applied ? InfoBarSeverity.Success :
            code == "rejected" ? InfoBarSeverity.Error : InfoBarSeverity.Warning;
        return (Format("pull_requests.result." + message, key), severity, applied);
    }

    internal string Watch(JsonObject data)
    {
        var notice = data["notice"] as JsonObject;
        string type = Field(notice, "type");
        if (type is "closed" or "merged" or "unreadable") return Format("pull_requests.watch_" + type, data);
        var update = notice?["content"] as JsonObject ?? notice;
        var kinds = Items(update?["kinds"]).Select(k => locale.Get("pull_requests.kind_" + k)).ToList();
        if (update?["stopped"] is JsonValue v && v.TryGetValue<bool>(out bool stopped) && stopped)
            kinds.Add(locale.Get("pull_requests.kind_stopped"));
        return Format("pull_requests.watch_update", data, ("kinds", string.Join(", ", kinds)));
    }

    internal (string Message, InfoBarSeverity Severity) Stack(JsonObject data)
    {
        var result = data["result"] as JsonObject;
        var layers = Items(data["layers"]).ToArray();
        var kind = Field(result, "type");
        var number = Field(data["target"], "number");
        if (kind == "rebase_stopped") number = Field(result?["content"], "failed");
        var key = kind switch
        {
            "applied" => layers.Length == 1 ? "merged_one" : "merged",
            "queued" or "rebased" or "rebase_stopped" => kind,
            "merge_unconfirmed" => "deadline", "pending" => "submitted", "rejected" => "refused",
            _ => "uncertain"
        };
        if (kind == "up_to_date") return (locale.Get("pull_requests.stack.nothing_changed"), InfoBarSeverity.Success);
        if (kind == "applied" && data["late"] is JsonValue late && late.TryGetValue<bool>(out var finished) && finished)
            key = "finished_late";
        var title = Format("pull_requests.stack.result_" + key, data, ("number", number), ("count", layers.Length.ToString()));
        return (title, kind is "applied" or "rebased" ? InfoBarSeverity.Success :
            kind is "queued" or "pending" ? InfoBarSeverity.Informational : InfoBarSeverity.Warning);
    }
}
