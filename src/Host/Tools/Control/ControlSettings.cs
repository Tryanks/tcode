using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed partial class ControlTools
{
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

    private JsonObject GetSettings(JsonObject args)
    {
        var keys = args["keys"] is JsonArray ? Strings(args["keys"]).Distinct() : host.Settings.Select(k => k.Key)
            .Where(KnownSettings.Contains);
        var settings = new JsonObject();
        foreach (var key in keys)
        {
            if (!KnownSettings.Contains(key) || !host.Settings.ContainsKey(key)) throw Invalid($"Unknown settings key {key}.");
            settings[key] = host.Settings[key]?.DeepClone();
        }
        return new()
        {
            ["settings"] = settings, ["redacted"] = ControlText.Scrub(settings, true),
            ["omitted"] = new JsonArray("Environment variable values", "Unknown settings keys")
        };
    }

    private async Task<JsonObject> PatchSettings(Origin origin, JsonObject args, CancellationToken cancel)
    {
        if (args["patch"] is not JsonObject patch || Text(patch["type"]) is not string type ||
            type is not ("language" or "theme_mode" or "word_wrap_diffs" or "live_command_panel_disabled" or
                "inactive_frame_throttle_disabled" or "scroll_to_latest_on_send" or "shorten_long_commands"))
            throw Refused("Control can change only display preferences.");
        await InvokeCommand(origin, "patch_settings", new() { ["patch"] = patch.DeepClone() }, cancel);
        Audit(origin, origin.Actor, "patch_settings", type);
        return new() { ["applied"] = type };
    }

    private async Task<JsonObject> SetGuide(Origin origin, JsonObject args, CancellationToken cancel)
    {
        var model = origin.Actor.Meta["guide_for"] as JsonObject ??
            throw Refused("Only a model research thread can save a guide.");
        var guide = Copy(model);
        guide["text"] = args.Required("guide").Trim();
        guide["thread_id"] = origin.Id;
        guide["researched_at"] = Wire.Now / 1000;
        await InvokeCommand(origin, "patch_settings", new() { ["patch"] = Wire.Tag("model_guide", guide) }, cancel);
        Audit(origin, origin.Actor, "set_model_guide", model.Required("model"));
        return new() { ["stored"] = model.Required("model") };
    }

    private sealed record Grant(bool Allowed, HashSet<string>? Models, HashSet<string>? Agents)
    {
        public bool Permits(string? model, string? agent)
            => Allowed && (Models is null || model is not null && Models.Contains(model)) &&
                (Agents is null || agent is not null && Agents.Contains(agent));
    }

    private Grant Access(Origin origin, string profile)
    {
        HashSet<string>? models = null, agents = null;
        var scopes = new List<JsonNode?> { host.Settings["control"]?["agents"] };
        if (origin.Source.SpaceId is not null)
        {
            if (origin.Source.Policy?["agents"] is not JsonObject policy) return new(false, null, null);
            scopes.Add(policy);
        }
        foreach (var scope in scopes)
        {
            if (scope is null || Text(scope["type"]) == "every") continue;
            if (Text(scope["type"]) != "only") return new(false, null, null);
            var row = Objects(scope["content"]).FirstOrDefault(g => Text(g["profile_id"]) == profile);
            if (row is null) return new(false, null, null);
            if (profile == "acp")
            {
                var allowed = Strings(row["acp_agents"]);
                if (agents is null) agents = allowed.ToHashSet();
                else agents.IntersectWith(allowed);
            }
            else if (Text(row["models"]?["type"]) != "every")
            {
                var allowed = Strings(row["models"]?["content"]);
                if (models is null) models = allowed.ToHashSet();
                else models.IntersectWith(allowed);
            }
        }
        return new(true, models, agents);
    }

    private JsonObject ListProviders(Origin origin)
    {
        var snapshot = host.Providers?.Snapshot(origin.Source) ?? new();
        var native = ProviderCapabilities.Native.Append("acp");
        var rows = new JsonArray();
        foreach (string kind in native)
        {
            var harness = Providers.Harness.Get(kind);
            var profiles = new JsonArray();
            var available = new Dictionary<string, JsonObject>(StringComparer.Ordinal);

            void Account(string id, JsonObject settings)
            {
                var grant = Access(origin, id);
                if (!grant.Allowed) return;
                bool Allowed(string model) => grant.Models is null || grant.Models.Contains(model);
                var catalog = host.Providers is IProviderCatalog && kind != "acp"
                    ? ProviderCatalog.Models(host.Providers, kind, id, null) : snapshot["model_catalogs"]?[kind];
                foreach (var model in Objects(catalog))
                    if (Text(model["id"]) is { Length: > 0 } key && Allowed(key)) available.TryAdd(key, model);
                var profile = new JsonObject
                {
                    ["id"] = id, ["display_name"] = Text(settings["display_name"]) ?? harness.Name,
                    ["enabled"] = Flag(settings["enabled"], true),
                    ["status"] = snapshot["provider_snapshots"]?[id]?.DeepClone(),
                    ["usage"] = snapshot["provider_usage"]?[id]?.DeepClone(),
                    ["env_names"] = TextList(Objects(settings["env"]).Select(v => Text(v["name"])).OfType<string>()),
                    ["custom_models"] = TextList(Strings(settings["custom_models"]).Where(Allowed)),
                    ["hidden_models"] = TextList(Strings(settings["hidden_models"]).Where(Allowed))
                };
                if (grant.Models is not null) profile["startable_models"] = TextList(grant.Models);
                profiles.Add(profile);
            }

            Account(harness.Id, host.Settings["providers"]?[harness.Key] as JsonObject ?? new());
            if (host.Settings["profiles"] is JsonObject accounts)
                foreach (var (id, account) in accounts)
                    if (account is JsonObject profile && Text(profile["kind"]) == kind) Account(id, profile);
            if (profiles.Count == 0) continue;
            var capabilities = ProviderCapabilities.For(kind);
            var caps = new JsonObject
            {
                ["steering"] = Flag(capabilities["supports_steering"]), ["fork"] = Flag(capabilities["supports_fork"]),
                ["fork_at"] = Flag(capabilities["fork_at"]), ["native_rewind"] = capabilities["rewind"]?.DeepClone(),
                ["manual_compaction"] = Flag(capabilities["manual_compaction"]), ["goals"] = capabilities["goals"]?.DeepClone(),
                ["per_turn_effort"] = Flag(capabilities["per_turn_effort"]), ["mcp_servers"] = Flag(capabilities["mcp_servers"]),
                ["native_computer_use"] = Flag(capabilities["native_computer_use"])
            };
            var row = new JsonObject
            {
                ["kind"] = harness.Key, ["caps"] = caps, ["profiles"] = profiles,
                ["version"] = snapshot["provider_versions"]?[kind]?.DeepClone(),
                ["models"] = List(available.Values.Select(m => new JsonObject
                {
                    ["id"] = Text(m["id"]), ["display_name"] = Text(m["display_name"]) ?? Text(m["id"]),
                    ["is_default"] = Flag(m["is_default"])
                })),
                ["models_loading"] = Flag(snapshot["models_loading"]?[kind])
            };
            Optional(row, "models_error", snapshot["model_errors"]?[kind]);
            if (kind == "acp" && host.Settings["acp_agents"] is JsonObject acp)
            {
                var grant = Access(origin, harness.Id);
                var agents = new JsonArray();
                foreach (var (id, item) in acp)
                    if (item is JsonObject agent && !ProviderNames.NativeDuplicate(id) && grant.Permits(null, id))
                        agents.Add(new JsonObject
                        {
                            ["id"] = id, ["name"] = Text(agent["name"]) ?? id, ["version"] = Text(agent["version"]) ?? "",
                            ["enabled"] = Flag(agent["enabled"], true)
                        });
                if (agents.Count > 0) row["acp_agents"] = agents;
            }
            rows.Add(row);
        }
        ControlText.Scrub(rows);
        return new() { ["providers"] = rows };
    }
}
