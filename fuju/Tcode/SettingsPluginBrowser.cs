using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

internal sealed class PluginBrowseIndex
{
    public IReadOnlyList<JsonNode> Entries { get; }
    public IReadOnlyList<JsonNode> Matches { get; }
    public IReadOnlyList<(string Name, int Count)> Marketplaces { get; }
    public string? Filter { get; }
    public bool Loading { get; }

    public PluginBrowseIndex(IEnumerable<JsonNode?> catalogs, string? marketplace, string query)
    {
        var entries = new List<JsonNode>();
        var seen = new HashSet<string>(StringComparer.Ordinal);
        foreach (var catalog in catalogs)
        {
            var items = catalog?["entries"] as JsonArray;
            if (catalog == null || (bool?)catalog["loading"] == true && items is not { Count: > 0 })
                Loading = true;
            if (items == null) continue;
            foreach (var entry in items)
                if (entry != null && (string?)entry["id"] is { } id && seen.Add(id))
                    entries.Add(entry);
        }

        Entries = entries;
        Marketplaces = entries.Select(entry => (string?)entry["source"]?["marketplace"])
            .OfType<string>().GroupBy(name => name).Select(group => (group.Key, group.Count())).ToArray();
        Filter = Marketplaces.Any(group => group.Name == marketplace) ? marketplace : null;
        query = query.Trim();
        Matches = entries.Where(entry =>
            (Filter == null || (string?)entry["source"]?["marketplace"] == Filter) &&
            (query.Length == 0 || ((string?)entry["name"])?.Contains(query, StringComparison.OrdinalIgnoreCase) == true ||
                                  ((string?)entry["description"])?.Contains(query, StringComparison.OrdinalIgnoreCase) == true)).ToArray();
    }
}

public sealed partial class Workspace
{
    [State] private partial string? PluginMarketplace { get; set; }

    private JsonNode? PluginCatalog(string profile, string? project) =>
        Entries(Providers?["plugins"]).FirstOrDefault(catalog =>
            (string?)catalog["profile_id"] == profile && (string?)catalog["context_cwd"] == project);

    private string PluginAccountName(string id) =>
        (string?)Settings?["profiles"]?[id]?["display_name"] ?? (id == BuiltinProfile(PluginHarness) ? ProviderTitle(PluginHarness) : id);

    private Node PluginBrowser()
    {
        string harness = ProviderTitle(PluginHarness);
        Node Back(bool stacked) => Row(Design.Icon("chevron-left", stacked ? 16 : 14),
                Text(harness).FontSize(stacked ? 16 : 14)).Height(stacked ? 32 : 28).Gap(stacked ? 8 : 4)
            .Padding(stacked ? 12 : 8, 0).AlignItems(Align.Center).AlignSelf(Align.Start).CornerRadius(6)
            .Hover(style => style.Background(Design.Hover)).Focusable().AccessibleName(harness).Clickable(() => PluginBrowsing = false);
        return Column(
            Show(() => StackedPlugins, () => Back(true), () => Back(false)),
            Text(L("providers.plugins.browse_title").Replace("%{name}", harness)).FontSize(16).FontWeight(500).Color(Design.Ink),
            CollaborationField(TextField(() => PluginSearch, value => PluginSearch = value), 1, 1)
                .Placeholder(L("providers.plugins.search")).AccessibleName(L("providers.plugins.search")).AlignSelf(Align.Stretch),
            DataSettings(() =>
            {
                var accounts = PluginProfiles(PluginHarness).ToArray();
                var index = new PluginBrowseIndex(accounts.Select(id => PluginCatalog(id, null)), PluginMarketplace, PluginSearch);
                var filters = Row().AlignItems(Align.Stretch).Padding(2).Gap(2).CornerRadius(8).Background(Design.Secondary);
                void AddFilter(string? key, string label, int count)
                {
                    var item = Row(Text(label).FontSize(13), Text(count.ToString()).FontSize(12).Color(Design.Muted))
                        .AlignItems(Align.Center).Justify(Justify.Center).Gap(6).Grow().Height(26).CornerRadius(6)
                        .Focusable().AccessibleName(label).Clickable(() => PluginMarketplace = key);
                    if (index.Filter == key) item.Background(Design.Popover).Elevation(ComposerElevation);
                    filters.Add(item);
                }
                AddFilter(null, L("providers.plugins.all"), index.Entries.Count);
                foreach (var (name, count) in index.Marketplaces) AddFilter(name, name, count);

                var rows = new List<Node>();
                foreach (var entry in index.Matches) rows.Add(PluginBrowseRow(entry, accounts));
                if (rows.Count == 0)
                {
                    string key = index.Entries.Count > 0 ? "no_matches" : index.Loading ? "listing" : "no_available";
                    rows.Add(Text(L("providers.plugins." + key)).FontSize(12).LineHeight(18).Color(Design.Muted).Wrap().Padding(12));
                }
                var output = new List<Node> { filters, SettingsCard(Column(rows.ToArray()).AlignItems(Align.Stretch)) };
                var challenges = Entries(Providers?["plugins"])
                    .Where(catalog => accounts.Contains((string?)catalog["profile_id"]) &&
                        ((string?)catalog["context_cwd"] == null || (string?)catalog["context_cwd"] == PluginProject))
                    .SelectMany(catalog => Entries(catalog["challenges"])).DistinctBy(challenge => challenge["op_id"]?.ToString());
                output.AddRange(challenges.Select(PluginChallenge));
                return output;
            }, 12)
        ).AlignItems(Align.Stretch).Gap(12).TestId("plugin-browser");
    }

