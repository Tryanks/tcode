using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed record ConversationModel(string Provider, string? Profile, string? Acp, string? Collaboration,
        string? Model, string Label, string Source, bool Favorite);

    private IEnumerable<ConversationModel> ConversationModels()
    {
        var favorites = Elements(Settings?["favorite_models"]).ToArray();
        IEnumerable<ConversationModel> Models(string provider, string? profile, string? acp, string label, JsonNode? catalog, JsonNode? config)
        {
            if (config?["enabled"]?.GetValue<bool>() == false) yield break;
            yield return new(provider, profile, acp, null, null, L("composer.default_model"), label, false);
            var excluded = Elements(config?["hidden_models"]).Select(m => m.ToString()).ToHashSet();
            var choices = Elements(catalog).Select(m => (Id: Field(m, "id"), Name: Field(m, "display_name")))
                .Concat(Elements(config?["custom_models"]).Select(m => (Id: m.ToString(), Name: m.ToString())));
            foreach (var (id, name) in choices)
            {
                if (id.Length == 0 || !excluded.Add(id)) continue;
                bool favorite = favorites.Any(f => f is JsonObject
                    ? Field(f, "model") == id && Field(f, "provider") == provider &&
                      Field(f, "profile_id") == (profile ?? "") && Field(f, "acp_agent_id") == (acp ?? "")
                    : f.ToString() == id);
                yield return new(provider, profile, acp, null, id, name.Length == 0 ? id : name, label, favorite);
            }
        }

        if (Field(Scope, "type") == "space")
        {
            foreach (var choice in Elements(Scope?["content"]?["providers"]))
                foreach (var model in Models(Field(choice, "provider"), (string?)choice["profile_id"], null,
                    Field(choice, "name"), choice["models"], null))
                    yield return model;
            yield break;
        }
        foreach (var harness in Elements(Providers?["harnesses"]))
        {
            string provider = Field(harness, "provider");
            if (provider == "acp") continue;
            var config = Settings?["providers"]?[ProviderKey(provider)];
            if (config?["enabled"]?.GetValue<bool>() == false) continue;
            var catalog = Providers?["model_catalogs"]?[provider];
            foreach (var model in Models(provider, null, null, ProviderTitle(provider), catalog, config)) yield return model;
            foreach (var (id, profile) in Fields(Settings?["profiles"]).Where(p => Field(p.Value, "kind") == provider))
            {
                string name = Field(profile, "display_name");
                foreach (var model in Models(provider, id, null, name.Length == 0 ? id : name, catalog, profile)) yield return model;
            }
        }
        foreach (var (id, acp) in Fields(Settings?["acp_agents"]))
            foreach (var model in Models("acp", null, id, Field(acp, "name"), Providers?["acp_models"]?[id], acp))
                yield return model;
        foreach (var team in Elements(Settings?["collaborations"]))
            yield return new(Field(team["lead"], "provider"), null, null, Field(team, "id"),
                Field(team["lead"], "model"), Field(team, "name"), L("collaborations.title"), Flag(team, "favorite"));
    }

    private async Task ChooseConversationModel(string initialSearch = "")
    {
        if (SessionStatus is null || ViewOnly) return;
        string session = SessionId;
        var filter = new Signal<string>(initialSearch);
        var chosen = new Signal<ConversationModel?>(null);
        var result = await Dialog.Show(new ContentDialog
        {
            Title = L("mobile.model"),
            Content = () => Column(
                TextField(() => filter.Value, value => filter.Value = value).Placeholder(L("composer.search_models"))
                    .AccessibleName(L("composer.search_models")),
                List(() =>
                {
                    _ = ConversationControlsRevision;
                    var search = filter.Value.Trim();
                    return ConversationModels().Where(m => m.Label.Contains(search, StringComparison.OrdinalIgnoreCase) ||
                        m.Source.Contains(search, StringComparison.OrdinalIgnoreCase)).OrderByDescending(m => m.Favorite);
                }, m => (m.Provider, m.Profile, m.Acp, m.Collaboration, m.Model), m =>
                {
                    var line = Row(ToggleButton(m.Source + " · " + m.Label, () => chosen.Value == m, selected => chosen.Value = selected ? m : null).Grow());
                    if (m.Model is not null && m.Collaboration is null && Field(Scope, "type") != "space")
                        line.Add(Button(m.Favorite ? "★" : "☆", () => Command("toggle_favorite_model", new()
                        { ["provider"] = m.Provider, ["profile_id"] = m.Profile, ["acp_agent_id"] = m.Acp, ["model"] = m.Model }))
                            .AccessibleName(L(m.Favorite ? "composer.remove_favorite" : "composer.add_favorite")));
                    return line;
                }).Height(300),
                Button(L("providers.refresh"), () =>
                {
                    if (Field(Scope, "type") == "space") return;
                    foreach (var kind in Elements(Providers?["harnesses"]).Select(h => Field(h, "provider")).Distinct().Where(k => k != "acp"))
                        Command("refresh_models", new() { ["provider"] = kind });
                    foreach (var (acp, _) in Fields(Settings?["acp_agents"])) Command("refresh_acp_catalog", new() { ["id"] = acp });
                }).Visible(Field(Scope, "type") != "space")
            ).Gap(6).AlignItems(Align.Stretch),
            PrimaryButtonText = L("composer.context_window_apply"),
            CloseButtonText = L("composer.cancel")
        });
        if (result != ContentDialogResult.Primary || chosen.Value is not { } selected || session != SessionId || ViewOnly) return;
        if (selected.Collaboration is not null)
            Command("set_active_collaboration", new() { ["session_id"] = session, ["collaboration_id"] = selected.Collaboration });
        else if (selected.Acp is not null)
            Command("set_active_acp_agent", new() { ["session_id"] = session, ["id"] = selected.Acp, ["model"] = selected.Model });
        else
            Command("set_active_model", new() { ["session_id"] = session, ["provider"] = selected.Provider, ["profile_id"] = selected.Profile, ["model"] = selected.Model });
    }
}
