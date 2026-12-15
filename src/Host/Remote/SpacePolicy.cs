using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Host;

internal static class SpacePolicy
{
    internal static JsonObject New() => new()
    {
        ["agents"] = Wire.Tag("only", new JsonArray()), ["approval"] = "no_unrestricted", ["terminals"] = false,
        ["git_remote"] = false, ["preview"] = false, ["computer_use"] = false, ["editor"] = false
    };

    internal static JsonObject Legacy() => new()
    {
        ["agents"] = Wire.Tag("every"), ["approval"] = "any", ["terminals"] = true,
        ["git_remote"] = true, ["preview"] = false, ["computer_use"] = true, ["editor"] = false
    };

    internal static void Validate(JsonObject? policy)
    {
        static InvalidDataException Invalid() => new("Invalid space policy.");
        static bool Names(JsonNode? node) => node is JsonArray list && list.All(n => RemoteProtocol.ValidText((string?)n));
        if (policy == null || (string?)policy["approval"] is not ("any" or "no_unrestricted" or "reviewed_only"))
            throw Invalid();
        foreach (var field in new[] { "terminals", "git_remote", "preview", "computer_use", "editor" })
            if (policy[field] is not JsonValue flag || !flag.TryGetValue<bool>(out _)) throw Invalid();
        if (policy["agents"] is not JsonObject agents) throw Invalid();
        if ((string?)agents["type"] == "every") return;
        if ((string?)agents["type"] != "only" || agents["content"] is not JsonArray grants) throw Invalid();
        var known = new HashSet<string>();
        foreach (var item in grants)
        {
            if (item is not JsonObject grant || !RemoteProtocol.ValidText((string?)grant["profile_id"])
                || !known.Add(grant.Required("profile_id")) || grant["models"] is not JsonObject models
                || (string?)models["type"] is not ("only" or "every")
                || (string?)models["type"] == "only" && !Names(models["content"])
                || grant["acp_agents"] != null && !Names(grant["acp_agents"])) throw Invalid();
        }
    }

    private static bool AllowsClass(JsonObject policy, string? approval)
        => (string?)policy["approval"] switch
        {
            "any" => true, "no_unrestricted" => approval is "manual" or "reviewed",
            "reviewed_only" => approval == "reviewed", _ => false
        };

    private static string? Class(JsonObject? descriptor, JsonNode? value)
    {
        if (descriptor?["options"] is not JsonArray options || value is not JsonValue choice ||
            !choice.TryGetValue<string>(out var text)) return null;
        return (string?)options.OfType<JsonObject>().FirstOrDefault(option => (string?)option["value"] == text)?["approval"];
    }

    private static bool Permission(JsonObject policy, string provider, JsonArray? options)
    {
        var descriptor = ProviderCapabilities.Permission(provider);
        var id = (string?)descriptor?["id"];
        if (id == null) return AllowsClass(policy, null);
        var selected = options?.OfType<JsonObject>().Where(o => (string?)o["id"] == id).ToArray() ?? [];
        if (selected.Length == 0) return AllowsClass(policy, Class(descriptor, descriptor!["default_value"]));
        return selected.All(o => AllowsClass(policy, Class(descriptor, o["value"])));
    }

    internal static bool Option(JsonObject policy, string provider, string key, JsonNode? value)
    {
        if (key == "acp:mode") return AllowsClass(policy, null);
        var descriptor = ProviderCapabilities.Permission(provider);
        if ((string?)descriptor?["id"] != key) return true;
        return AllowsClass(policy, Class(descriptor, value ?? descriptor!["default_value"]));
    }

    private static JsonObject? Grant(JsonObject policy, string profile)
        => (policy["agents"]?["content"] as JsonArray)?.OfType<JsonObject>()
            .FirstOrDefault(g => (string?)g["profile_id"] == profile);

    internal static bool Model(HostRuntime host, JsonObject policy, string provider, string? profile, string? model, string? acp)
    {
        var builtin = ProviderCapabilities.Builtin(provider);
        profile ??= builtin;
        if (profile != builtin && (string?)host.Settings["profiles"]?[profile]?["kind"] != provider) return false;
        if ((string?)policy["agents"]?["type"] == "every") return true;
        var grant = Grant(policy, profile);
        if (grant == null || provider == "acp" && (acp == null || !RemoteProtocol.Strings(grant["acp_agents"]).Contains(acp)))
            return false;
        if ((string?)grant["models"]?["type"] == "every") return true;
        if (model == null && host.Providers is IProviderCatalog)
        {
            var models = ProviderCatalog.Models(host.Providers, provider, profile, acp).OfType<JsonObject>().ToArray();
            model = (string?)(models.FirstOrDefault(m => (bool?)m["is_default"] == true) ?? models.FirstOrDefault())?["id"];
        }
        return model != null && RemoteProtocol.Strings(grant["models"]?["content"]).Contains(model);
    }

