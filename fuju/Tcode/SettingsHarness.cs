using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node HarnessOverview(string kind, string id, JsonNode? profile, JsonNode harness, JsonNode snapshot, Action close)
    {
        var topics = new List<Node>();
        var profiles = Fields(Settings?["profiles"]).Where(p => (string?)p.Value?["kind"] == kind).ToList();
        var accounts = Column(ProfileCard(kind, id, profile, harness, builtin: true, overview: false)).AlignItems(Align.Stretch);
        foreach (var account in profiles) accounts.Add(ProfileCard(kind, account.Key, account.Value, harness, builtin: false, overview: false));
        var accountActions = Row(Text(L((bool?)harness["endpoint"]?["profiles"] == true ? "providers.harness.accounts" : "providers.harness.accounts_only"))
                .FontSize(14).FontWeight(500).Grow(), SubtleButton("+ " + L("providers.harness.add_account"), async () => await NewProfile(kind, false)))
            .AlignItems(Align.Center);
        if ((bool?)harness["endpoint"]?["profiles"] == true) accountActions.Add(SubtleButton("+ " + L("providers.harness.add_endpoint"), async () => await NewProfile(kind, true)));
        if (Design.Compact)
        {
            topics.Add(Row(Design.Icon(HarnessMark(kind), 18), Text(ProviderTitle(kind)).FontSize(16)).AlignItems(Align.Center).Gap(8).Height(40));
            var section = Column(Text(L((bool?)harness["endpoint"]?["profiles"] == true ? "providers.harness.accounts" : "providers.harness.accounts_only"))
                .FontSize(14).Color(Design.Muted), SettingsCard(accounts), SubtleButton("+ " + L("providers.harness.add_account"), async () => await NewProfile(kind, false)).AlignSelf(Align.Start))
                .AlignItems(Align.Stretch).Gap(8);
            if ((bool?)harness["endpoint"]?["profiles"] == true) section.Add(SubtleButton("+ " + L("providers.harness.add_endpoint"), async () => await NewProfile(kind, true)).AlignSelf(Align.Start));
            topics.Add(section);
        }
        else topics.Add(Column(accountActions, SettingsCard(accounts)).AlignItems(Align.Stretch).Gap(6));
        Node Setting(string label, string? caption, Node control)
        {
            var labels = Column(Text(label).FontSize(Design.Compact ? 16 : 14),
                caption != null ? Text(caption).FontSize(Design.Compact ? 14 : 12).Color(Design.Muted).Wrap() : Spacer()).AlignItems(Align.Stretch);
            return Design.Compact ? Column(labels, control).Gap(8).AlignItems(Align.Stretch).Padding(12)
                : Row(labels.Grow(), control).Padding(12, 8).Gap(12).AlignItems(Align.Center);
        }
        var run = Column().AlignItems(Align.Stretch);
        if (harness["permission"]?["options"] is JsonArray options)
            run.Add(Setting(L("providers.harness.default_permission"), L("providers.harness.default_permission_help"),
                ComboBox(() => (string?)(profile?["default_permission"] ?? harness["permission"]?["recommended"]),
                    v => ProfilePatch(id, "set_default_permission", v), () => Entries(options).Select(o => (string?)o["value"] ?? ""), v => v,
                    v => (string?)Entries(options).FirstOrDefault(o => (string?)o["value"] == v)?["label"] ?? v).Width(182)));
        void Field(string label, string key, string patch, string placeholder)
        {
            string initial = (string?)profile?[key] ?? "";
            var input = TextField(initial).Placeholder(placeholder).AccessibleName(L(label)).Width(228).Height(32);
            string saved = initial;
            void Commit() { if (input.Text != saved) { saved = input.Text; ProfilePatch(id, patch, OptionalValue(saved)); } }
            input.OnFocusChanged(focused => { if (!focused) Commit(); });
            input.OnKeyDown(e => { if (e.Key == Key.Enter) { Commit(); e.Handled = true; } });
            run.Add(Setting(L(label), L("providers.harness.all_accounts"), input));
        }
        if ((string?)harness["binary_name"] is {} name)
            Field("providers.harness.binary", "binary_path", "set_binary_path", L("providers.harness.binary_placeholder").Replace("%{binary}", name));
        if ((bool?)harness["launch_args"] == true) Field("providers.launch_args", "launch_args", "set_launch_args", "");
        foreach (var toggle in Entries(harness["toggles"]))
        {
            string key = toggle.ToString();
            run.Add(Setting(L("providers.toggle." + key), L("providers.toggle." + key + "_help"),
                SettingToggle("providers.toggle." + key, () => (bool?)profile?["pi_" + key] == true, value =>
                    ProfilePatch(id, "set_toggle", new JsonObject { ["id"] = key, ["enabled"] = value }))));
        }
        run.Add(EnvironmentEditor(id, kind, true, true).Padding(12));
        topics.Add(Column(Text(L("providers.harness.run")).FontSize(14).FontWeight(500), SettingsCard(run)).AlignItems(Align.Stretch).Gap(6));
        if ((bool?)harness["native_mcp_config"] == true)
            topics.Add(Column(Text(L("providers.harness.native_mcp")).FontSize(14).FontWeight(500),
                SettingsCard(new NativeServers(this, id)), SettingFootnote(L("providers.harness.native_mcp_help").Replace("%{name}", ProviderTitle(kind))))
                .AlignItems(Align.Stretch).Gap(6));
        if (Entries(harness["plugins"]?["actions"]).Any())
            topics.Add(Column(Text(L("providers.harness.integrations")).FontSize(14).FontWeight(500),
                SettingsCard(Row(Text(L("settings.plugins")).FontSize(14).Grow(), Design.Icon("chevron-right", 14))
                    .AlignItems(Align.Center).Padding(12).Clickable(() => { close(); PluginHarness = kind; SetSettingsSection("settings.plugins"); })))
                .AlignItems(Align.Stretch).Gap(6));
        if (!Design.Compact && snapshot["binary"] is {} path) topics.Insert(0, Text(path.ToString()).Font(Design.Mono).FontSize(12).Color(Design.Muted));
        return Column(topics.ToArray()).AlignItems(Align.Stretch).Gap(16);
    }

    private sealed class NativeServers(Workspace owner, string id) : Component
    {
        private readonly Signal<string[]?> servers = new(null);
        protected override Node Build()
        {
            _ = Read();
            return Dynamic(() =>
            {
                var rows = Column((servers.Value ?? []).Select(name => (Node)Text(name).Font(Design.Mono).FontSize(13)).ToArray())
                    .AlignItems(Align.Stretch).Padding(12);
                if (servers.Value is { Length: 0 }) rows.Add(Text(owner.L("providers.harness.native_mcp_empty")).FontSize(14));
                return rows;
            });
        }
        private async Task Read()
        {
            var response = await owner.Query("native_mcp_servers", new() { ["profile_id"] = id }).ConfigureAwait(false);
            if (Unmounted.IsCancellationRequested) return;
            owner.window.Post(() => { if (!Unmounted.IsCancellationRequested) servers.Value = response == null
                ? [owner.L("providers.harness.native_mcp_failed")] : Entries(response["content"]).Select(e => (string?)e["name"] ?? "").ToArray(); });
        }
    }
}
