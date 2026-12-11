using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial string? PluginProject { get; set; }

    [State] private partial string PluginHarness { get; set; } = "claude_code";
    [State] private partial string PluginSearch { get; set; } = "";
    [State] private partial bool PluginBrowsing { get; set; }

    private IEnumerable<JsonNode> PluginHarnesses() => Entries(Providers?["harnesses"])
        .Where(h => Entries(h["plugins"]?["actions"]).Any() || (bool?)h["plugins"]?["marketplaces"] == true);

    private void LoadPlugins(string kind)
    {
        PluginHarness = kind;
        RefreshPluginCatalogs(kind);
    }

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
            string summary = L("providers.plugins.harness_summary")
                .Replace("%{accounts}", accounts.Length.ToString()).Replace("%{plugins}", InstalledUserPlugins(accounts).ToString());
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

    private Node InstalledPluginSettings() => Column(
        DataSettings(() =>
        {
            if (Design.Compact)
                return [Row(Design.Icon("chevron-left", 16), Text(L("settings.plugins")).FontSize(16))
                    .Height(44).AlignItems(Align.Center).AlignSelf(Align.Start).Gap(4).Padding(8, 0)
                    .Focusable().AccessibleName(L("settings.plugins")).Clickable(() =>
                    {
                        SettingsNested = null;
                        settingsScroll?.ScrollTo(0, 0, animate: false);
                    })];
            var items = PluginHarnesses().ToArray();
            if (items.Length == 0) return [SettingFootnote(L("providers.plugins.no_providers"))];
            return [Wrap(items.Select(h =>
            {
                string kind = (string)h["provider"]!;
                var ids = PluginProfiles(kind).ToHashSet();
                int count = Entries(Providers?["plugins"]).Where(c => ids.Contains((string?)c["profile_id"] ?? "") && (string?)c["context_cwd"] == PluginProject)
                    .Sum(c => Entries(c["entries"]).Count(item => Entries(item["installations"]).Any()));
                return Row(Text(ProviderTitle(kind)).FontSize(14), Text(count.ToString()).FontSize(12).Color(Design.Muted))
                    .Padding(8, 6).Gap(5).CornerRadius(8).Background(() => window.Theme.Get(kind == PluginHarness ? Design.Active : Design.Secondary))
                    .Clickable(() => { PluginBrowsing = false; LoadPlugins(kind); }).AccessibleName(ProviderTitle(kind));
            }).ToArray()).Gap(4)];
        }),
        Row(SettingFootnote(L("providers.plugins.where_kept")).Grow(),
            Button(L("providers.plugins.browse"), () => { PluginSearch = ""; PluginMarketplace = null; PluginBrowsing = true; LoadPlugins(PluginHarness); }).FontSize(12))
            .AlignItems(Align.Center).Gap(8),
        ComboBox(() => PluginProject ?? "", p => { PluginProject = OptionalValue(p); LoadPlugins(PluginHarness); },
            () => new[] { "" }.Concat(Projects.Select(p => p["root"]!.ToString())),
            p => p, path => path.Length == 0 ? L("providers.plugins.scope.user") : path)
            .AccessibleName(L("providers.plugins.pick_project")).AlignSelf(Align.Start),
        DataSettings(() =>
        {
            var rows = new List<Node>();
            foreach (var h in PluginHarnesses())
            {
                if ((string?)h["provider"] != PluginHarness) continue;
                string kind = h["provider"]!.ToString();
                foreach (string id in PluginProfiles(kind))
                {
                    JsonNode? catalog = Entries(Providers?["plugins"]).FirstOrDefault(c => (string?)c["profile_id"] == id
                        && (string?)c["context_cwd"] == PluginProject);
                    string title = (string?)Settings?["profiles"]?[id]?["display_name"] ?? (id == BuiltinProfile(kind) ? ProviderTitle(kind) : id);
                    JsonObject Context() => new() { ["profile_id"] = id, ["cwd"] = PluginProject };
                    rows.Add(Row(Design.Icon(HarnessMark(kind)), Text(title).FontSize(16).FontWeight(500).Grow(),
                        Design.IconButton("rotate-ccw", L("providers.plugins.refresh").Replace("%{name}", title),
                            () => Command("refresh_provider_plugins", Context()))).Gap(8).AlignItems(Align.Center).Padding(12));
                    rows.Add(SettingsCaption(L("providers.plugins.user_scope")));
                    if (!Entries(catalog?["entries"]).Any(e => Entries(e["installations"]).Any()))
                        rows.Add(SettingsCard(SettingFootnote(L("providers.plugins.no_installed").Replace("%{name}", title)).Padding(12)));
                    if (catalog?["state"]?["type"]?.ToString() == "error")
                        rows.Add(SettingFootnote(L("providers.plugins.list_failed").Replace("%{name}", title)));

                    if (catalog == null) continue;
                    if ((bool?)catalog["loading"] == true)
                        rows.Add(Button(L("providers.plugins.stop_listing").Replace("%{name}", title),
                            () => Command("stop_plugin_listing", new() { ["profile_id"] = id })));
                    foreach (var error in Entries(catalog["errors"])) rows.Add(Text(error.ToString()).Wrap());
                    rows.AddRange(Entries(catalog["challenges"]).Select(PluginChallenge));
                    foreach (var a in Entries(catalog["marketplace_actions"]))
                    {
                        if ((string?)a["type"] == "add")
                            rows.Add(Button(L("providers.plugins.add_marketplace"), async ct =>
                                await EditValue(L("providers.plugins.marketplace_source"), "", source =>
                                {
                                    var payload = Context();
                                    payload["source"] = source.Trim();
                                    Command("add_provider_marketplace", payload);
                                })));
                        if ((string?)a["type"] == "remove" && a["marketplace"]?.ToString() is { } sourceName)
                            rows.Add(Button(L("providers.plugins.challenge.destructive_title").Replace("%{name}", sourceName),
                                async ct => await ConfirmSetting(sourceName, string.Join("\n", Entries(a["uninstalls"]).Select(n => n.ToString())),
                                    "providers.plugins.challenge.remove", () =>
                                    {
                                        var payload = Context();
                                        payload["name"] = sourceName;
                                        Command("remove_provider_marketplace", payload);
                                    })));
                    }
                    foreach (var entry in Entries(catalog["entries"]))
                    {
                        string entryId = entry["id"]!.ToString();
                        if (!Entries(entry["installations"]).Any()) continue;
                        var actions = new List<Node>();
                        foreach (var action in Entries(entry["actions"]))
                        {
                            string? op = (string?)action["type"];
                            string? scope = (string?)action["scope"];
                            if (scope == null || op is not ("install" or "uninstall" or "enable" or "disable" or "update")) continue;
                            var label = op switch
                            {
                                "enable" => "providers.harness.enable", "disable" => "providers.status.disabled",
                                "uninstall" => "providers.acp.remove", _ => "providers.plugins.action." + op
                            };
                            actions.Add(Button(L(label) + " · " + L("providers.plugins.scope." + scope), () =>
                            {
                                var payload = Context();
                                payload["entry_id"] = entryId;
                                payload["scope"] = scope;
                                if (op is "enable" or "disable") payload["enabled"] = op == "enable";
                                Command(op is "enable" or "disable" ? "set_provider_plugin_enabled" : op + "_provider_plugin", payload);
                            }));
                        }
                        rows.Add(Column(Text((string?)entry["name"] ?? entryId).Wrap(),
                            Text((string?)entry["description"] ?? "").Wrap(), Wrap(actions.ToArray()).Gap(4)).Gap(4));
                    }
                }
            }
            if (rows.Count == 0) rows.Add(Text(L("providers.plugins.no_providers")));
            return rows;
        }),
        DataSettings(() => Entries(Providers?["harnesses"]).Where(h => !Design.Compact && h["plugins"]?["unmanaged"] != null)
            .Select(h => SettingGroup("providers.plugins.other_harnesses",
                SettingFootnote(L("providers.plugins.unmanaged.editor_only").Replace("%{name}", ProviderTitle((string)h["provider"]!))).Padding(12))))
        ).AlignItems(Align.Stretch).Gap(12);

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
        foreach (var plugin in Entries(detail?["uninstalls"])) lines.Add(Text(plugin.ToString()));
        void Answer(bool accept) => Command("resolve_plugin_challenge",
            new() { ["op_id"] = challenge["op_id"]?.DeepClone(), ["accept"] = accept });
        lines.Add(Row(Button(L("providers.plugins.challenge.accept"), () => Answer(true)),
            Button(L("providers.plugins.challenge.decline"), () => Answer(false))).Gap(8));
        return Column(lines.ToArray()).Gap(6);
    }
}
