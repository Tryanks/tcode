using System.Text.Json;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed class HarnessProfiles(HostRuntime host)
{
    private readonly Dictionary<string, int> revisions = [];
    private readonly Dictionary<string, JsonObject> configurations = [];
    private readonly HashSet<string> reserved = [];
    private readonly HashSet<Task> writes = [];
    private long secretsRevision;
    private string HomeRoot => Path.Combine(host.DataDirectory, "profile-homes");
    private JsonObject Providers => host.Settings.Ensure("providers");
    private JsonObject Accounts => host.Settings.Ensure("profiles");
    internal JsonObject Agents => host.Settings.Ensure("acp_agents");
    internal JsonObject SecretNames { get; private set; } = new();
    internal string? SecretsUnreadable { get; private set; }
    internal event Action<string>? Changed;
    internal event Action<string>? Login;
    internal event Action? Published;
    internal event Action? NamesChanged;

    internal void Register()
    {
        host.Command("update_profile_settings", Patch);
        host.Command("set_profile_secret", SetSecretAsync);
        host.Command("create_third_party_profile", CreateAsync);
        host.Command("create_account_profile", CreateAsync);
        host.Command("delete_profile", DeleteAsync);
        host.Command("toggle_favorite_model", ToggleFavorite);
        host.Command("add_custom_acp_agent", AddCustom);
        host.Command("update_acp_agent", UpdateAgent);
        host.Command("remove_acp_agent", RemoveAgentAsync);
        host.SettingsChanged += Synchronize;
        host.Started += Synchronize;
        foreach (var profile in All()) configurations[profile.Slot] = profile.Configuration();
    }

    internal static string Slug(string name)
        => new string(name.Trim().Select(c => char.IsAsciiLetterOrDigit(c) ? char.ToLowerInvariant(c) : '-').ToArray()).Trim('-');

    internal HarnessProfile Resolve(string id)
    {
        var kind = ProviderCapabilities.Native.FirstOrDefault(p => ProviderCapabilities.Builtin(p) == id);
        var own = Accounts.Object(id);
        bool builtin = kind is not null;
        kind ??= own.Text("kind") ?? throw new ProtocolException("unknown_profile", "Choose an available account.");
        var harness = Harness.Get(kind);
        var shared = Providers.Object(harness.Key)?.Copy() ?? new JsonObject();
        if (builtin) own = shared;
        else
        {
            own = own!.Copy();
            foreach (string field in new[] { "binary_path", "launch_args" })
                own[field] ??= shared[field]?.DeepClone();
        }
        return new(harness, id, own, shared, revisions.GetValueOrDefault(id));
    }

    internal HarnessProfile Acp(string id)
    {
        var settings = Agents.Object(id) ?? throw new ProtocolException("unknown_acp_agent", "The ACP agent is no longer installed.");
        return new(Harness.Get("acp"), id, settings.Copy(), new(), revisions.GetValueOrDefault("acp:" + id));
    }

    internal HarnessProfile Select(ProviderLaunch launch)
    {
        var profile = launch.Provider == "acp"
            ? Acp(launch.AcpAgentId ?? throw new ProtocolException("unknown_acp_agent", "Choose an installed ACP agent."))
            : Resolve(launch.ProfileId ?? Harness.Get(launch.Provider).Id);
        if (profile.Kind != launch.Provider)
            throw new ProtocolException("invalid_profile", "The selected account belongs to another provider.");
        if (!profile.Enabled) throw new ProtocolException("provider_disabled", "Enable the selected account before sending.");
        return profile;
    }

    internal IEnumerable<HarnessProfile> All()
    {
        foreach (var kind in ProviderCapabilities.Native) yield return Resolve(ProviderCapabilities.Builtin(kind));
        foreach (var (id, row) in Accounts)
            if (row.Text("kind") is { } kind && ProviderCapabilities.Native.Contains(kind)) yield return Resolve(id);
        foreach (var (id, row) in Agents)
            if (row is JsonObject) yield return Acp(id);
    }

    internal bool Current(HarnessProfile profile)
        => revisions.GetValueOrDefault(profile.Slot) == profile.Revision && configurations.ContainsKey(profile.Slot);

    private void Synchronize()
    {
        var next = All().ToDictionary(p => p.Slot, p => p.Configuration());
        var slots = configurations.Keys.Union(next.Keys).Where(slot =>
            !JsonNode.DeepEquals(configurations.GetValueOrDefault(slot), next.GetValueOrDefault(slot))).ToArray();
        configurations.Clear();
        foreach (var pair in next) configurations.Add(pair.Key, pair.Value);
        foreach (var slot in slots) Invalidate(slot);
        if (slots.Length > 0) NamesChanged?.Invoke();
        Published?.Invoke();
    }

    private void Invalidate(string slot)
    {
        revisions[slot] = revisions.GetValueOrDefault(slot) + 1;
        Changed?.Invoke(slot);
    }

    internal async Task ReadNamesAsync()
    {
        var version = ++secretsRevision;
        try
        {
            var all = await host.ReadSecretsAsync();
            if (version != secretsRevision) return;
            var names = new JsonObject();
            foreach (var profile in All())
            {
                SaveNames(profile.Slot, profile.Settings.Rows("env"));
                if (profile.Builtin) SaveNames("harness:" + profile.Harness.Key, profile.Shared.Rows("shared_env"));
            }
            SecretNames = names;
            SecretsUnreadable = null;

            void SaveNames(string id, IEnumerable<JsonObject> rows)
            {
                names[id] = StringArray(rows.Where(row => row.Flag("sensitive"))
                    .Select(row => row.Text("name")).OfType<string>().Where(name => all.Object(id).Text(name) is not null).Distinct());
            }
        }
        catch (Exception e) when (e is IOException or JsonException or UnauthorizedAccessException or InvalidDataException)
        {
            if (version != secretsRevision) return;
            SecretsUnreadable = e.Message;
            SecretNames = new();
        }
        Published?.Invoke();
    }

    internal async Task<HarnessCommand> CommandAsync(HarnessProfile profile, string cwd, bool session = false)
    {
        if (writes.Count > 0) await Task.WhenAll(writes.ToArray());
        var secrets = profile.Settings.Rows("env").Concat(profile.Shared.Rows("shared_env")).Any(r => r.Flag("sensitive"))
            ? await host.ReadSecretsAsync() : new JsonObject();
        if (!Current(profile)) throw new ProtocolException("provider_configuration_changed", "Account settings changed. Try again.");
        return profile.Command(secrets, cwd, session);
    }

    private async Task WriteSecretsAsync(Action<JsonObject> mutate)
    {
        var write = host.UpdateSecretsAsync(mutate);
        writes.Add(write);
        try { await write; }
        catch (Exception e) when (e is IOException or JsonException or UnauthorizedAccessException or InvalidDataException)
        {
            SecretsUnreadable = e.Message;
            Published?.Invoke();
            throw new ProtocolException("file_unreadable", e.Message);
        }
        finally { writes.Remove(write); }
    }

    private async Task<JsonObject> SetSecretAsync(HostCall call)
    {
        var id = call.Args.Required("profile_id");
        var name = call.Args.Required("name").Trim();
        var value = call.Args.Text("value");
        var affected = All().Where(p => p.Slot == id || id == "harness:" + p.Harness.Key && p.Kind != "acp").ToList();
        if (affected.Count == 0) throw new ProtocolException("unknown_profile", "The account is no longer available.");
        await WriteSecretsAsync(all =>
        {
            var row = all.Ensure(id);
            if (value is not null) row[name] = value;
            else row.Remove(name);
            if (row.Count == 0) all.Remove(id);
        });
        foreach (var profile in affected) Invalidate(profile.Slot);
        await ReadNamesAsync();
        return Wire.Unit();
    }

    private static JsonArray EnvironmentRows(JsonNode? input)
    {
        if (input is not JsonArray rows) throw new ProtocolException("decode_error", "Expected a list of environment variables.");
        var result = new JsonArray();
        foreach (var row in rows)
        {
            if (row.Trimmed("name") is not { } name) continue;
            if (name.IndexOfAny(['=', '\0']) >= 0) throw new ProtocolException("invalid_environment", "Invalid environment variable name.");
            var sensitive = row.Flag("sensitive");
            result.Add(new JsonObject { ["name"] = name, ["sensitive"] = sensitive, ["value"] = sensitive ? "" : row.Text("value") ?? "" });
        }
        return result;
    }

    private static void ValidateEndpoint(string url)
    {
        if (!Uri.TryCreate(url, UriKind.Absolute, out var uri) || uri.Scheme is not ("http" or "https") || uri.UserInfo.Length > 0)
            throw new ProtocolException("invalid_endpoint", "Choose a valid HTTP endpoint without embedded credentials.");
    }

    private static void UpdateEndpoint(JsonObject target, Harness harness, JsonObject edit)
    {
        var field = edit.Required("field");
        var name = harness.EndpointVariable(field);
        if (name == null || !edit.ContainsKey("text") || edit["text"] != null && (field == "key" || edit.Text("text") == null))
            throw new ProtocolException("invalid_patch", "Expected a supported endpoint field without credentials.");
        var text = edit.Trimmed("text");
        if (field == "base_url" && text != null) ValidateEndpoint(text);
        var entries = target["env"]?.DeepClone() as JsonArray ?? new();
        var matches = entries.OfType<JsonObject>().Where(row => row.Text("name") == name).ToArray();
        var previous = matches.LastOrDefault().Text("value");
        foreach (var old in matches) entries.Remove(old);
        if (text != null || field == "key")
            entries.Add(new JsonObject { ["name"] = name, ["value"] = text ?? "", ["sensitive"] = field == "key" });
        if (field == "model" && previous != text)
        {
            var models = target.Strings("custom_models").Where(model => model != previous).ToList();
            if (text != null && !models.Contains(text)) models.Add(text);
            target["custom_models"] = StringArray(models);
        }
        target["env"] = entries;
    }

    private static void SetModelShown(JsonObject settings, JsonObject patch)
    {
        if (patch.Trimmed("model") is not { } model || patch["shown"] is not JsonValue flag ||
            !flag.TryGetValue<bool>(out var shown))
            throw new ProtocolException("invalid_patch", "Expected a model name and a visibility flag.");
        var hidden = (settings["hidden_models"] as JsonArray ?? []).Select(n => (string?)n)
            .OfType<string>().Distinct(StringComparer.Ordinal).ToList();
        if (shown) hidden.Remove(model);
        else if (!hidden.Contains(model)) hidden.Add(model);
        settings["hidden_models"] = StringArray(hidden);
    }

    private JsonObject Patch(HostCall call)
    {
        var profile = Resolve(call.Args.Required("profile_id"));
        var patch = call.Args.Object("patch") ?? throw new ProtocolException("decode_error", "Missing settings patch.");
        var field = patch.Required("kind");
        var value = patch["value"];
        var target = profile.Builtin ? Providers.Ensure(profile.Harness.Key) : Accounts.Ensure(profile.Id);
        switch (field)
        {
            case "set_harness_enabled":
                Providers.Ensure(profile.Harness.Key)["enabled"] = value.Flag("enabled");
                foreach (var (_, entry) in Accounts)
                    if (entry is JsonObject model && model.Text("kind") == profile.Kind) model["enabled"] = value.Flag("enabled");
                break;
            case "set_enabled": target["enabled"] = value.Flag("enabled"); break;
            case "set_env": target["env"] = EnvironmentRows(value); break;
            case "set_endpoint_field" when !profile.Builtin && value is JsonObject edit:
                UpdateEndpoint(target, profile.Harness, edit);
                break;
            case "set_shared_env" when profile.Builtin: target["shared_env"] = EnvironmentRows(value); break;
            case "set_toggle" when profile.Builtin && profile.Kind == "pi" && value.Text("id") == "trust_project_extensions":
                target["pi_trust_project_extensions"] = value.Flag("enabled");
                break;
            case "set_model_shown" when value is JsonObject change: SetModelShown(target, change); break;
            case "set_custom_models" or "set_hidden_models" when value is JsonArray models:
                target[field[4..]] = StringArray(models.Select(m => m?.GetValue<string>()?.Trim()).OfType<string>().Where(m => m.Length > 0).Distinct());
                break;
            case "set_binary_path" or "set_display_name" or "set_accent_color" or "set_launch_args":
            case "set_home_path" or "set_default_permission" when profile.Builtin:
                if ((string?)value is { } text && text.Trim() is { Length: > 0 } clean) target[field[4..]] = clean;
                else target.Remove(field[4..]);
                break;
            default: throw new ProtocolException("invalid_patch", "The setting is unavailable for this account.");
        }
        host.NotifySettingsChanged();
        return Wire.Unit();
    }

    private async Task<JsonObject> CreateAsync(HostCall call)
    {
        var harness = Harness.Get(call.Args.Required("provider"));
        var endpoint = call.Type == "create_third_party_profile";
        if (endpoint && harness.Kind != "claude_code") throw new ProtocolException("no_endpoint_profiles", "This provider has no endpoint profiles.");
        if (harness.ApiKey is null) throw new ProtocolException("no_account_login", "This provider has no account login.");
        if (harness.ConfigKey is null) throw new ProtocolException("one_account", "This provider uses a single shared account.");
        var name = call.Args.Trimmed("name") ?? (endpoint ? "Third-party" : harness.Name);
        var profile = new JsonObject { ["kind"] = harness.Kind, ["enabled"] = true, ["display_name"] = name };
        if (endpoint)
        {
            var url = call.Args.Required("base_url").Trim();
            ValidateEndpoint(url);
            var env = new JsonArray(new JsonObject { ["name"] = "ANTHROPIC_BASE_URL", ["value"] = url },
                new JsonObject { ["name"] = harness.ApiKey, ["sensitive"] = true, ["value"] = "" });
            if (call.Args.Trimmed("model") is { } model)
            {
                profile["custom_models"] = new JsonArray(model);
                env.Add(new JsonObject { ["name"] = "ANTHROPIC_MODEL", ["value"] = model });
            }
            profile["env"] = env;
        }
        string? source = null;
        if (call.Args.Flag("inherit_config"))
        {
            var builtin = Resolve(harness.Id);
            source = builtin.ConfigDirectory(await CommandAsync(builtin, host.DataDirectory));
        }
        string stem = Slug(name);
        if (stem.Length > 56) stem = stem[..56].TrimEnd('-');
        string slug = (stem.Length > 0 ? stem + "-" : "") + Guid.NewGuid().ToString("D");
        var id = slug;
        for (int index = 2; reserved.Contains(id) || Accounts.ContainsKey(id) || id == "acp" ||
            ProviderCapabilities.Native.Any(p => ProviderCapabilities.Builtin(p) == id) || Directory.Exists(Path.Combine(HomeRoot, id)); index++)
            id = $"{slug}-{index}";
        var home = Path.Combine(HomeRoot, id);
        reserved.Add(id);
        try
        {
            await Task.Run(() => AccountFiles.Seed(harness.Kind, source, home, endpoint), call.Cancel);
            profile["home_path"] = home;
            if (endpoint)
            {
                var key = call.Args.Trimmed("api_key");
                if (key is not null) await WriteSecretsAsync(all => all.Ensure(id)[harness.ApiKey] = key);
            }
            Accounts.Add(id, profile);
        }
        catch
        {
            await Task.Run(() => AccountFiles.RemoveManagedDirectory(HomeRoot, id));
            throw;
        }
        finally { reserved.Remove(id); }
        host.NotifySettingsChanged();
        if (endpoint) return Wire.Unit();
        if (Resolve(id).AccountAvailable) Login?.Invoke(id);
        return Wire.Tag("profile_id", id);
    }

    private async Task<JsonObject> DeleteAsync(HostCall call)
    {
        var profile = Resolve(call.Args.Required("profile_id"));
        if (profile.Builtin) throw new ProtocolException("builtin_profile", "Built-in accounts cannot be deleted.");
        await WriteSecretsAsync(all => all.Remove(profile.Id));
        Accounts.Remove(profile.Id);
        RemoveFavorites("profile_id", profile.Id);
        host.NotifySettingsChanged();
        if (host.Providers is IProviderCatalog runtime) await runtime.Catalog.RemoveAsync(profile);
        if (profile.Settings.Text("home_path") is { } home && home == Path.Combine(HomeRoot, profile.Id)
            && !All().Any(other => other.Settings.Text("home_path") == home))
            await Task.Run(() => AccountFiles.RemoveManagedDirectory(HomeRoot, profile.Id));
        return Wire.Unit();
    }

    internal void RemoveFavorites(string field, string id)
    {
        if (host.Settings["favorite_models"] is not JsonArray rows) return;
        for (int i = rows.Count - 1; i >= 0; i--)
            if (rows[i].Text(field) == id) rows.RemoveAt(i);
    }

    private JsonObject ToggleFavorite(HostCall call)
    {
        var model = call.Args.Required("model");
        var provider = call.Args.Required("provider");
        string? profile = call.Args.Text("profile_id"), agent = call.Args.Text("acp_agent_id");
        if (profile == ProviderCapabilities.Builtin(provider)) profile = null;
        var rows = (host.Settings["favorite_models"] ??= new JsonArray()).AsArray();
        var count = rows.Count;
        for (var i = rows.Count - 1; i >= 0; i--)
        {
            var row = rows[i];
            if (row is JsonValue && (string?)row == model || row.Text("model") == model && row.Text("provider") == provider
                && row.Text("profile_id") == profile && row.Text("acp_agent_id") == agent) rows.RemoveAt(i);
        }
        if (rows.Count == count)
        {
            var row = new JsonObject { ["provider"] = provider, ["model"] = model };
            if (agent is not null) row["acp_agent_id"] = agent;
            if (profile is not null) row["profile_id"] = profile;
            rows.Add(row);
        }
        host.NotifySettingsChanged();
        return Wire.Unit();
    }

    private async Task<JsonObject> RemoveAgentAsync(HostCall call)
    {
        var profile = Acp(call.Args.Required("id"));
        await WriteSecretsAsync(all => all.Remove(profile.Slot));
        Agents.Remove(profile.Id);
        RemoveFavorites("acp_agent_id", profile.Id);
        host.NotifySettingsChanged();
        if (host.Providers is IProviderCatalog runtime) await runtime.Catalog.RemoveAsync(profile);
        if (AccountFiles.FileName(profile.Id))
            await Task.Run(() => AccountFiles.RemoveManagedDirectory(Path.Combine(host.DataDirectory, "acp-agents"), profile.Id));
        return Wire.Unit();
    }

    private JsonObject AddCustom(HostCall call)
    {
        var name = call.Args.Required("name").Trim();
        var command = call.Args.Required("command").Trim();
        var id = "custom:" + Slug(name);
        if (Agents.ContainsKey(id)) throw new ProtocolException("agent_exists", "Choose another name for this ACP agent.");
        Agents[id] = new JsonObject
        {
            ["id"] = id, ["name"] = name, ["version"] = "", ["enabled"] = true, ["env"] = new JsonArray(),
            ["launch"] = new JsonObject
            {
                ["kind"] = "custom", ["command"] = command, ["args"] = StringArray(call.Args.Strings("args")), ["env"] = new JsonArray()
            }
        };
        host.NotifySettingsChanged();
        return Wire.Unit();
    }

    private JsonObject UpdateAgent(HostCall call)
    {
        var agent = Acp(call.Args.Required("id"));
        var patch = call.Args.Object("patch") ?? throw new ProtocolException("decode_error", "Missing ACP patch.");
        var row = Agents[agent.Id]!.AsObject();
        switch (patch.Required("kind"))
        {
            case "set_model_shown": SetModelShown(row, patch); break;
            case "set_enabled": row["enabled"] = patch.Flag("enabled"); break;
            case "set_env": row["env"] = EnvironmentRows(patch["env"]); break;
            case "set_launch_args": row["launch_args"] = patch.Trimmed("launch_args"); break;
            default: throw new ProtocolException("invalid_patch", "Unsupported ACP setting.");
        }
        host.NotifySettingsChanged();
        return Wire.Unit();
    }
}
