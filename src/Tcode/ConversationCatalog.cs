using System.Text.Json.Nodes;

namespace Tcode;

public sealed partial class Workspace
{
    internal sealed record ConversationModel(string Provider, string? Profile, string? Acp, string? Collaboration,
        string? Model, string Label, string Source, bool Favorite)
    {
        internal bool Matches(JsonNode status, string? model)
        {
            if (Collaboration != null || status["collaboration_id"] != null)
                return Collaboration == (string?)status["collaboration_id"];
            string? profile = (string?)status["requested_profile_id"];
            return Field(status, "provider") == Provider && (model == Model || Model == null) &&
                Profile == (profile == BuiltinProfile(Provider) ? null : profile) && Acp == (string?)status["acp_agent_id"];
        }

        internal (string Type, JsonObject Args) Selection(string session)
        {
            var args = SessionFields(session);
            if (Collaboration != null)
            {
                args["collaboration_id"] = Collaboration;
                return ("set_active_collaboration", args);
            }
            args["model"] = Model;
            if (Acp != null)
            {
                args["id"] = Acp;
                return ("set_active_acp_agent", args);
            }
            args["provider"] = Provider;
            args["profile_id"] = Profile;
            return ("set_active_model", args);
        }
    }

    private sealed record ModelSource(string Key, string Label, string Glyph, uint Color,
        ConversationModel[] Models, string? Provider = null, string? Agent = null, string? Profile = null);

    private static string ModelGroup(string provider, string? profile, string? acp) =>
        acp != null ? "acp/" + acp : profile != null && profile != BuiltinProfile(provider) ? "profile/" + profile : provider;

    private void RefreshModels(string provider, string? profile, string? acp = null)
    {
        if (acp != null) Command("refresh_acp_catalog", new() { ["id"] = acp });
        else
        {
            var request = new JsonObject { ["provider"] = provider };
            if (profile != null && profile != BuiltinProfile(provider)) request["profile_id"] = profile;
            Command("refresh_models", request);
        }
    }

    private string? CatalogMessage(string provider, string? profile, string? acp = null)
    {
        var slot = acp != null ? "acp:" + acp : profile == BuiltinProfile(provider) ? null : profile;
        var status = slot != null ? Providers?["catalog_status"]?[slot] : null;
        if (slot == null ? Flag(Providers?["models_loading"], provider) : Flag(status, "loading"))
            return L("composer.loading_models");
        string error = slot == null ? Field(Providers?["model_errors"], provider) : Field(status, "error");
        return error.Length == 0 ? null : L("composer.models_unlisted").Replace("%{error}", error);
    }

    internal static ConversationModel[] ResolveCatalog(string provider, string? profile, string? acp, string source,
        JsonNode? catalog, JsonNode? config, JsonNode? favorites)
    {
        if ((bool?)config?["enabled"] == false) return [];
        if (profile == BuiltinProfile(provider)) profile = null;
        bool IsFavorite(JsonNode f)
        {
            if (f is not JsonObject) return true;
            var owner = (string?)f["profile_id"];
            if (owner == BuiltinProfile(provider)) owner = null;
            return Field(f, "provider") == provider && owner == profile && (string?)f["acp_agent_id"] == acp;
        }
        var stars = Elements(favorites).Where(IsFavorite)
            .Select(f => f is JsonObject ? Field(f, "model") : f.ToString()).ToHashSet(StringComparer.Ordinal);
        var seen = Elements(config?["hidden_models"]).Select(m => m.ToString()).ToHashSet(StringComparer.Ordinal);
        var rows = Elements(catalog).Select(m => (Id: Field(m, "id"), Name: Field(m, "display_name")))
            .Concat(Elements(config?["custom_models"]).Select(m => (Id: m.ToString(), Name: m.ToString())))
            .Where(m => m.Id.Length > 0 && seen.Add(m.Id))
            .Select(m => new ConversationModel(provider, profile, acp, null, m.Id, m.Name.Length == 0 ? m.Id : m.Name, source, stars.Contains(m.Id)))
            .OrderByDescending(m => m.Favorite).ToArray();
        return acp != null && rows.Length == 0 ? [new(provider, null, acp, null, null, source, source, false)] : rows;
    }

    private (string Glyph, uint Tint) ModelBrand(string provider, string? profile, string? acp)
    {
        bool builtin = acp == null && (profile == null || profile == BuiltinProfile(provider));
        var config = acp != null ? Settings?["acp_agents"]?[acp] : builtin
            ? Settings?["providers"]?[ProviderKey(provider)] : Settings?["profiles"]?[profile!];
        var key = acp != null ? "acp:" + acp : profile ?? BuiltinProfile(provider);
        return (HarnessMark(provider), AccountColor(provider, key, config, builtin));
    }

