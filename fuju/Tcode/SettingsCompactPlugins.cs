using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed record PluginAccount(string Id, string Name, uint Color, JsonNode? User, JsonNode? Project)
    {
        internal IEnumerable<JsonNode> Catalogs => new[] { User, Project }.OfType<JsonNode>();
        internal bool Busy => Catalogs.Any(c => Entries(c["pending"]).Any());
        internal bool Loading => Catalogs.Any(c => Flag(c, "loading"));
        internal string? Failure => Catalogs.Where(c => (string?)c["state"]?["type"] == "error")
            .Select(c => (string?)c["state"]?["content"]?["message"]).OfType<string>().FirstOrDefault();
    }

    private string PluginLabel(string key, string name = "") => L("providers.plugins." + key).Replace("%{name}", name);
    private static bool PluginStopped(JsonNode? catalog) => (string?)catalog?["state"]?["type"] == "stale"
        && (string?)catalog["state"]?["content"]?["reason"] == "stopped";
    private static bool HasPluginOption(JsonNode? capabilities, string list, string key) =>
        Entries(capabilities?[list]).Any(item => item.ToString() == key);
    private static bool CanChangeMarketplace(PluginAccount account) =>
        Entries(account.User?["marketplace_actions"]).Any(action => (string?)action["type"] == "add");

    private Node CompactInstalledPluginSettings() => DataSettings(() =>
    {
        string kind = PluginHarness, name = ProviderTitle(kind);
        var harness = PluginHarnesses().FirstOrDefault(h => (string?)h["provider"] == kind);
        var capabilities = harness?["plugins"];
        var accounts = PluginProfiles(kind).Select(id => new PluginAccount(id, PluginAccountName(id),
            AccountColor(kind, id, Settings?["profiles"]?[id], id == BuiltinProfile(kind)), PluginCatalog(id, null),
            PluginProject == null ? null : PluginCatalog(id, PluginProject))).ToArray();
        bool install = HasPluginOption(capabilities, "actions", "install");
        bool source = (bool?)capabilities?["source_install"] == true;
        bool projects = HasPluginOption(capabilities, "scopes", "project");
        var output = new List<Node>();
        output.Add(Row(Design.Icon("chevron-left", 16), Text(L("settings.plugins")).FontSize(16))
            .AlignSelf(Align.Start).AlignItems(Align.Center).Height(32).Padding(12, 0).Gap(8)
            .Focusable().AccessibleName(L("settings.plugins")).Clickable(() => { SettingsNested = null; settingsScroll?.ScrollTo(0, 0, animate: false); }));

        Node Browse(bool wide)
        {
            string label = PluginLabel(source ? "add_package" : "browse");
            var action = Row(Design.Icon(source ? "plus" : "search", wide ? 16 : 14), Text(label).FontSize(16))
                .Foreground(Color.White).Background(Design.Blue).CornerRadius(10).AlignItems(Align.Center)
                .Justify(Justify.Center).Height(wide ? 32 : 24).Padding(10, 0).Gap(wide ? 8 : 4)
                .Focusable().AccessibleName(label).Clickable(() =>
                {
                    if (source) _ = PluginSourceDialog(accounts, true, projects);
                    else { PluginSearch = ""; PluginMarketplace = null; PluginBrowsing = true; RefreshPluginCatalogs(kind); }
                });
            return wide ? action.Grow() : action;
        }

        var controls = Row().AlignItems(Align.Center).Gap(8);
        if (install) controls.Add(Browse(true)); else controls.Add(Spacer().Grow());
        var listing = accounts.Where(a => a.Loading).ToArray();
        controls.Add(Design.IconButton(listing.Length > 0 ? "square" : "rotate-ccw", PluginLabel(listing.Length > 0 ? "stop_listing" : "refresh", name), () =>
        {
            if (listing.Length == 0) RefreshPluginCatalogs(kind);
            else foreach (var account in listing) Command("stop_plugin_listing", new() { ["profile_id"] = account.Id });
        }, 14, 24));

        var chips = Wrap().AlignItems(Align.Center).Gap(6);
        foreach (var account in accounts)
        {
            var chip = Row(Spacer().Width(8).Height(8).CornerRadius(4).Background(Color.Hex(account.Color)),
                Text(account.Name).FontSize(12).Color(Design.Ink)).AlignItems(Align.Center).Gap(4)
                .Padding(8, 0).Height(18).Background(Design.Secondary).CornerRadius(6);
            if (account.Loading) chip.Add(Design.Icon("loader", 12).Foreground(Design.Muted));
            else if (account.Failure != null) chip.Add(Design.Icon("triangle-alert", 12).Foreground(Design.Danger));
            chips.Add(chip);
        }
        output.Add(Column(controls, Text(PluginLabel((bool?)harness?["home_path"] == true ? "where_kept" : "where_kept_shared", name))
            .Color(Design.Muted).FontSize(14).LineHeight(20).Wrap().Padding(0, 0, 6, 0), chips).Gap(8).AlignItems(Align.Stretch));
        foreach (var account in accounts)
        {
            var errors = account.Catalogs.SelectMany(c => Entries(c["errors"])).Select(error => error.ToString()).ToList();
            string? failure = account.Failure;
            bool stopped = failure == null && account.Catalogs.Any(PluginStopped);
            if (failure != null) errors.Insert(0, failure);
            if (errors.Count == 0 && !stopped) continue;
            var tone = window.Theme.Get(failure != null ? Design.Danger : Design.Warning);
            var description = Column(Text(PluginLabel(failure != null ? "list_failed" : stopped ? "list_stopped" : "catalog_errors", account.Name))
                .FontSize(14).LineHeight(20).Color(Design.Ink).Wrap()).AlignItems(Align.Stretch).Gap(4).Grow();
            foreach (var error in errors) description.Add(Text(error).Font(Design.Mono).FontSize(12).LineHeight(16).Color(Design.Muted).Wrap());
            var notice = Row(description).Padding(13, 11).AlignItems(Align.Start).Gap(20).CornerRadius(10)
                .Border(1, tone.WithAlpha(.22f)).Background(tone.WithAlpha(.12f));
            if (failure != null || stopped) notice.Add(CompactPluginButton(PluginLabel("retry"), () => RefreshPluginCatalogs(kind)));
            output.Add(notice);
        }
        Node ScopeGroup(string scope, string heading, string empty, Node? lead = null, string? footnote = null)
        {
            bool project = scope == "project";
            JsonNode? Catalog(PluginAccount a) => project ? a.Project : a.User;
            bool Installed(JsonNode entry) => Entries(entry["installations"]).Any(i =>
                !Flag(i, "other_project") && ((string?)i["scope"] == scope || project && (string?)i["scope"] == "local"));
            var entries = accounts.SelectMany(a => Entries(Catalog(a)?["entries"])).Where(Installed).DistinctBy(e => (string?)e["id"]).ToArray();
            var rows = Column().AlignItems(Align.Stretch);
            foreach (var entry in entries)
            {
                if (!rows.Children.IsEmpty) rows.Add(SettingsDivider());
                rows.Add(CompactPluginEntry(entry, accounts, scope));
            }
            if (entries.Length == 0)
            {
                bool loading = accounts.All(a => Catalog(a) is not {} c || Flag(c, "loading") && !Entries(c["entries"]).Any());
                bool stopped = accounts.Any(a => PluginStopped(Catalog(a)));
                if (project && PluginProject == null) rows.Add(CompactPluginNote(PluginLabel("project_needed")));
                else if (loading || stopped) rows.Add(CompactPluginNote(PluginLabel(loading ? "listing" : "stopped")));
                else if (scope == "user" && install) rows.Add(Column(Text(empty).FontSize(14).LineHeight(20).Color(Design.Muted).Wrap(),
                    Browse(false)).AlignItems(Align.Center).Gap(8).Padding(12, 10));
                else rows.Add(CompactPluginNote(empty));
            }
            var result = Column(SettingsCaption(PluginLabel(heading))).AlignItems(Align.Stretch);
            if (lead != null) result.Add(lead);
            result.Add(SettingsCard(rows));
            if (footnote != null) result.Add(SettingFootnote(footnote).Padding(12, 8, 0, 0));
            return result;
        }

        output.Add(ScopeGroup("user", "user_scope", PluginLabel("no_installed", name), footnote:
            HasPluginOption(capabilities, "actions", "enable") ? null : PluginLabel("no_enablement", name)));
        if (projects)
        {
            string picked = (string?)Projects.FirstOrDefault(p => (string?)p["root"] == PluginProject)?["name"] ?? PluginLabel("pick_project");
            var picker = Row(Design.Icon("folder", 12), Text(picked).FontSize(12)).AlignItems(Align.Center).Gap(4)
                .Height(20).Padding(6, 0).Border(1, Design.Input).CornerRadius(8).Focusable().AccessibleName(PluginLabel("pick_project"))
                .MenuFlyout(Projects.Select(p => RadioMenuFlyoutItem((string)p["name"]!, () => (string?)p["root"] == PluginProject,
                    () => { PluginProject = (string?)p["root"]; RefreshPluginCatalogs(kind); })).ToArray());
            var lead = Row(picker, Text(PluginLabel("project_shared")).FontSize(12).Color(Design.Muted))
                .AlignItems(Align.Center).Gap(8).Padding(12, 0, 12, 8).Clip();
            output.Add(ScopeGroup("project", "project_scope", PluginLabel("no_project_plugins"), lead,
                PluginProject != null && HasPluginOption(capabilities, "scopes", "local") ? PluginLabel("local_note") : null));
        }
        if (accounts.SelectMany(a => Entries(a.User?["entries"])).Any(e => Entries(e["installations"]).Any(i => (string?)i["scope"] == "managed" && !Flag(i, "other_project"))))
            output.Add(ScopeGroup("managed", "managed_scope", ""));
        if ((bool?)capabilities?["marketplaces"] == true) output.Add(CompactPluginMarkets(accounts));
        output.AddRange(accounts.SelectMany(a => a.Catalogs).SelectMany(c => Entries(c["challenges"]))
            .DistinctBy(c => (string?)c["op_id"]).Select(PluginChallenge));
        return output;
    }, 16);

    private static Node CompactPluginNote(string text) => Column(Text(text).FontSize(12).LineHeight(16).Color(Design.Muted).Wrap())
        .AlignItems(Align.Stretch).MinHeight(44).Justify(Justify.Center).Padding(12, 10);

    private static Node CompactPluginButton(string label, Action click) => Row(Text(label).FontSize(16))
        .AlignItems(Align.Center).Justify(Justify.Center).Height(24).Padding(10, 0).Border(1, Design.Input).CornerRadius(10)
        .Hover(style => style.Background(Design.Hover)).Focusable().AccessibleName(label).Clickable(click);

    private async Task PluginSourceDialog(PluginAccount[] accounts, bool package, bool projects)
    {
        if (accounts.Length == 0) return;
        var source = new Signal<string>("");
        var preferred = (string?)SessionMeta?["profile_id"] ?? ((string?)SessionMeta?["provider"] is {} kind ? BuiltinProfile(kind) : null);
        var selected = new Signal<string[]>([accounts.FirstOrDefault(a => a.Id == preferred)?.Id ?? accounts[0].Id]);
        var inProject = new Signal<bool>(false);
        await SettingsDialog(PluginLabel(package ? "add_package_title" : "add_marketplace_title"), done =>
        {
            var body = Column(Text(PluginLabel(package ? "package_source_help" : "marketplace_source_help")).Wrap(),
                CollaborationField(TextField(() => source.Value, v => source.Value = v), 1, 1)
                    .Placeholder(PluginLabel(package ? "package_source_placeholder" : "marketplace_source_placeholder"))
                    .AccessibleName(PluginLabel("marketplace_source"))).AlignItems(Align.Stretch).Gap(8);
            if (package && projects && PluginProject != null)
                body.Add(CheckBox(PluginLabel("package_in_project"), () => inProject.Value, value => inProject.Value = value));
            body.Add(Text(PluginLabel("add_to_accounts")));
            foreach (var account in accounts) body.Add(CheckBox(account.Name, () => selected.Value.Contains(account.Id), value =>
                selected.Value = value ? selected.Value.Append(account.Id).Distinct().ToArray() : selected.Value.Where(id => id != account.Id).ToArray()));
            body.Add(Row(SubtleButton(L("settings.cancel"), () => done(false)), AccentButton(PluginLabel("add"), () =>
            {
                string value = source.Value.Trim();
                if (value.Length == 0 || selected.Value.Length == 0) return;
                foreach (var id in selected.Value)
                {
                    var data = new JsonObject { ["profile_id"] = id, ["cwd"] = package && inProject.Value ? PluginProject : null };
                    if (package) { data["scope"] = inProject.Value ? "project" : "user"; data["entry_id"] = value; }
                    else data["source"] = value;
                    Command(package ? "install_provider_plugin" : "add_provider_marketplace", data);
                }
                done(true);
            }).Enabled(() => !string.IsNullOrWhiteSpace(source.Value) && selected.Value.Length > 0)).Justify(Justify.End).Gap(8));
            return body;
        }, wide: true);
    }

    private Node CompactPluginMarkets(PluginAccount[] accounts)
    {
        var names = accounts.SelectMany(a => Entries(a.User?["marketplaces"])).DistinctBy(m => (string?)m["name"]).ToArray();
        var rows = Column().AlignItems(Align.Stretch);
        foreach (var market in names)
        {
            string name = (string)market["name"]!;
            var card = Column(Text(name).FontSize(14), Text((string?)market["source"] ?? "").FontSize(12).Color(Design.Muted).Wrap())
                .AlignItems(Align.Stretch).Gap(6).Padding(12, 10);
            foreach (var account in accounts)
            {
                bool added = Entries(account.User?["marketplaces"]).Any(m => (string?)m["name"] == name);
                var line = Row(Text(account.Name).Grow()).AlignItems(Align.Center).Gap(8);
                if (added) line.Add(Text(PluginLabel("added")).FontSize(12).Color(Design.Positive));
                else if (CanChangeMarketplace(account)) line.Add(CompactPluginButton(PluginLabel("add"), () => Command("add_provider_marketplace",
                    new() { ["profile_id"] = account.Id, ["source"] = (string?)market["source"], ["cwd"] = null })).Enabled(!account.Busy));
                var remove = Entries(account.User?["marketplace_actions"]).FirstOrDefault(a =>
                    (string?)a["type"] == "remove" && (string?)a["marketplace"] == name);
                if (remove != null)
                {
                    string label = PluginLabel("menu.remove_marketplace", account.Name);
                    line.Add(Design.IconButton("trash-2", label, () =>
                        Command("remove_provider_marketplace", new() { ["profile_id"] = account.Id, ["name"] = name, ["cwd"] = null }), 14, 24)
                        .Enabled(!account.Busy));
                }
                card.Add(line);
            }
            if (!rows.Children.IsEmpty) rows.Add(SettingsDivider());
            rows.Add(card);
        }
        var addable = accounts.Where(a => CanChangeMarketplace(a) && !a.Busy).ToArray();
        if (names.Length == 0 && addable.Length == 0)
        {
            bool loading = accounts.All(a => a.User == null || Flag(a.User, "loading"));
            rows.Add(CompactPluginNote(PluginLabel(loading ? "listing" : accounts.Any(a => PluginStopped(a.User)) ? "stopped" : "no_marketplaces")));
        }
        if (addable.Length != 0) rows.Add(CompactPluginButton(PluginLabel("add_marketplace"), () => _ = PluginSourceDialog(addable, false, false)).AlignSelf(Align.Start));
        return Column(SettingsCaption(PluginLabel("marketplaces")), SettingsCard(rows)).AlignItems(Align.Stretch);
    }

    private void RunCompactPluginAction(string account, string entryId, string op, string scope)
    {
        var context = new JsonObject { ["profile_id"] = account, ["entry_id"] = entryId, ["scope"] = scope,
            ["cwd"] = scope is "project" or "local" ? PluginProject : null };
        if (op is "enable" or "disable") context["enabled"] = op == "enable";
        Command(op is "enable" or "disable" ? "set_provider_plugin_enabled" : op + "_provider_plugin", context);
    }

    private Node CompactPluginEntry(JsonNode entry, PluginAccount[] accounts, string scope)
    {
        string id = (string)entry["id"]!, name = (string?)entry["name"] ?? id;
        bool project = scope == "project";
        var card = Column(Text(name).FontSize(16).Color(Design.Ink)).AlignItems(Align.Stretch).Padding(12, 10).Gap(6);
        if ((string?)entry["description"] is { Length: > 0 } desc)
            card.Add(Text(desc).FontSize(14).Color(Design.Muted).Wrap());
        var details = new List<string>();
        if ((string?)entry["source"]?["marketplace"] is {} market) details.Add(market);
        if ((string?)entry["source"]?["kind"] is {} kind) details.Add(PluginLabel("source." + kind));
        foreach (var (key, values) in Fields(entry["declared"]))
            if (values is JsonArray { Count: > 0 } list) details.Add(PluginLabel("declared." + key) + " " + string.Join(", ", list));
        if ((string?)entry["always_on"] is {} cost) details.Add(PluginLabel("always_on").Replace("%{cost}", cost));
        foreach (var diagnostic in Entries(entry["diagnostics"]).OfType<JsonArray>().Where(d => d.Count == 2))
            details.Add((diagnostic[0]?.ToString() ?? "") + " · " + (diagnostic[1]?.ToString() ?? ""));
        details.AddRange(Entries(entry["errors"]).Select(e => e.ToString()));
        if (details.Count > 0)
            card.Add(Button(PluginLabel("more", name), () => _ = SettingsDialog(name, _ => Text(string.Join("\n", details)).Wrap()))
                .FontSize(12).Height(24).AlignSelf(Align.Start));
        JsonNode? AccountEntry(PluginAccount account) => Entries((project ? account.Project : account.User)?["entries"])
            .FirstOrDefault(e => (string?)e["id"] == id);
        JsonNode? Installation(JsonNode? cell, string target) => Entries(cell?["installations"])
            .FirstOrDefault(i => !Flag(i, "other_project") && (string?)i["scope"] == target);
        if (project)
        {
            var shared = Column(Text(PluginLabel("this_project_shared")).FontSize(14)).AlignItems(Align.Stretch).Gap(4);
            foreach (string target in new[] { "project", "local" })
            {
                var holder = accounts.Select(AccountEntry).FirstOrDefault(cell => Installation(cell, target) != null);
                if (holder == null) continue;
                bool on = (bool?)Installation(holder, target)?["scope_enabled"] ?? (string?)holder["enabled"] == "yes";
                var via = accounts.FirstOrDefault(a => Entries(AccountEntry(a)?["actions"]).Any(action =>
                    (string?)action["type"] == (on ? "disable" : "enable") && (string?)action["scope"] == target));
                string label = PluginLabel(target == "project" ? "this_project" : "local_only");
                shared.Add(Row(Text(label).Grow(), ToggleSwitch(() => on, value =>
                    { if (via != null) RunCompactPluginAction(via.Id, id, value ? "enable" : "disable", target); })
                    .AccessibleName(label).Enabled(via != null && !accounts.Any(a => a.Busy))).AlignItems(Align.Center));
            }
            card.Add(shared);
        }
        foreach (var account in accounts)
        {
            var catalog = project ? account.Project : account.User;
            var cell = AccountEntry(account);
            var installs = Entries(cell?["installations"]).Where(i => !Flag(i, "other_project") &&
                ((string?)i["scope"] == scope || project && (string?)i["scope"] == "local")).ToArray();
            var line = Wrap(Text(account.Name).FontSize(14)).AlignItems(Align.Center).Gap(8);
            if (Entries(catalog?["pending"]).Any(e => e.ToString() == id))
                line.Add(CompactPluginButton(PluginLabel("toast.cancel"), () => Command("cancel_plugin_operation", new() { ["profile_id"] = account.Id })));
            foreach (var installation in installs)
            {
                if ((string?)installation["version"] is { } version) line.Add(Text(version).Font(Design.Mono).FontSize(12).Color(Design.Muted));
            }
            if ((string?)cell?["latest_version"] is { } latest) line.Add(Text(PluginLabel("latest").Replace("%{version}", latest)).FontSize(12).Color(Design.Blue));
            if (scope != "managed")
            {
                foreach (var action in Entries(cell?["actions"]))
                {
                    if ((string?)action["type"] is not ("enable" or "disable" or "update" or "uninstall" or "install") ||
                        (string?)action["scope"] is not {} actionScope || !(actionScope == scope || project && actionScope == "local")) continue;
                    string op = (string)action["type"]!;
                    if (op is "enable" or "disable")
                    {
                        var installed = Installation(cell, actionScope);
                        if (project || installed == null) continue;
                        bool on = (bool?)installed["scope_enabled"] ?? (string?)cell?["enabled"] == "yes";
                        if (op != (on ? "disable" : "enable")) continue;
                        line.Add(ToggleSwitch(() => on, value => RunCompactPluginAction(account.Id, id, value ? "enable" : "disable", actionScope))
                            .AccessibleName(name + " · " + account.Name)
                            .Enabled(!account.Busy));
                    }
                    else
                    {
                        if (op == "install" && Installation(cell, actionScope) != null) continue;
                        string label = op switch { "install" => PluginLabel("action.install"), "update" => PluginLabel("action.update"),
                            _ => PluginLabel("menu.uninstall", account.Name) };
                        line.Add(CompactPluginButton(label, () => RunCompactPluginAction(account.Id, id, op, actionScope)).Enabled(!account.Busy));
                    }
                }
            }
            if (installs.Length == 0) line.Add(Text(PluginLabel("not_installed")).FontSize(12).Color(Design.Muted));
            else if (project || scope == "managed" || !Entries(cell?["actions"]).Any(a => (string?)a["type"] is "enable" or "disable"))
                line.Add(Text(PluginLabel(project ? "ready" : "installed_state")).FontSize(12).Color(Design.Positive));
            card.Add(line);
        }
        return card;
    }
}
