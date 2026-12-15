using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

internal sealed class PluginBrowseIndex
{
    private const int PageSize = 24;
    private readonly Dictionary<JsonNode, Dictionary<string, JsonNode>> catalogsById = [];
    public IReadOnlyList<JsonNode> Entries { get; }
    public IReadOnlyList<JsonNode> Matches { get; }
    public IReadOnlyList<(string Name, int Count)> Marketplaces { get; }
    public string? Filter { get; }
    public bool Loading { get; }
    internal int PageCount => (Matches.Count + PageSize - 1) / PageSize;
    internal int Page { get; }
    internal IEnumerable<JsonNode> Visible => Matches.Skip(Page * PageSize).Take(PageSize);

    public PluginBrowseIndex(IEnumerable<JsonNode?> catalogs, string? marketplace, string query, int page = 0)
    {
        var entries = new List<JsonNode>();
        var seen = new HashSet<string>(StringComparer.Ordinal);
        foreach (var catalog in catalogs)
        {
            var items = catalog?["entries"] as JsonArray;
            if (catalog == null || (bool?)catalog["loading"] == true && items is not { Count: > 0 })
                Loading = true;
            if (catalog == null || items == null) continue;
            foreach (var (id, entry) in Index(catalog))
                if (seen.Add(id)) entries.Add(entry);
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
        Page = Math.Clamp(page, 0, Math.Max(0, PageCount - 1));
    }

    internal JsonNode? Lookup(JsonNode? catalog, string id) =>
        catalog == null ? null : Index(catalog).GetValueOrDefault(id);

    private Dictionary<string, JsonNode> Index(JsonNode catalog)
    {
        if (catalogsById.TryGetValue(catalog, out var indexed)) return indexed;
        indexed = new(StringComparer.Ordinal);
        if (catalog["entries"] is JsonArray items)
            foreach (var entry in items)
                if (entry != null && (string?)entry["id"] is { } id) indexed.TryAdd(id, entry);
        catalogsById.Add(catalog, indexed);
        return indexed;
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

    internal static PagerControlNode PluginPager(PluginBrowseIndex index, Action<int> select, bool narrow)
    {
        var edge = narrow ? PagerControlButtonVisibility.Hidden : PagerControlButtonVisibility.Visible;
        return FluentUI.PagerControl(index.PageCount, () => index.Page, select,
            firstButtonVisibility: edge, lastButtonVisibility: edge, prefixText: "", suffixText: $"/ {index.PageCount}");
    }

    private Node PluginBrowser()
    {
        string harness = ProviderTitle(PluginHarness);
        var page = new Signal<int>(0);
        void SelectPage(int next)
        {
            page.Value = next;
            settingsScroll?.ScrollTo(0, 0, animate: false);
        }
        Node Back(bool stacked) => Row(Design.Icon("chevron-left", stacked ? 16 : 14),
                Text(harness).FontSize(stacked ? 16 : 14)).Height(stacked ? 32 : 28).Gap(stacked ? 8 : 4)
            .Padding(stacked ? 12 : 8, 0).AlignItems(Align.Center).AlignSelf(Align.Start).CornerRadius(6)
            .Hover(style => style.Background(Design.Hover)).Focusable().AccessibleName(harness).Clickable(() => PluginBrowsing = false);
        return Column(
            Show(() => StackedPlugins, () => Back(true), () => Back(false)),
            Text(L("providers.plugins.browse_title").Replace("%{name}", harness)).FontSize(16).FontWeight(500).Color(Design.Ink),
            CollaborationField(TextField(() => PluginSearch, value => { PluginSearch = value; page.Value = 0; }), 1, 1)
                .Placeholder(L("providers.plugins.search")).AccessibleName(L("providers.plugins.search")).AlignSelf(Align.Stretch),
            DataSettings(() =>
            {
                var accounts = PluginProfiles(PluginHarness).ToArray();
                var index = new PluginBrowseIndex(accounts.Select(id => PluginCatalog(id, null)), PluginMarketplace, PluginSearch, page.Value);
                var filters = Wrap().AlignItems(Align.Center).Padding(2).Gap(2).CornerRadius(8).Background(Design.Secondary);
                void AddFilter(string? key, string label, int count)
                {
                    var item = Row(Text(label).FontSize(13).MaxLines(1).MaxWidth(180), Text(count.ToString()).FontSize(12).Color(Design.Muted))
                        .AlignItems(Align.Center).Justify(Justify.Center).Gap(6).Padding(10, 0).Height(Design.Compact ? 40 : 28).CornerRadius(6)
                        .Focusable().AccessibleName(label).Clickable(() => { PluginMarketplace = key; SelectPage(0); });
                    if (index.Filter == key) item.Background(Design.Popover).Elevation(ComposerElevation);
                    filters.Add(item);
                }
                AddFilter(null, L("providers.plugins.all"), index.Entries.Count);
                foreach (var (name, count) in index.Marketplaces) AddFilter(name, name, count);

                var rows = new List<Node>();
                foreach (var entry in index.Visible) rows.Add(PluginBrowseRow(entry, accounts, index));
                if (rows.Count == 0)
                {
                    string key = index.Entries.Count > 0 ? "no_matches" : index.Loading ? "listing" : "no_available";
                    rows.Add(Text(L("providers.plugins." + key)).FontSize(12).LineHeight(18).Color(Design.Muted).Wrap().Padding(12));
                }
                Node Pager() => PluginPager(index, SelectPage, StackedPlugins).AlignSelf(Align.Center);
                var output = new List<Node> { filters };
                if (index.PageCount > 1) output.Add(Pager());
                output.Add(SettingsCard(Column(rows.ToArray()).AlignItems(Align.Stretch)));
                if (index.PageCount > 1) output.Add(Pager());
                var challenges = Entries(Providers?["plugins"])
                    .Where(catalog => accounts.Contains((string?)catalog["profile_id"]) &&
                        ((string?)catalog["context_cwd"] == null || (string?)catalog["context_cwd"] == PluginProject))
                    .SelectMany(catalog => Entries(catalog["challenges"])).DistinctBy(challenge => challenge["op_id"]?.ToString());
                output.InsertRange(0, challenges.Select(PluginChallenge));
                return output;
            }, 12)
        ).AlignItems(Align.Stretch).Gap(12).TestId("plugin-browser");
    }

    private Node PluginBrowseRow(JsonNode entry, string[] accounts, PluginBrowseIndex index)
    {
        string id = (string)entry["id"]!, name = (string?)entry["name"] ?? id;
        string? market = (string?)entry["source"]?["marketplace"];
        string kind = (string?)entry["source"]?["kind"] ?? "unknown";
        string source = L("providers.plugins.source." + kind);
        if (market != null) source = kind == "unknown" ? market : market + " · " + source;

        var title = Wrap(Text(name).FontSize(14).FontWeight(500).Color(Design.Ink), Text(source).FontSize(12).Color(Design.Muted)).Gap(8);
        foreach (string account in accounts)
            if (Entries(index.Lookup(PluginCatalog(account, null), id)?["installations"]).Any(i => (string?)i["scope"] == "user"))
                title.Add(Text(L("providers.plugins.installed_in").Replace("%{name}", PluginAccountName(account))).FontSize(12).Color(Design.Positive));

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
        var first = InstallScopes(id, accounts, index).FirstOrDefault();
        if (first.Key != null)
            row.Add(Button(L("providers.plugins.install_more"), async ct => await ChoosePluginInstall(id, name, first.Key, first.Value[0])));
        return row;
    }

    private Dictionary<string, List<string>> InstallScopes(string id, IEnumerable<string> accounts, PluginBrowseIndex? index = null)
    {
        var scopes = new Dictionary<string, List<string>>();
        foreach (string account in accounts)
        foreach (var project in new string?[] { null, PluginProject }.Distinct())
        {
            var catalog = PluginCatalog(account, project);
            if (!PluginCatalogReady(catalog)) continue;
            var item = index != null ? index.Lookup(catalog, id) :
                Entries(catalog?["entries"]).FirstOrDefault(entry => (string?)entry["id"] == id);
            foreach (var action in Entries(item?["actions"]))
            {
                if ((string?)action["type"] != "install" || (string?)action["scope"] is not { } scope ||
                    (scope == "user") != (project == null)) continue;
                if (!scopes.TryGetValue(account, out var offered)) scopes.Add(account, offered = []);
                if (!offered.Contains(scope)) offered.Add(scope);
            }
        }
        return scopes;
    }

    private async Task ChoosePluginInstall(string id, string name, string first, string initialScope)
    {
        var selected = new Signal<string[]>([first]);
        var scope = new Signal<string>(initialScope);
        await SettingsDialog(L("providers.plugins.install_title").Replace("%{name}", name), done => Dynamic(() =>
        {
            _ = SettingsRevision;
            var scopes = InstallScopes(id, PluginProfiles(PluginHarness));
            IEnumerable<string> AvailableScopes() => scopes.Values.SelectMany(options => options).Distinct()
                .Where(option => selected.Value.All(account => scopes.TryGetValue(account, out var choices) && choices.Contains(option)));

            var body = Column(Text(L("providers.plugins.install_accounts")).FontSize(14).FontWeight(500)).AlignItems(Align.Stretch).Gap(8);
            foreach (var account in scopes.Keys.Union(selected.Peek()))
                body.Add(CheckBox(PluginAccountName(account), () => selected.Value.Contains(account), add =>
                {
                    selected.Value = add ? selected.Value.Append(account).Distinct().ToArray() :
                        selected.Value.Where(existing => existing != account).ToArray();
                    if (!AvailableScopes().Contains(scope.Value)) scope.Value = AvailableScopes().FirstOrDefault() ?? "";
                }));
            body.Add(Text(L("providers.plugins.scope_title")).FontSize(14).FontWeight(500));
            body.Add(ComboBox(() => scope.Value, value => scope.Value = value, AvailableScopes, value => value,
                value => L("providers.plugins.install_scope." + value).Replace("%{project}", PluginProject ?? "")));
            body.Add(PluginCommandPreview(() => selected.Value, () => id, () => scope.Value));
            body.Add(Row(SubtleButton(L("settings.cancel"), () => done(false)),
                Dynamic(() => AccentButton(selected.Value.Length > 1 ?
                    L("providers.plugins.install_to_count").Replace("%{count}", selected.Value.Length.ToString()) :
                    L("providers.plugins.action.install"), () =>
                {
                    foreach (string account in selected.Value)
                        Command("install_provider_plugin", new() { ["profile_id"] = account, ["entry_id"] = id,
                            ["scope"] = scope.Value, ["cwd"] = scope.Value == "user" ? null : PluginProject });
                    done(true);
                }).Enabled(() => AvailableScopes().Contains(scope.Value) &&
                    CanInstallPlugin(selected.Value, scope.Value == "user" ? null : PluginProject)))).Justify(Justify.End).Gap(8));
            return body;
        }), wide: true);
    }
}
