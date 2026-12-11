using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial string? PluginProject { get; set; }

    private Node PluginSettings() => Column(
        ComboBox(() => PluginProject ?? "", p => PluginProject = OptionalValue(p),
            () => new[] { "" }.Concat(Projects.Select(p => p["root"]!.ToString())),
            p => p, path => path.Length == 0 ? L("providers.plugins.scope.user") : path)
            .AccessibleName(L("providers.plugins.pick_project")),
        DataSettings(() =>
        {
            var rows = new List<Node>();
            foreach (var h in Entries(Providers?["harnesses"]))
            {
                if (!Entries(h["plugins"]?["actions"]).Any() && (bool?)h["plugins"]?["marketplaces"] != true) continue;
                string kind = h["provider"]!.ToString();
                IEnumerable<string> profiles = new[] { BuiltinProfile(kind) }.Concat(
                    Fields(Settings?["profiles"]).Where(p => (string?)p.Value?["kind"] == kind).Select(p => p.Key));
                foreach (string id in profiles)
                {
                    JsonNode? catalog = Entries(Providers?["plugins"]).FirstOrDefault(c => (string?)c["profile_id"] == id
                        && (string?)c["context_cwd"] == PluginProject);
                    string title = (string?)Settings?["profiles"]?[id]?["display_name"] ?? (id == BuiltinProfile(kind) ? ProviderTitle(kind) : id);
                    rows.Add(Text(title).FontSize(18));
                    JsonObject Context() => new() { ["profile_id"] = id, ["cwd"] = PluginProject };
                    rows.Add(Button(L("providers.plugins.refresh").Replace("%{name}", title),
                        () => Command("refresh_provider_plugins", Context())));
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
        })).Gap(12);
}
