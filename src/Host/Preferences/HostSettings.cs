using System.Text.Json.Nodes;

namespace Tcode.Host;

internal static class HostSettings
{
    private static readonly JsonObject Defaults = JsonNode.Parse("""
        {
          "source_control": {"hosts": {}},
          "providers": {}, "profiles": {}, "acp_agents": {},
          "theme_mode": "system", "sidebar_collapsed": false, "word_wrap_diffs": false,
          "skip_delete_confirmation": false, "live_command_panel_disabled": false,
          "provider_update_checks_disabled": false, "inactive_frame_throttle_disabled": false,
          "scroll_to_latest_on_send": true, "shorten_long_commands": true, "resume_on_limit_reset": true,
          "background_commands_on_steer": false, "auto_settle_after_days": 3.0, "auto_settle_on_merge": false,
          "settlement_automation": "explicit_signals", "project_settlement_overrides": {}, "project_merge_methods": {}, "remove_agent_credits_on_merge": false,
          "orchestrate": {"child_approval": "auto", "child_worktrees": false},
          "computer_use": {"enabled": false, "image_mode": "auto", "allow_input": true, "show_agent_cursor": true},
          "browser": {"enabled": true, "allow_evaluate": true},
          "control": {"enabled": true, "agents": {"type":"every"}, "machines": true},
          "visualize": {"enabled": true}, "favorite_models": [], "collapsed_projects": [],
          "collaborations": [], "model_guides": [], "project_sort": "recent_activity", "sidebar_layout": "flat",
          "remote_hosting_enabled": false, "last_visited": {}, "project_start": "home",
          "traverse": {"sources":[{"kind":"official","enabled":true}]}
        }
        """)!.AsObject();

    private static readonly HashSet<string> KnownSettings =
    [
        "source_control", "language", "providers", "profiles", "codex_binary", "claude_binary",
        "theme_mode", "sidebar_collapsed", "word_wrap_diffs", "skip_delete_confirmation", "live_command_panel_disabled",
        "provider_update_checks_disabled", "inactive_frame_throttle_disabled", "background_commands_on_steer",
        "auto_settle_on_merge", "project_settlement_overrides", "project_merge_methods", "remove_agent_credits_on_merge",
        "orchestrate", "computer_use", "browser", "control", "visualize", "collaborations", "model_guides",
        "settlement_automation", "title_generation", "collapsed_projects", "favorite_models", "project_sort",
        "sidebar_layout", "remote_hosting_enabled", "traverse", "remote_host_name", "last_visited", "last_project_id",
        "new_project_dir", "project_start", "project_start_custom", "acp_agents", "scroll_to_latest_on_send",
        "shorten_long_commands", "resume_on_limit_reset", "auto_settle_after_days"
    ];

    internal static bool Known(string key) => KnownSettings.Contains(key);

    internal static JsonObject Reset(JsonObject current)
    {
        var settings = Defaults.DeepClone().AsObject();
        foreach (var (key, value) in current)
            if (!Known(key) || key is "providers" or "profiles" or "codex_binary" or "claude_binary" or "acp_agents"
                or "sidebar_collapsed" or "collapsed_projects" or "favorite_models" or "project_sort"
                or "sidebar_layout" or "last_visited")
                settings[key] = value?.DeepClone();
        return settings;
    }

    internal static JsonObject Load(JsonObject? saved)
    {
        var settings = (JsonObject)Defaults.DeepClone();
        if (saved == null) return settings;
        Merge(settings, saved);
        if (settings["github"]?["hosts"] is JsonObject legacy)
        {
            var hosts = settings["source_control"]!["hosts"]!.AsObject();
            foreach (var (name, value) in legacy)
            {
                string host = name.Trim().ToLowerInvariant();
                if (value is not JsonObject fields || hosts.ContainsKey(host)) continue;
                var account = (JsonObject)fields.DeepClone();
                account["kind"] = "github";
                hosts.Add(host, account);
            }
            settings.Remove("github");
        }
        if (saved["traverse"] is JsonObject traverse)
            settings["traverse"] = Traverse(traverse);
        foreach (var provider in new[] { "codex", "claude" })
        {
            if (settings[provider + "_binary"] is not { } binary) continue;
            var profile = (settings["providers"]![provider] ??= new JsonObject()).AsObject();
            profile["binary_path"] ??= binary.DeepClone();
            settings.Remove(provider + "_binary");
        }
        if (settings["profiles"] is not JsonObject profiles || settings["providers"] is not JsonObject providers)
            return settings;
        foreach (var (_, entry) in profiles)
        {
            if (entry is not JsonObject profile || profile["kind"] is not JsonValue value ||
                !value.TryGetValue<string>(out var kind) || providers[ProviderCapabilities.Key(kind)] is not JsonObject shared) continue;
            foreach (string field in new[] { "binary_path", "launch_args" })
                if (JsonNode.DeepEquals(profile[field], shared[field])) profile.Remove(field);
        }
        return settings;
    }

