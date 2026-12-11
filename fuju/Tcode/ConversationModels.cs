using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using Fuju.Accessibility;
using Fuju.Theming;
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

    private Node? modelPickerAnchor;
    // Provider/status events rebuild their composer chip while an open menu still owns images and focus.
    private Fuju.Scope? conversationScope;

    private static (string Asset, uint Color) ModelBrand(string provider) => provider switch
    {
        "claude_code" => ("claude", 0xD97757), "codex" => ("openai", 0x8B5CF6), "opencode" => ("opencode", 0x22A06B),
        "pi" => ("pi", 0x4D9ABF), "grok" => ("grok", 0x71717A), "cursor" => ("cursor", 0x9CA3AF),
        "antigravity" => ("antigravity", 0x4285F4), "favorites" => ("star", 0x64748B),
        "collaboration" => ("users", 0x64748B), _ => ("box", 0x71717A)
    };

    private Task ChooseConversationModel(string initialSearch = "")
    {
        if (SessionStatus is null || ViewOnly || WindowHost is not { } host || conversationScope is not { IsDisposed: false }) return Task.CompletedTask;
        var lifetime = new Fuju.Scope(conversationScope, this);
        return lifetime.Run(() => BuildConversationModelPicker(host, lifetime, initialSearch));
    }

    private Task BuildConversationModelPicker(WindowHost host, Fuju.Scope lifetime, string initialSearch)
    {
        string session = SessionId;
        bool limited = Field(Scope, "type") == "space";
        var filter = new Signal<string>(initialSearch);
        var selectedGroup = new Signal<string>(Field(SessionStatus, "provider"));
        var selectedAcp = Field(SessionStatus, "acp_agent_id");
        if (selectedAcp.Length > 0) selectedGroup.Value = "acp/" + selectedAcp;
        string Group(ConversationModel model) => model.Collaboration != null ? "collaboration" :
            model.Acp != null ? "acp/" + model.Acp : model.Provider;
        Node? layer = null;
        var completion = new TaskCompletionSource();
        CancellationTokenRegistration cancelled = default;
        void Close()
        {
            if (completion.Task.IsCompleted || layer == null) return;
            host.RemoveOverlay(layer);
            cancelled.Dispose();
            lifetime.Dispose();
            completion.TrySetResult();
        }
        void RefreshGroup(string group)
        {
            if (limited || group is "" or "favorites" or "collaboration") return;
            if (group.StartsWith("acp/")) Command("refresh_acp_catalog", new() { ["id"] = group[4..] });
            else Command("refresh_models", new() { ["provider"] = group });
        }
        void Choose(ConversationModel model)
        {
            Close();
            if (session != SessionId || ViewOnly) return;
            if (model.Collaboration is not null)
                Command("set_active_collaboration", new() { ["session_id"] = session, ["collaboration_id"] = model.Collaboration });
            else if (model.Acp is not null)
                Command("set_active_acp_agent", new() { ["session_id"] = session, ["id"] = model.Acp, ["model"] = model.Model });
            else Command("set_active_model", new() { ["session_id"] = session, ["provider"] = model.Provider, ["profile_id"] = model.Profile, ["model"] = model.Model });
        }
        Node Rail()
        {
            _ = ConversationControlsRevision;
            var rail = Column().Gap(2).Padding(4, 6, 4, 6).Width(44).AlignItems(Align.Center);
            var groups = new[] { ("favorites", L("composer.favorites")), ("collaboration", L("collaborations.title")) }
                .Concat(ConversationModels().Where(m => m.Collaboration == null).Select(m => (Group(m), m.Source))).DistinctBy(p => p.Item1);
            foreach (var (group, label) in groups)
            {
                var (asset, color) = ModelBrand(group);
                var glyph = Design.Icon(asset, 16).TestId("model-source-" + group);
                if (group is "favorites" or "collaboration") glyph.Foreground(Design.Muted); else glyph.Foreground(Fuju.Color.Hex(color));
                var item = Row(glyph)
                    .AlignItems(Align.Center).Justify(Justify.Center).Width(30).Height(30).CornerRadius(8)
                    .Hover(s => s.Background(Design.Hover)).AccessibleName(label).ToolTip(label).Role(SemanticRole.Button)
                    .Clickable(() => { selectedGroup.Value = group; RefreshGroup(group); });
                if (selectedGroup.Value == group) item.Background(Design.Active);
                rail.Add(item);
            }
            return ScrollView(rail).Width(46);
        }
        Node Choices()
        {
            _ = ConversationControlsRevision;
            string group = selectedGroup.Value, search = filter.Value.Trim();
            var all = ConversationModels().Where(m => group == "favorites" ? m.Favorite : Group(m) == group).ToArray();
            string error = Field(Providers?["model_errors"], group);
            var rows = Column().Gap(2).Padding(8, 8, 8, 8).AlignItems(Align.Stretch);
            if ((bool?)Providers?["models_loading"]?[group] == true && !all.Any(m => m.Model != null))
                return Text(L("composer.loading_models")).FontSize(12).Color(Design.Muted).Padding(12).Wrap();
            if (error.Length > 0 && !all.Any(m => m.Model != null))
                return Text(L("composer.models_unlisted").Replace("%{error}", error)).FontSize(12).Color(Design.Muted).Padding(12).Wrap()
                    .ContextMenu(MenuFlyoutItem(L("providers.refresh"), () => RefreshGroup(group)));
            var found = all.Where(m => m.Label.Contains(search, StringComparison.OrdinalIgnoreCase) || m.Source.Contains(search, StringComparison.OrdinalIgnoreCase))
                .OrderByDescending(m => m.Favorite).ToArray();
            if (found.Length == 0) return Text(L(group == "collaboration" ? "collaborations.empty" : "composer.no_models"))
                .FontSize(12).Color(Design.Muted).Padding(12).Wrap();
            foreach (var model in found)
            {
                var line = Row(ChatAction("", model.Profile is null ? model.Label : model.Source + " · " + model.Label, () => Choose(model)).Grow()).AlignItems(Align.Center);
                if (model.Model != null && model.Collaboration == null && !limited)
                    line.Add(Design.IconButton("star", L(model.Favorite ? "composer.remove_favorite" : "composer.add_favorite"),
                        () => Command("toggle_favorite_model", new() { ["provider"] = model.Provider, ["profile_id"] = model.Profile,
                            ["acp_agent_id"] = model.Acp, ["model"] = model.Model }), 12, 24).Foreground(model.Favorite ? Design.Blue : Design.Muted));
                rows.Add(line);
            }
            return ScrollView(rows);
        }
        var input = TextField(() => filter.Value, value => filter.Value = value).Placeholder(L("composer.search_models"))
            .AccessibleName(L("composer.search_models")).FontSize(14).Padding(12, 4, 12, 4).Height(43)
            .Background(Fuju.Color.Transparent).Border(0, Fuju.Color.Transparent)
            .Focused(s => s.Background(Fuju.Color.Transparent).Border(0, Fuju.Color.Transparent));
        var card = Row(Dynamic(Rail), Stack().Width(1).Background(Design.Border),
                 Column(input, Stack().Height(1).Background(Design.Border), Dynamic(Choices).Grow()).AlignItems(Align.Stretch).MinWidth(0).Grow())
            .AlignItems(Align.Stretch).Background(Design.Popover).CornerRadius(14).Border(1, Design.Border)
            .Elevation(ThemeElevation.Popup).Clip().Role(SemanticRole.Dialog).AccessibleName(L("mobile.model"));
        float width = Math.Max(1, Math.Min(370, window.Size.Width - 16)), height = Math.Max(1, Math.Min(370, window.Size.Height - 16));
        var bounds = modelPickerAnchor?.BoundsInWindow ?? CurrentMessageDraft().Editor?.BoundsInWindow ?? default;
        float left = Math.Clamp(bounds.X, 8, Math.Max(8, window.Size.Width - width - 8));
        float top = Math.Clamp(bounds.Y - height - 4, 8, Math.Max(8, window.Size.Height - height - 8));
        var dismiss = Stack().Background(Fuju.Color.Transparent).OnPointerPressed(e => { e.Handled = true; Close(); });
        layer = Stack(dismiss, Column(card.Width(width).Height(height)).Padding(left, top, 0, 0)).AlignItems(Align.Stretch)
            .FocusScope(contain: true).Font(Design.Sans).OnKeyDown(e => { if (e.Key == Key.Escape) { e.Handled = true; Close(); } });
        cancelled = Unmounted.Register(() => host.AppWindow.Post(Close));
        host.ShowOverlay(layer, modal: true);
        input.Focus();
        RefreshGroup(selectedGroup.Value);
        return completion.Task;
    }
}