    private JsonNode? ModelCatalog(string provider, string? profile = null, string? acp = null)
    {
        if (!string.IsNullOrEmpty(acp)) return Providers?["acp_models"]?[acp];
        var shared = Providers?["model_catalogs"]?[provider];
        var builtin = BuiltinProfile(provider);
        if (string.IsNullOrEmpty(profile) || profile == builtin) return shared;
        var account = Settings?["profiles"]?[profile];
        if (Field(account, "kind") != provider) return shared;
        if (Providers?["profile_model_catalogs"]?[profile] is JsonArray models) return models;
        var endpoint = HarnessDescriptor(provider, builtin)?["endpoint"];
        return SupportsUsage(provider, endpoint, Settings?["providers"]?[ProviderKey(provider)], account) ? shared : null;
    }

    private IEnumerable<ModelSource> ModelSources()
    {
        bool limited = Field(Scope, "type") == "space";
        ModelSource Source(string provider, string? profile, string? acp, string label, JsonNode? catalog, JsonNode? config)
        {
            var (glyph, tint) = ModelBrand(provider, profile, acp);
            return new(ModelGroup(provider, profile, acp), label, glyph, tint,
                ResolveCatalog(provider, profile, acp, label, catalog, config, limited ? null : Settings?["favorite_models"]),
                provider, acp, profile);
        }
        if (limited)
        {
            foreach (var choice in Elements(Scope?["content"]?["providers"]))
            {
                string provider = Field(choice, "provider");
                string? acp = (string?)choice["acp_agent_id"];
                if (provider == "acp" && string.IsNullOrEmpty(acp)) continue;
                yield return Source(provider, (string?)choice["profile_id"], acp, Field(choice, "name"), choice["models"], null);
            }
            yield break;
        }
        foreach (var harness in Elements(Providers?["harnesses"]))
        {
            string provider = Field(harness, "provider");
            if (provider is "" or "acp") continue;
            var config = Settings?["providers"]?[ProviderKey(provider)];
            var catalog = ModelCatalog(provider);
            string builtin = BuiltinProfile(provider);
            if ((bool?)config?["enabled"] != false)
                yield return Source(provider, null, null, HarnessDisplayName(provider, builtin, config,
                    Providers?["provider_snapshots"]?[builtin]), catalog, config);
            foreach (var (id, profile) in Fields(Settings?["profiles"]))
            {
                if (Field(profile, "kind") != provider || (bool?)profile?["enabled"] == false || id == builtin) continue;
                string name = HarnessDisplayName(provider, id, profile, Providers?["provider_snapshots"]?[id]);
                yield return Source(provider, id, null, name, ModelCatalog(provider, id), profile);
            }
        }
        foreach (var (id, acp) in Fields(Settings?["acp_agents"]))
        {
            if ((bool?)acp?["enabled"] == false || ProviderNames.NativeDuplicate(id)) continue;
            yield return Source("acp", null, id, OptionalValue(Field(acp, "name")) ?? id, Providers?["acp_models"]?[id], null);
        }
    }

    private IEnumerable<ConversationModel> ConversationModels() => ModelSources().SelectMany(source => source.Models);

    private ModelSource[] PickerSources()
    {
        var sources = ModelSources().ToList();
        if (Field(Scope, "type") == "space") return [..sources];
        var teams = Elements(Settings?["collaborations"]).Select(team =>
        {
            var lead = team["lead"];
            string provider = Field(lead, "provider"), id = Field(lead, "model");
            var profile = (string?)lead?["profile_id"];
            int count = Elements(team["members"]).Count();
            string name = sources.FirstOrDefault(s => s.Key == ModelGroup(provider, profile, null))?
                .Models.FirstOrDefault(m => m.Model == id)?.Label ?? id;
            var detail = L(count switch { 0 => "collaborations.summary_none", 1 => "collaborations.summary_one", _ => "collaborations.summary_many" })
                .Replace("%{lead}", name).Replace("%{count}", count.ToString());
            return new ConversationModel(provider, profile, null, Field(team, "id"), id, OptionalValue(Field(team, "name")) ??
                L("collaborations.unnamed"), detail, Flag(team, "favorite"));
        }).ToArray();
        sources.Insert(0, new("collaboration", L("collaborations.rail"), "users", 0, teams));
        var favorites = sources.SelectMany(s => s.Models).Where(m => m.Favorite).ToArray();
        sources.Insert(0, new("favorites", L("composer.favorites"), "star", 0, favorites));
        return [..sources];
    }
}
