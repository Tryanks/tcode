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
        foreach (var id in new[]{BuiltinProfile(kind)}.Concat(Fields(Settings?["profiles"])
            .Where(p => (string?)p.Value?["kind"] == kind).Select(p => p.Key)))
            Command("refresh_provider_plugins", new() { ["profile_id"] = id, ["cwd"] = PluginProject });
    }

    private Node PluginSettings() => Column(
        DataSettings(() =>
        {
            var items = PluginHarnesses().ToArray();
            if (items.Length == 0) return [SettingFootnote(L("providers.plugins.no_providers"))];
            return [Wrap(items.Select(h =>
            {
                string kind = (string)h["provider"]!;
                var ids = new[] { BuiltinProfile(kind) }.Concat(Fields(Settings?["profiles"])
                    .Where(p => (string?)p.Value?["kind"] == kind).Select(p => p.Key)).ToHashSet();
                int count = Entries(Providers?["plugins"]).Where(c => ids.Contains((string?)c["profile_id"] ?? "") && (string?)c["context_cwd"] == PluginProject)
                    .Sum(c => Entries(c["entries"]).Count(item => Entries(item["installations"]).Any()));
                return Row(Text(ProviderTitle(kind)).FontSize(14), Text(count.ToString()).FontSize(12).Color(Design.Muted))
                    .Padding(8, 6).Gap(5).CornerRadius(8).Background(() => window.Theme.Get(kind == PluginHarness ? Design.Active : Design.Secondary))
                    .Clickable(() => { PluginBrowsing = false; LoadPlugins(kind); }).AccessibleName(ProviderTitle(kind));
            }).ToArray()).Gap(4)];
        }),
        Row(SettingFootnote(L("providers.plugins.where_kept")).Grow(),
            Button(L("providers.plugins.browse"), () => { PluginBrowsing = !PluginBrowsing; PluginSearch = ""; LoadPlugins(PluginHarness); }).FontSize(12))
            .AlignItems(Align.Center).Gap(8),
        Show(() => PluginBrowsing, () => Row(Design.IconButton("arrow-left", L("settings.back"), () => PluginBrowsing = false),
            TextField(() => PluginSearch, s => PluginSearch = s).Placeholder(L("providers.plugins.search")).Grow()).AlignItems(Align.Center)),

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
                IEnumerable<string> profiles = new[] { BuiltinProfile(kind) }.Concat(
                    Fields(Settings?["profiles"]).Where(p => (string?)p.Value?["kind"] == kind).Select(p => p.Key));
                foreach (string id in profiles)
                {
                    JsonNode? catalog = Entries(Providers?["plugins"]).FirstOrDefault(c => (string?)c["profile_id"] == id
                        && (string?)c["context_cwd"] == PluginProject);
                    string title = (string?)Settings?["profiles"]?[id]?["display_name"] ?? (id == BuiltinProfile(kind) ? ProviderTitle(kind) : id);
                    JsonObject Context() => new() { ["profile_id"] = id, ["cwd"] = PluginProject };
                    rows.Add(Row(Design.Icon(HarnessMark(kind)), Text(title).FontSize(16).FontWeight(500).Grow(),
                        Design.IconButton("rotate-ccw", L("providers.plugins.refresh").Replace("%{name}", title),
                            () => Command("refresh_provider_plugins", Context()))).Gap(8).AlignItems(Align.Center).Padding(12));
                    if (!PluginBrowsing)
                    {
                        rows.Add(SettingsCaption(L("providers.plugins.user_scope")));
                        if (!Entries(catalog?["entries"]).Any(e => Entries(e["installations"]).Any()))
                            rows.Add(SettingsCard(SettingFootnote(L("providers.plugins.no_installed").Replace("%{name}", title)).Padding(12)));
                    }
                    if (catalog?["state"]?["type"]?.ToString() == "error")
                        rows.Add(SettingFootnote(L("providers.plugins.list_failed").Replace("%{name}", title)));

                    if (catalog == null) continue;
                    if ((bool?)catalog["loading"] == true)
                        rows.Add(Button(L("providers.plugins.stop_listing").Replace("%{name}", title),
                            () => Command("stop_plugin_listing", new() { ["profile_id"] = id })));
                    foreach (var error in Entries(catalog["errors"])) rows.Add(Text(error.ToString()).Wrap());
                    foreach (var challenge in Entries(catalog["challenges"]))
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
                        rows.Add(Column(lines.ToArray()).Gap(6));
                    }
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
                        if (!PluginBrowsing && !Entries(entry["installations"]).Any()) continue;
                        string search = PluginSearch.Trim();
                        if (PluginBrowsing && search.Length > 0 && !new[]{"id","name","description"}.Any(k =>
                            (string?)entry[k] is {} text && text.Contains(search, StringComparison.CurrentCultureIgnoreCase))) continue;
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
        DataSettings(() => Entries(Providers?["harnesses"]).Where(h => h["plugins"]?["unmanaged"] != null)
            .Select(h => SettingGroup("providers.plugins.other_harnesses",
                SettingFootnote(L("providers.plugins.unmanaged.editor_only").Replace("%{name}", ProviderTitle((string)h["provider"]!))).Padding(12))))
        ).AlignItems(Align.Stretch).Gap(12);
}
