using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial string? PluginProject { get; set; }

    [State] private partial string PluginHarness { get; set; } = "claude_code";
    [State] private partial string? PluginColumn { get; set; }
    [State] private partial string PluginSearch { get; set; } = "";
    [State] private partial bool PluginBrowsing { get; set; }

    private IEnumerable<JsonNode> PluginHarnesses() => Entries(Providers?["harnesses"])
        .Where(h => Entries(h["plugins"]?["actions"]).Any() || (bool?)h["plugins"]?["marketplaces"] == true);

    private void LoadPlugins(string kind)
    {
        if (PluginHarness != kind) PluginColumn = null;
        PluginHarness = kind;
        RefreshPluginCatalogs(kind);
    }

    private void RefreshPluginViews()
    {
        if (!Design.Compact) LoadPlugins(PluginHarness);
        else foreach (var harness in PluginHarnesses()) RefreshPluginCatalogs((string)harness["provider"]!);
    }

    private static bool PluginCatalogReady(JsonNode? catalog) =>
        (string?)catalog?["state"]?["type"] == "fresh" && !Flag(catalog, "loading") && !Entries(catalog?["pending"]).Any();

    private bool CanInstallPlugin(string[] selected, string? project)
    {
        _ = SettingsRevision;
        return selected.Length != 0 && selected.All(id => PluginCatalogReady(PluginCatalog(id, project)) &&
            !Entries(PluginCatalog(id, null)?["pending"]).Any() && !Entries(PluginCatalog(id, PluginProject)?["pending"]).Any());
    }

    private Node PluginCommandPreview(Func<string[]> accounts, Func<string> source, Func<string> scope, bool market = false) =>
        Dynamic(() =>
        {
            _ = SettingsRevision;
            string value = source().Trim(), where = scope();
            var result = Column().AlignItems(Align.Stretch).Gap(8);
            if (string.IsNullOrEmpty(value) || accounts().Length == 0 || where.Length == 0) return result;
            string kind = PluginHarness;
            var fields = market ? new JsonObject { ["source"] = value } :
                new JsonObject { ["entry_id"] = value, ["scope"] = where };
            string operation = market ? "add_provider_marketplace" : "install_provider_plugin";
            if (!market)
                result.Add(Text(PluginLabel("install_scope." + where + "_help")).Wrap().FontSize(12).Color(Design.Muted));
            foreach (string account in accounts())
            {
                var path = (string?)Settings?["profiles"]?[account]?["binary_path"] ??
                    (string?)Settings?["providers"]?[ProviderKey(kind)]?["binary_path"];
                var command = ProviderPluginCommand.Preview(kind, path?.Trim(), operation, fields);
                if (command == null) continue;
                var name = PluginAccountName(account);
                var caption = where == "user" ? PluginLabel("runs_as", name) : name + " · " + PluginProject;
                result.Add(Column(Text(command).Font(Design.Mono).FontSize(13).Wrap().Selectable()
                        .TestId("plugin-install-command-" + account),
                    Text(caption).FontSize(12).Color(Design.Muted).Wrap()).Gap(3)
                    .AlignItems(Align.Stretch).Padding(10, 8).CornerRadius(8).Background(Design.Secondary));
            }
            return result;
        });

    private void RefreshPluginCatalogs(string kind)
    {
        foreach (var profile in PluginProfiles(kind))
        {
            Command("refresh_provider_plugins", new() { ["profile_id"] = profile, ["cwd"] = null });
            if (PluginProject != null)
                Command("refresh_provider_plugins", new() { ["profile_id"] = profile, ["cwd"] = PluginProject });
        }
    }

    private IEnumerable<string> PluginProfiles(string kind)
    {
        if ((bool?)Settings?["providers"]?[ProviderKey(kind)]?["enabled"] != false)
            yield return BuiltinProfile(kind);
        foreach (var (id, profile) in Fields(Settings?["profiles"]))
            if ((string?)profile?["kind"] == kind && (bool?)profile?["enabled"] != false)
                yield return id;
    }

    private Node PluginSettings() => Design.Compact ? CompactPluginOverview() : PluginDetails();

    private Node PluginDetails() => Show(() => PluginBrowsing, PluginBrowser, InstalledPluginSettings);

    private int InstalledUserPlugins(IEnumerable<string> accounts) => accounts
        .SelectMany(id => Entries(PluginCatalog(id, null)?["entries"]))
        .Where(entry => Entries(entry["installations"]).Any(install =>
            (string?)install["scope"] == "user" && !Flag(install, "other_project")))
        .Select(entry => (string?)entry["id"]).OfType<string>().Distinct().Count();

    private Node CompactPluginOverview() => DataSettings(() =>
    {
        var links = Column().AlignItems(Align.Stretch);
        foreach (var harness in PluginHarnesses())
        {
            string kind = (string)harness["provider"]!;
            var accounts = PluginProfiles(kind).ToArray();
            if (accounts.Length == 0) continue;
            string name = ProviderTitle(kind);
            string summary = locale.PluginSummary(accounts.Length, InstalledUserPlugins(accounts));
            if (!links.Children.IsEmpty) links.Add(SettingsDivider());
            links.Add(Row(PluginOverviewText(name, summary).Grow(), Design.Icon("chevron-right", 16).Foreground(Design.Muted))
                .AlignItems(Align.Center).Padding(16, 8).MinHeight(60).Gap(8)
                .Hover(style => style.Background(Design.Hover)).Focusable().AccessibleName(name).Clickable(() =>
                {
                    PluginBrowsing = false;
                    LoadPlugins(kind);
                    SettingsNestedTitle = L("settings.plugins");
                    SettingsNested = PluginDetails;
                    settingsScroll?.ScrollTo(0, 0, animate: false);
                }));
        }
        if (links.Children.IsEmpty) links.Add(SettingFootnote(L("providers.plugins.no_providers")));
        var groups = new List<Node> { SettingsCard(links) };
        var other = new List<Node>();
        foreach (var harness in Entries(Providers?["harnesses"]))
        {
            if (harness["plugins"]?["unmanaged"] == null || (string?)harness["provider"] is not { } kind ||
                !PluginProfiles(kind).Any()) continue;
            string name = ProviderTitle(kind);
            if (other.Count > 0) other.Add(SettingsDivider());
            other.Add(PluginOverviewText(name, L("providers.plugins.unmanaged.editor_only").Replace("%{name}", name))
                .Padding(12, 10));
        }
        if (other.Count > 0) groups.Add(SettingGroup("providers.plugins.other_harnesses", other.ToArray()));
        return groups;
    }, 16);

    private static Node PluginOverviewText(string name, string detail) => Column(
        Text(name).FontSize(16).LineHeight(22).Color(Design.Ink),
        Text(detail).FontSize(14).LineHeight(20).Color(Design.Muted).Wrap()).AlignItems(Align.Stretch).Gap(2);

    private Node PluginChallenge(JsonNode challenge)
    {
        var detail = challenge["kind"]?["content"];
        string? command = (string?)detail?["command"];
        var lines = new List<Node> { Text((string?)challenge["native_text"] ?? (string?)challenge["entry_id"] ?? "").Wrap() };
        if (command != null)
        {
            lines.Add(TextField(command).ReadOnly(true).Header(L("providers.plugins.challenge.command")));
            if (detail?["sha256"] is { } hash) lines.Add(Text(hash.ToString()).Wrap());
            if (detail?["mode"] is { } mode) lines.Add(Text(mode.ToString()).Wrap());
        }
        foreach (var plugin in Entries(detail?["uninstalls"])) lines.Add(Text(plugin.ToString()).Wrap());
        void Answer(bool accept) => Command("resolve_plugin_challenge",
            new() { ["op_id"] = challenge["op_id"]?.DeepClone(), ["accept"] = accept });
        lines.Add(Row(Button(L("providers.plugins.challenge.accept"), () => Answer(true)),
            Button(L("providers.plugins.challenge.decline"), () => Answer(false))).Gap(8));
        return SettingsCard(Column(lines.ToArray()).AlignItems(Align.Stretch).Gap(8).Padding(12));
    }
}