    private Node PluginBrowseRow(JsonNode entry, string[] accounts)
    {
        string id = (string)entry["id"]!, name = (string?)entry["name"] ?? id;
        string? market = (string?)entry["source"]?["marketplace"];
        string kind = (string?)entry["source"]?["kind"] ?? "unknown";
        string source = L("providers.plugins.source." + kind);
        if (market != null) source = kind == "unknown" ? market : market + " · " + source;

        var title = Wrap(Text(name).FontSize(14).FontWeight(500).Color(Design.Ink), Text(source).FontSize(12).Color(Design.Muted)).Gap(8);
        var scopes = new Dictionary<string, List<string>>();
        foreach (string account in accounts)
        {
            foreach (var project in new string?[] { null, PluginProject }.Distinct())
            {
                var catalog = PluginCatalog(account, project);
                var item = Entries(catalog?["entries"]).FirstOrDefault(e => (string?)e["id"] == id);
                if (item == null) continue;
                if (project == null && Entries(item["installations"]).Any(i => (string?)i["scope"] == "user"))
                    title.Add(Text(L("providers.plugins.installed_in").Replace("%{name}", PluginAccountName(account))).FontSize(12).Color(Design.Positive));
                if (Entries(catalog?["pending"]).Any()) continue;
                foreach (var action in Entries(item["actions"]))
                {
                    if ((string?)action["type"] != "install" || (string?)action["scope"] is not { } scope ||
                        (scope == "user") != (project == null)) continue;
                    if (!scopes.TryGetValue(account, out var offered)) scopes.Add(account, offered = []);
                    if (!offered.Contains(scope)) offered.Add(scope);
                }
            }
        }

        var info = Column(title).AlignItems(Align.Stretch).Gap(3).Grow();
        if ((string?)entry["description"] is { Length: > 0 } description)
            info.Add(Text(description).FontSize(13).Color(Design.Muted).Wrap());
        var parts = Fields(entry["declared"]).Where(part => part.Value is JsonArray { Count: > 0 })
            .Select(part => L("providers.plugins.declared." + part.Key) + " " + ((JsonArray)part.Value!).Count).ToList();
        if ((string?)entry["always_on"] is { } cost) parts.Add(L("providers.plugins.always_on").Replace("%{cost}", cost));
        if (parts.Count > 0) info.Add(Text(string.Join(" · ", parts)).FontSize(12).Color(Design.Muted).Wrap());
        if (kind == "command") info.Add(Text(L("providers.plugins.command_source")).FontSize(12).Color(Design.Warning).Wrap());
        var row = Row().AlignItems(Align.Start).Gap(12).Padding(12);
        if (!Design.Compact) row.Add(Design.Icon("puzzle", 16).Foreground(Design.Muted));
        row.Add(info);
        if (scopes.Count > 0) row.Add(Button(L("providers.plugins.install_more"), async ct => await ChoosePluginInstall(id, name, scopes)));
        return row;
    }

    private async Task ChoosePluginInstall(string id, string name, Dictionary<string, List<string>> scopes)
    {
        string first = scopes.Keys.First();
        var selected = new Signal<string[]>([first]);
        var scope = new Signal<string>(scopes[first][0]);
        IEnumerable<string> AvailableScopes() => scopes.Values.SelectMany(options => options).Distinct()
            .Where(option => selected.Value.All(account => scopes[account].Contains(option)));

        await SettingsDialog(L("providers.plugins.install_title").Replace("%{name}", name), done =>
        {
            var body = Column(Text(L("providers.plugins.install_accounts")).FontSize(14).FontWeight(500)).AlignItems(Align.Stretch).Gap(8);
            foreach (var account in scopes.Keys)
                body.Add(CheckBox(PluginAccountName(account), () => selected.Value.Contains(account), add =>
                {
                    selected.Value = add ? selected.Value.Append(account).Distinct().ToArray() :
                        selected.Value.Where(existing => existing != account).ToArray();
                    if (!AvailableScopes().Contains(scope.Value)) scope.Value = AvailableScopes().FirstOrDefault() ?? "";
                }));
            body.Add(Text(L("providers.plugins.scope_title")).FontSize(14).FontWeight(500));
            body.Add(ComboBox(() => scope.Value, value => scope.Value = value, AvailableScopes, value => value,
                value => L("providers.plugins.scope." + value)));
            body.Add(Row(SubtleButton(L("settings.cancel"), () => done(false)),
                AccentButton(L("providers.plugins.action.install"), () =>
                {
                    foreach (string account in selected.Value)
                        Command("install_provider_plugin", new() { ["profile_id"] = account, ["entry_id"] = id,
                            ["scope"] = scope.Value, ["cwd"] = scope.Value == "user" ? null : PluginProject });
                    done(true);
                }).Enabled(() => selected.Value.Length > 0 && AvailableScopes().Contains(scope.Value))).Justify(Justify.End).Gap(8));
            return body;
        });
    }
}