    private static void Merge(JsonObject target, JsonObject input)
    {
        foreach (var (key, value) in input)
        {
            if (target[key] is JsonObject child && value is JsonObject obj) Merge(child, obj);
            else target[key] = value?.DeepClone();
        }
    }

    internal static JsonObject ForPeer(JsonObject settings, HostPeer peer)
    {
        if (peer.Full) return (JsonObject)settings.DeepClone();
        JsonObject visible = new();
        foreach (var (key, value) in settings)
            if (Display(key) || key is "sidebar_collapsed" or "sidebar_layout" or "project_sort")
                visible[key] = value?.DeepClone();
        if (settings["collapsed_projects"] is JsonArray collapsed)
            visible["collapsed_projects"] = new JsonArray(collapsed.Where(n => peer.AllowsProject((string?)n))
                .Select(n => n!.DeepClone()).ToArray());
        return visible;
    }

    private static bool Display(string field) => field is "language" or "theme_mode" or "word_wrap_diffs"
        or "live_command_panel_disabled" or "inactive_frame_throttle_disabled" or "scroll_to_latest_on_send"
        or "shorten_long_commands";

    internal static JsonObject Apply(JsonObject current, HostPeer peer, JsonObject patch)
    {
        var kind = patch.Required("type");
        var value = patch["content"]?.DeepClone();
        if (!peer.Full && !Display(kind)) throw new ProtocolException("out_of_scope", "This setting is managed by the host.");
        var data = (JsonObject)current.DeepClone();
        JsonObject fields() => value as JsonObject ?? throw Invalid(kind);
        string choice(params string[] variants) => (string?)value is { } selected && variants.Contains(selected)
            ? selected : throw Invalid(kind);
        bool toggle() => value?.GetValue<bool>() ?? throw Invalid(kind);
        switch (kind)
        {
            case "source_control_host":
            case "remove_source_control_host":
                SourceHost(data, fields(), kind == "remove_source_control_host");
                break;
            case "language":
                data[kind] = value is null ? null : choice("en", "ja", "zh-CN", "zh-cn");
                break;
            case "theme_mode": data[kind] = choice("light", "dark", "system"); break;
            case "sidebar_layout": data[kind] = choice("flat", "grouped"); break;
            case "project_start": data[kind] = choice("home", "new_project_dir", "custom"); break;
            case "word_wrap_diffs" or "skip_delete_confirmation" or "live_command_panel_disabled"
                or "provider_update_checks_disabled" or "inactive_frame_throttle_disabled" or "scroll_to_latest_on_send"
                or "shorten_long_commands" or "resume_on_limit_reset" or "background_commands_on_steer"
                or "auto_settle_on_merge" or "remove_agent_credits_on_merge" or "remote_hosting_enabled":
                data[kind] = toggle();
                break;
            case "auto_settle_after_days":
                ValidateDays(value);
                data[kind] = value;
                break;
            case "project_settlement":
                var project = fields().Required("project_id");
                var overrides = data["project_settlement_overrides"]!.AsObject();
                if (value!["value"] is JsonObject policy)
                {
                    ValidateDays(policy["auto_settle_after_days"]);
                    if (policy["auto_settle_on_merge"] is { } merge) _ = merge.GetValue<bool>();
                    overrides[project] = policy.DeepClone();
                }
                else overrides.Remove(project);
                break;
            case "project_merge_method":
                var method = fields().Required("method");
                if (method is not ("merge" or "squash" or "rebase"))
                    throw Invalid(kind);
                data["project_merge_methods"]![fields().Required("project_id")] = method;
                break;
            case "orchestrate_child_approval":
                data["orchestrate"]!["child_approval"] = choice("orchestrator", "always_allow", "manual", "auto");
                break;
            case "orchestrate_child_worktrees": data["orchestrate"]!["child_worktrees"] = toggle(); break;
            case "computer_use_enabled": data["computer_use"]!["enabled"] = toggle(); break;
            case "computer_use_image_mode": data["computer_use"]!["image_mode"] = choice("auto", "always", "never"); break;
            case "computer_use_allow_input": data["computer_use"]!["allow_input"] = toggle(); break;
            case "computer_use_show_agent_cursor": data["computer_use"]!["show_agent_cursor"] = toggle(); break;
            case "browser_enabled": data["browser"]!["enabled"] = toggle(); break;
            case "browser_home_url": data["browser"]!["home_url"] = (string?)value; break;
            case "browser_allow_evaluate": data["browser"]!["allow_evaluate"] = toggle(); break;
            case "control_enabled": data["control"]!["enabled"] = toggle(); break;
            case "control_machines": data["control"]!["machines"] = toggle(); break;
            case "control_agents":
                if (fields().Required("type") is not ("every" or "only")) throw Invalid(kind);
                data["control"]!["agents"] = value;
                break;
            case "visualize_enabled": data["visualize"]!["enabled"] = toggle(); break;
            case "save_collaboration" or "remove_collaboration":
                string id = fields().Required("id");
                var list = data["collaborations"]!.AsArray();
                var existing = list.FirstOrDefault(c => (string?)c?["id"] == id);
                if (kind == "remove_collaboration") list.Remove(existing);
                else if (existing != null) existing.ReplaceWith(value);
                else list.Add(value);
                break;
            case "model_guide":
                var guide = fields();
                var provider = guide.Required("provider");
                var model = guide.Required("model");
                var account = (string?)guide["profile_id"];
                var guides = data["model_guides"]!.AsArray();
                for (var i = guides.Count - 1; i >= 0; --i)
                    if ((string?)guides[i]?["provider"] == provider && (string?)guides[i]?["profile_id"] == account
                        && (string?)guides[i]?["model"] == model) guides.RemoveAt(i);
                if (!string.IsNullOrWhiteSpace((string?)guide["text"]) || guide["thread_id"] is not null)
                    guides.Add(guide);
                break;
            case "settlement_automation": data[kind] = choice("off", "suggest", "explicit_signals"); break;
            case "title_generation": data[kind] = value is null ? null : fields(); break;
            case "traverse": data[kind] = Traverse(fields()); break;
            case "remote_host_name": data[kind] = (string?)value; break;
            case "last_project": data["last_project_id"] = (string?)value; break;
            case "new_project_dir" or "project_start_custom":
                var path = ((string?)value)?.Trim();
                if (!string.IsNullOrEmpty(path) && path != "~" && !path.StartsWith("~/", StringComparison.Ordinal)
                    && !path.StartsWith(@"~\", StringComparison.Ordinal) && !Path.IsPathFullyQualified(path))
                    throw new ProtocolException("invalid_folder", "A folder must be an absolute path, ~ or a path under ~.");
                data[kind] = string.IsNullOrEmpty(path) ? null : path;
                break;
            default: throw Invalid(kind);
        }
        return data;
    }

    private static void ValidateDays(JsonNode? value)
    {
        if (value != null && (double)value is < 1 or > 90)
            throw new ProtocolException("invalid_days", "Auto-settle days must be between 1 and 90.");
    }

    private static ProtocolException Invalid(string kind) => new("invalid_setting", $"Invalid setting {kind}.");

    private static JsonObject Traverse(JsonObject patch)
    {
        var official = new JsonObject { ["kind"] = "official", ["enabled"] = false };
        JsonArray sources = [official];
        JsonArray desired;
        if (patch["sources"] is JsonArray list) desired = list;
        else
        {
            desired = (string?)patch["mode"] switch
            {
                "official" => [new JsonObject { ["kind"] = "official", ["enabled"] = true }],
                "custom" => [new JsonObject { ["kind"] = "custom", ["url"] = patch.Required("url"), ["enabled"] = true }],
                "off" or "disabled" => [],
                _ => throw Invalid("traverse")
            };
        }
        var added = new HashSet<string>(StringComparer.Ordinal);
        foreach (var entry in desired.OfType<JsonObject>())
        {
            bool enabled = entry["enabled"]?.GetValue<bool>() ?? throw Invalid("traverse");
            if (entry.Required("kind") == "official")
            {
                if (added.Add("official")) official["enabled"] = enabled;
                continue;
            }
            if (entry.Required("kind") != "custom") throw Invalid("traverse");
            var url = entry.Required("url");
            if (added.Add(url)) sources.Add(entry.DeepClone());
        }
        return new() { ["sources"] = sources };
    }

    private static void SourceHost(JsonObject settings, JsonObject fields, bool remove)
    {
        var hosts = settings["source_control"]!["hosts"]!.AsObject();
        string host = fields.Required("host").Trim().ToLowerInvariant();
        if (remove)
        {
            hosts.Remove(host);
            return;
        }
        var kind = fields.Required("kind");
        if (kind is not ("github" or "gitlab" or "gitea" or "forgejo" or "bitbucket" or "azure"))
            throw Invalid("source_control_host");
        host = ForgeHosts.Normalize(host, kind);
        var entry = (hosts[host] ??= new JsonObject { ["kind"] = kind, ["enabled"] = true, ["account"] = null }).AsObject();
        if (entry.Required("kind") != kind)
            throw new ProtocolException("invalid_host", "A host's kind cannot change.");
        if (fields["enabled"] is JsonNode toggle) entry["enabled"] = toggle.GetValue<bool>();
        if (fields.TryGetPropertyValue("account", out var account))
            entry["account"] = string.IsNullOrWhiteSpace((string?)account) ? null : (string?)account;
    }
}