    internal static bool Allows(HostRuntime host, JsonObject policy, SessionState session)
    {
        var meta = session.Meta;
        if ((string?)meta["provider"] is not string provider) return false;
        if (!Model(host, policy, provider, (string?)meta["profile_id"], (string?)meta["model"], (string?)meta["acp_agent_id"])
            || !Permission(policy, provider, meta["option_selections"] as JsonArray)) return false;
        if (session.ActiveLaunch is not { } live) return true;
        var model = (string?)session.Status["running_model"] ?? live.Model;
        if (!Model(host, policy, live.Provider, live.ProfileId, model, live.AcpAgentId)) return false;
        var options = session.Status["provider_option_selections"] as JsonArray;
        var key = (string?)ProviderCapabilities.Permission(live.Provider)?["id"];
        if (live.Provider != provider || options?.Any(o => (string?)o?["id"] == key) != true)
            options = live.Options;
        return Permission(policy, live.Provider, options);
    }

    internal static void Fit(HostRuntime host, JsonObject policy, SessionState session)
    {
        if (Allows(host, policy, session)) return;
        var meta = session.Meta;
        var provider = (string?)meta["provider"] ?? "";
        if (!Model(host, policy, provider, (string?)meta["profile_id"], (string?)meta["model"], (string?)meta["acp_agent_id"])
            || !CanRun(policy, provider))
        {
            foreach (var choice in Choices(host, policy))
            {
                meta["provider"] = provider = choice.Provider;
                meta["profile_id"] = choice.Profile == ProviderCapabilities.Builtin(provider) ? null : choice.Profile;
                meta["model"] = choice.Model;
                meta["acp_agent_id"] = choice.Acp;
                meta["option_selections"] = new JsonArray();
                break;
            }
        }
        if (Permission(policy, provider, meta["option_selections"] as JsonArray)) return;
        if (ProviderCapabilities.Permission(provider) is not { } descriptor) return;
        var candidates = new[] { descriptor["recommended"], descriptor["default_value"] }
            .Concat(descriptor["options"]!.AsArray().OfType<JsonObject>().Select(o => o["value"]));
        var value = candidates.FirstOrDefault(item => AllowsClass(policy, Class(descriptor, item)));
        if (value == null) return;
        var id = descriptor.Required("id");
        var options = (meta["option_selections"] ??= new JsonArray()).AsArray();
        for (int i = options.Count - 1; i >= 0; i--) if ((string?)options[i]?["id"] == id) options.RemoveAt(i);
        options.Add(new JsonObject { ["id"] = id, ["value"] = value.DeepClone() });
    }

    internal static bool CanRun(JsonObject policy, string kind)
        => AllowsClass(policy, null) || ProviderCapabilities.Permission(kind)?["options"] is JsonArray choices &&
            choices.OfType<JsonObject>().Any(choice => AllowsClass(policy, (string?)choice["approval"]));

    private static IEnumerable<(string Provider, string Profile, string? Model, string? Acp)> Choices(HostRuntime host, JsonObject policy)
    {
        foreach (var provider in ProviderCapabilities.Native.Append("acp"))
        {
            if (!CanRun(policy, provider)) continue;
            var builtin = ProviderCapabilities.Builtin(provider);
            var profiles = new[] { builtin }.Concat((host.Settings["profiles"] as JsonObject ?? new JsonObject())
                .Where(kv => (string?)kv.Value?["kind"] == provider).Select(kv => kv.Key));
            foreach (var id in profiles)
            {
                var grant = Grant(policy, id);
                if ((string?)policy["agents"]?["type"] != "every" && grant == null) continue;
                var settings = id != builtin ? host.Settings["profiles"]?[id] : host.Settings["providers"]?[ProviderCapabilities.Key(provider)];
                if ((bool?)settings?["enabled"] == false) continue;
                var acp = provider == "acp" ? RemoteProtocol.Strings(grant?["acp_agents"]).FirstOrDefault() : null;
                var hidden = RemoteProtocol.Strings(settings?["hidden_models"]);
                var available = host.Providers is IProviderCatalog
                    ? ProviderCatalog.Models(host.Providers, provider, id, acp).OfType<JsonObject>()
                        .OrderByDescending(row => (bool?)row["is_default"] == true).Select(row => (string?)row["id"])
                        .Where(model => model != null && !hidden.Contains(model)).ToArray() : [];
                foreach (var model in available.DefaultIfEmpty())
                    if (Model(host, policy, provider, id, model, acp)) yield return (provider, id, model, acp);
            }
        }
    }
}
