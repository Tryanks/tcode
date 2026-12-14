using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private static string ProviderLabel(string provider) => provider switch
    {
        "claude_code" => "Claude Code", "codex" => "Codex", "open_code" => "OpenCode",
        "cursor" => "Cursor", "grok" => "Grok", "antigravity" => "Antigravity",
        "acp" => "ACP", _ => provider
    };

    private JsonObject? Profile(string provider, string? profile)
    {
        if (profile != null && profile != ProviderCapabilities.Builtin(provider))
            return host.Settings["profiles"]?[profile] as JsonObject;
        return host.Settings["providers"]?[ProviderCapabilities.Key(provider)] as JsonObject;
    }

    private string ProfileLabel(string provider, string? profile)
        => (string?)Profile(provider, profile)?["display_name"] ?? ProviderLabel(provider);

    private static JsonObject? Choice(JsonNode? options, string id)
        => Rows(options).FirstOrDefault(o => (string?)o["id"] == id);
    private static JsonNode? Value(JsonNode? options, string id) => Choice(options, id)?["value"];
    private static void Select(JsonArray selections, string id, JsonNode? value)
    {
        if (Choice(selections, id) is { } old) selections.Remove(old);
        if (value != null) selections.Add(new JsonObject { ["id"] = id, ["value"] = value.DeepClone() });
    }

    private bool Enabled(string provider, string? profile)
    {
        var config = Profile(provider, profile);
        if (profile != null && profile != ProviderCapabilities.Builtin(provider) && (string?)config?["kind"] != provider)
            return false;
        return config?["enabled"] == null || Flag(config["enabled"]);
    }

    private bool AvailableAgent(string? id, bool forNew)
        => id != null && host.Settings["acp_agents"]?[id] is JsonObject agent &&
            (agent["enabled"] == null || Flag(agent["enabled"])) &&
            (!forNew || !Providers.Harness.NativeDuplicate(id));

    private JsonArray Catalog(string provider, string? profile, string? acp)
        => host.Providers is { } runtime ? ProviderCatalog.Models(runtime, provider, profile, acp) : [];

    private JsonArray Models(JsonObject meta)
        => Catalog(meta.Required("provider"), (string?)meta["profile_id"], (string?)meta["acp_agent_id"]);

    private void SeedCommands(SessionState state)
    {
        var m = state.Meta;
        if (host.Providers == null) return;
        var commands = ProviderCatalog.Commands(host.Providers, m.Required("provider"), (string?)m["profile_id"], (string?)m["acp_agent_id"]);
        state.Extras["provider_commands"] = commands.DeepClone();
        state.Status["provider_commands"] = commands.DeepClone();
    }

    private JsonObject? Model(JsonObject meta)
    {
        var models = Models(meta);
        return meta["model"] is { } model ? Choice(models, model.ToString()) : Rows(models).FirstOrDefault(m => Flag(m["is_default"]));
    }

    private void ChooseVisibleProfile(JsonObject m, HostPeer peer)
    {
        string provider = m.Required("provider");
        string? profile = (string?)m["profile_id"];
        if (provider == "acp" && AvailableAgent((string?)m["acp_agent_id"], true))
            return;
        var options = new List<(string Provider, string? Profile)>();
        foreach (string kind in ProviderCapabilities.Native)
        {
            options.Add((kind, null));
            if (host.Settings["profiles"] is JsonObject profiles)
                foreach (var pair in profiles.Where(p => (string?)p.Value?["kind"] == kind))
                    options.Add((kind, pair.Key));
        }
        foreach (var (kind, candidate) in options.OrderBy(p => p.Provider == provider && p.Profile == profile ? 0 :
            p.Provider == provider ? 1 : 2))
        {
            if (!Enabled(kind, candidate)) continue;
            var hidden = Profile(kind, candidate)?["hidden_models"];
            var models = Catalog(kind, candidate, null);
            var current = provider == kind && candidate == profile;
            string? choice = current ? (string?)m["model"] : null;
            choice ??= (string?)Rows(models).FirstOrDefault(x => Flag(x["is_default"]))?["id"];
            if (current && (choice != null ? !Has(hidden, choice) : hidden is not JsonArray { Count: > 0 })) return;
            var selected = Rows(models).Where(x => !Has(hidden, x.Required("id")))
                .OrderByDescending(x => Flag(x["is_default"])).FirstOrDefault();
            if (selected == null && hidden is JsonArray { Count: > 0 }) continue;
            m["provider"] = kind;
            Put(m, "profile_id", candidate);
            m.Remove("acp_agent_id");
            m["model"] = selected?["id"]?.DeepClone();
            return;
        }
        throw new ProtocolException("no_available_model", "Enable a provider and a visible model first.");
    }

    private void SetDefaults(JsonObject m, JsonObject? inherited)
    {
        string provider = m.Required("provider");
        string? profile = (string?)m["profile_id"];
        var selections = new JsonArray();
        var prior = All().Where(r => !r.Draft && r.Provider == provider && (string?)r.Meta["profile_id"] == profile
                && (string?)r.Meta["model"] == (string?)m["model"])
            .MaxBy(r => Int(r.Meta["updated_at"]));
        var compatible = (string?)inherited?["provider"] == provider && (string?)inherited["profile_id"] == profile;
        var previous = compatible ? inherited?["option_selections"] : null;
        Select(selections, "reasoningEffort", Value(prior?.Meta["option_selections"] ?? previous, "reasoningEffort"));
        if (ProviderCapabilities.Permission(provider) is { } permission)
        {
            var key = ProviderCapabilities.Key(provider);
            var id = permission.Required("id");
            var project = host.Projects.GetValueOrDefault((string?)m["project_id"] ?? "");
            var configured = project?["permission_defaults"]?[key] ?? Profile(provider, null)?["default_permission"];
            var value = configured ?? Value(previous, id) ?? permission["recommended"];
            if ((string?)permission["kind"] == "boolean" && bool.TryParse(value?.ToString(), out bool enabled)) value = enabled;
            Select(selections, id, value);
        }
        m["option_selections"] = selections;
    }

    private JsonArray Descriptors(Resident r)
    {
        var descriptors = new JsonArray();
        if (r.Options != null)
            descriptors = (JsonArray)r.Options.DeepClone();
        else if (r.Provider == "acp" && r.Meta["acp_agent_id"] is { } id && host.Providers != null)
            descriptors = (JsonArray)ProviderCatalog.AcpOptions(host.Providers, id.ToString()).DeepClone();
        else if (Model(r.Meta)?["options"] is JsonArray catalog)
            descriptors = (JsonArray)catalog.DeepClone();
        if (!Rows(descriptors).Any(o => (string?)o["role"] == "permission")
            && ProviderCapabilities.Permission(r.Provider) is { } permission && Choice(descriptors, permission.Required("id")) == null)
            descriptors.Add(permission);
        return descriptors;
    }

    private static long? Window(JsonNode? value)
    {
        if (value == null) return null;
        if (value is JsonValue node && !node.TryGetValue<string>(out _)) return Int(value);
        var text = value.ToString().Trim().ToLowerInvariant();
        bool suffix = text.EndsWith('k') || text.EndsWith('m');
        if (!long.TryParse(suffix ? text[..^1] : text, out long n) || n < 0 || n > long.MaxValue / 1000000) return null;
        return text.EndsWith('m') ? n * 1000000 : suffix || n < 1000 ? n * 1000 : n;
    }

    private static bool ChangedOptions(Resident r, bool perTurnEffort)
    {
        if (r.Binding == null) return false;
        JsonObject Filter(JsonNode? selections)
        {
            var result = new JsonObject();
            foreach (var row in Rows(selections))
            {
                var key = row.Required("id");
                if (perTurnEffort && key == "reasoningEffort") continue;
                result[key] = row["value"]?.DeepClone();
            }
            return result;
        }
        return !JsonNode.DeepEquals(Filter(r.Meta["option_selections"]), Filter(r.Binding.Options));
    }

    private void ProjectSelection(Resident r)
    {
        var s = r.Status;
        var requested = ArrayAt(r.Meta, "option_selections");
        var descriptors = Descriptors(r);
        var unconfirmed = new JsonArray();
        var selected = r.Binding == null ? (JsonArray)requested.DeepClone() : new JsonArray();
        foreach (var d in Rows(descriptors))
        {
            string id = d.Required("id");
            if (r.Binding == null)
            {
                if (Choice(selected, id) == null) Select(selected, id, d["default_value"]);
            }
            else if (ProviderCapabilities.Confirms(r.Provider, id) && Choice(r.Confirmed, id) is { } actual && actual["value"] != null)
                selected.Add(actual.DeepClone());
            else
            {
                unconfirmed.Add(id);
                Select(selected, id, Value(r.Binding.Options, id));
            }
        }
        s["provider_option_descriptors"] = descriptors;
        s["provider_option_selections"] = selected;
        s["provider_option_requested_selections"] = requested.DeepClone();
        s["provider_option_unconfirmed"] = unconfirmed;
        Put(s, "running_model", r.ModelKnown ? r.ConfirmedModel : r.Binding?.Model);
        s["model_unconfirmed"] = r.Binding != null && !r.ModelKnown;
        s["model_pending_restart"] = r.Binding != null && (string?)r.Meta["model"] != r.Binding.Model;
        s["options_pending_restart"] = ChangedOptions(r, Flag(Caps(r.Provider)["per_turn_effort"]));
        if (Window(Value(selected, "contextWindow")) is long window && Int(s["context_window"]) is long actualWindow)
            s["context_window"] = Math.Min(actualWindow, window);
    }

    private void RegisterSelection()
    {
        host.Command("set_active_model", call =>
        {
            var r = Writable(call);
            ChooseModel(r, call.Args.Required("provider"), (string?)call.Args["model"], (string?)call.Args["profile_id"], null);
            return Wire.Unit();
        });
        host.Command("set_active_acp_agent", call =>
        {
            var r = Writable(call);
            var id = call.Args.Required("id");
            if (!AvailableAgent(id, r.Draft || (string?)r.Meta["acp_agent_id"] != id))
                throw new ProtocolException("unknown_acp_agent", "Select an enabled, installed ACP agent.");
            ChooseModel(r, "acp", (string?)call.Args["model"], null, id);
            return Wire.Unit();
        });
        host.Command("set_active_option", SetOption);
    }

    private static JsonObject Source(Resident r)
    {
        if (r.Meta["pending_relay"] is JsonObject prior) return Copy(prior);
        var source = new JsonObject { ["from_provider"] = r.Provider, ["from_options"] = r.Meta["option_selections"]?.DeepClone() ?? new JsonArray() };
        Put(source, "from_model", r.Meta["model"]);
        Put(source, "from_profile", r.Meta["profile_id"]);
        Put(source, "from_acp_agent", r.Meta["acp_agent_id"]);
        return source;
    }

    private void ChooseModel(Resident r, string provider, string? model, string? profile, string? acp)
    {
        var caps = Caps(provider);
        if (!Enabled(provider, profile)) throw new ProtocolException("unknown_profile", "The selected provider profile is unavailable.");
        if (profile == ProviderCapabilities.Builtin(provider)) profile = null;
        var m = r.Meta;
        string? currentId = (string?)m["acp_agent_id"];
        if (provider == "acp") acp ??= currentId ?? throw new ProtocolException("unknown_acp_agent", "Select an installed ACP agent.");
        bool same = r.Provider == provider && profile == (string?)m["profile_id"] && acp == currentId;
        m.Remove("collaboration_id");
        if (same && model == (string?)m["model"]) { Signal(r); return; }
        var source = Source(r);
        var old = Copy(m);
        bool returning = m["pending_relay"] != null && provider == (string?)source["from_provider"] &&
            profile == (string?)source["from_profile"] && acp == (string?)source["from_acp_agent"];
        if (returning)
        {
            m.Remove("pending_relay");
            model ??= (string?)source["from_model"];
        }
        else if (!same && !r.Draft)
        {
            bool transfer = Flag(caps["session_transfer"]) && (string?)source["from_provider"] == provider
                && m["resume_cursor"] != null && m["moved_from"] == null
                && IsAccount(provider, (string?)source["from_profile"]) && IsAccount(provider, profile);
            if (transfer)
            {
                m.Remove("pending_relay");
                string home = (string?)m["session_transfer_from"] ?? (string?)source["from_profile"] ?? ProviderCapabilities.Builtin(provider);
                Put(m, "session_transfer_from", home == (profile ?? ProviderCapabilities.Builtin(provider)) ? null : home);
            }
            else if (Meaningful(r) || r.Turn || r.Delivery != null)
                m["pending_relay"] = source;
            else
            {
                m["resume_cursor"] = null;
                m.Remove("pending_fork");
                m.Remove("session_transfer_from");
            }
        }
        m["provider"] = provider;
        Put(m, "profile_id", profile);
        Put(m, "acp_agent_id", acp);
        m["model"] = model;
        if (returning && (string?)source["from_model"] == model)
            m["option_selections"] = source["from_options"]?.DeepClone() ?? new JsonArray();
        else SetDefaults(m, same ? old : null);
        if (!same || r.Process == null)
        {
            r.Options = null;
            r.Confirmed = null;
            SeedCommands(r.State);
        }
        r.Refused = null;
        r.StartFailed = false;
        Signal(r);
        if (r.Queue.Count > 0) Wake(r);
    }

    private bool IsAccount(string provider, string? profile)
    {
        var env = Rows(Profile(provider, profile)?["env"]);
        return !env.Any(e => (string?)e["name"] is "ANTHROPIC_API_KEY" or "ANTHROPIC_BASE_URL" or "ANTHROPIC_AUTH_TOKEN");
    }

    private static bool RestartRequired(JsonObject? descriptor, JsonNode? value)
    {
        var selected = Rows(descriptor?["options"]).FirstOrDefault(o => JsonNode.DeepEquals(o["value"], value));
        return (string?)(selected?["apply"] ?? descriptor?["apply"]) == "restart";
    }

    private async Task<JsonObject> SetOption(HostCall call)
    {
        var r = Writable(call);
        string id = call.Args.Required("id");
        var descriptor = Choice(Descriptors(r), id);
        var selections = ArrayAt(r.Meta, "option_selections");
        var value = call.Args["value"];
        bool permission = (string?)descriptor?["role"] == "permission";
        if (permission) value ??= descriptor?["default_value"];
        bool restart = RestartRequired(descriptor, value) || RestartRequired(descriptor, Value(r.Binding?.Options, id));
        Select(selections, id, value);
        r.Refused = null;
        if (r.Process != null && !restart && value != null && r.Binding?.Provider == r.Provider &&
            (permission || ProviderCapabilities.PushesLive(r.Provider, id)))
        {
            var binding = r.Binding;
            await r.Process.SendAsync(new(SessionVerb.SetOption, new() { ["id"] = id, ["value"] = value.DeepClone() }), call.Cancel);
            if (binding == r.Binding && binding.Options != null) Select(binding.Options, id, value);
        }
        Signal(r);
        return Wire.Unit();
    }

    private void AdoptOptions(Resident r, JsonObject fields)
    {
        r.Options = fields["descriptors"]?.DeepClone() as JsonArray ?? [];
        r.Confirmed ??= [];
        bool wire = (string?)Caps(r.Provider)["option_descriptors"] == "wire";
        foreach (var row in Rows(fields["selections"]))
        {
            string id = row.Required("id");
            var value = row["value"];
            if (Choice(r.Confirmed, id) is { } old) r.Confirmed.Remove(old);
            r.Confirmed.Add(row.DeepClone());
            if (!wire || value == null || r.Binding?.Options is not { } active || r.Binding.Provider != r.Provider) continue;
            var requested = ArrayAt(r.Meta, "option_selections");
            var proposed = Value(requested, id);
            var descriptor = Choice(r.Options, id);
            bool pending = !JsonNode.DeepEquals(proposed, Value(active, id)) && (RestartRequired(descriptor, proposed) ||
                RestartRequired(descriptor, Value(active, id)));
            Select(active, id, value);
            if (!pending) Select(requested, id, value);
        }
    }
}
