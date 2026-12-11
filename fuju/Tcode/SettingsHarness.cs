using System.Globalization;
using System.Text;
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
        foreach (var account in profiles)
        {
            accounts.Add(HarnessDivider());
            accounts.Add(ProfileCard(kind, account.Key, account.Value, harness, builtin: false, overview: false));
        }
        Node Caption(string key) => Design.Compact ? SettingsCaption(L(key)) : Text(L(key)).FontSize(14).FontWeight(500);
        var accountActions = Row(Text(L((bool?)harness["endpoint"]?["profiles"] == true ? "providers.harness.accounts" : "providers.harness.accounts_only"))
                .FontSize(14).FontWeight(500).Grow(), SubtleButton("+ " + L("providers.harness.add_account"), async () => await NewProfile(kind, false)))
            .AlignItems(Align.Center);
        if ((bool?)harness["endpoint"]?["profiles"] == true) accountActions.Add(SubtleButton("+ " + L("providers.harness.add_endpoint"), async () => await NewProfile(kind, true)));
        if (Design.Compact)
        {
            topics.Add(Row(Design.Icon(HarnessMark(kind), 14), Text(ProviderTitle(kind)).FontSize(16)).AlignItems(Align.Center).Gap(12).Height(24));
            var section = Column(Caption((bool?)harness["endpoint"]?["profiles"] == true ? "providers.harness.accounts" : "providers.harness.accounts_only"), SettingsCard(accounts),
                SubtleButton("+ " + L("providers.harness.add_account"), async () => await NewProfile(kind, false)).FontSize(16).AlignSelf(Align.Start))
                .AlignItems(Align.Stretch);
            if ((bool?)harness["endpoint"]?["profiles"] == true) section.Add(SubtleButton("+ " + L("providers.harness.add_endpoint"), async () => await NewProfile(kind, true)).AlignSelf(Align.Start));
            topics.Add(section);
        }
        else topics.Add(Column(accountActions, SettingsCard(accounts)).AlignItems(Align.Stretch).Gap(6));
        Node Setting(string label, string? caption, Node control)
        {
            var labels = Column(Text(label).FontSize(Design.Compact ? 16 : 14).LineHeight(Design.Compact ? 22 : 20),
                caption != null ? Text(caption).FontSize(Design.Compact ? 14 : 12).LineHeight(Design.Compact ? 20 : 16).Color(Design.Muted).Wrap() : Spacer()).AlignItems(Align.Stretch).Gap(2);
            return Design.Compact ? Column(labels, control).Gap(8).AlignItems(Align.Stretch).Padding(12, 10, 12, 10)
                : Row(labels.Grow(), control).Padding(12, 8).Gap(12).AlignItems(Align.Center);
        }
        var run = Column().AlignItems(Align.Stretch);
        void AddSetting(Node row)
        {
            if (!run.Children.IsEmpty) run.Add(HarnessDivider());
            run.Add(row);
        }
        if (harness["permission"]?["options"] is JsonArray options)
            AddSetting(Setting(L("providers.harness.default_permission"), L("providers.harness.default_permission_help"),
                ComboBox(() => (string?)(profile?["default_permission"] ?? harness["permission"]?["recommended"]),
                    v => ProfilePatch(id, "set_default_permission", v), () => Entries(options).Select(o => (string?)o["value"] ?? ""), v => v,
                    v => (string?)Entries(options).FirstOrDefault(o => (string?)o["value"] == v)?["label"] ?? v).Width(182).AlignSelf(Align.Start)));
        void Field(string label, string key, string patch, string placeholder)
        {
            string initial = (string?)profile?[key] ?? "";
            var input = TextField(initial).Placeholder(placeholder).AccessibleName(L(label)).ClearButton(false);
            Node control = input;
            if (Design.Compact)
            {
                input.Border(0, Color.Transparent).Background(Color.Transparent).Padding(10, 0).FontSize(14).Grow();
                control = Row(input).AlignItems(Align.Stretch).Height(44).Border(1, Design.Input)
                    .Background(Design.Secondary).CornerRadius(8).Clip();
            }
            else input.Width(228).Height(32);
            string saved = initial;
            void Commit() { if (input.Text != saved) { saved = input.Text; ProfilePatch(id, patch, OptionalValue(saved)); } }
            input.OnFocusChanged(focused => { if (!focused) Commit(); });
            input.OnKeyDown(e => { if (e.Key == Key.Enter) { Commit(); e.Handled = true; } });
            AddSetting(Setting(L(label), L("providers.harness.all_accounts"), control));
        }
        if ((string?)harness["binary_name"] is {} name)
            Field("providers.harness.binary", "binary_path", "set_binary_path", L("providers.harness.binary_placeholder").Replace("%{binary}", name));
        if ((bool?)harness["launch_args"] == true) Field("providers.launch_args", "launch_args", "set_launch_args", "");
        foreach (var toggle in Entries(harness["toggles"]))
        {
            string key = toggle.ToString();
            AddSetting(Setting(L("providers.toggle." + key), L("providers.toggle." + key + "_help"),
                SettingToggle("providers.toggle." + key, () => (bool?)profile?["pi_" + key] == true, value =>
                    ProfilePatch(id, "set_toggle", new JsonObject { ["id"] = key, ["enabled"] = value }))));
        }
        AddSetting(EnvironmentEditor(id, kind, true, true).Padding(12, 10, 12, 10));
        topics.Add(Column(Caption("providers.harness.run"), SettingsCard(run)).AlignItems(Align.Stretch).Gap(Design.Compact ? 0 : 6));
        if ((bool?)harness["native_mcp_config"] == true)
            topics.Add(Column(Caption("providers.harness.native_mcp"),
                SettingsCard(new NativeServers(this, id)), SettingFootnote(L("providers.harness.native_mcp_help").Replace("%{name}", ProviderTitle(kind))))
                .AlignItems(Align.Stretch).Gap(6));
        if (Entries(harness["plugins"]?["actions"]).Any())
            topics.Add(Column(Caption("providers.harness.integrations"),
                SettingsCard(Row(Text(L("settings.plugins")).FontSize(14).Grow(), Design.Icon("chevron-right", 14))
                    .AlignItems(Align.Center).Padding(12).Clickable(() => { close(); PluginHarness = kind; SetSettingsSection("settings.plugins"); })))
                .AlignItems(Align.Stretch).Gap(6));
        if (!Design.Compact && snapshot["binary"] is {} path) topics.Insert(0, Text(path.ToString()).Font(Design.Mono).FontSize(12).Color(Design.Muted));
        return Column(topics.ToArray()).AlignItems(Align.Stretch).Gap(Design.Compact ? 24 : 16);
    }

    private static Node HarnessDivider() => Row(Spacer().Grow().Height(1).Background(Design.Border)).Padding(12, 0, 0, 0);

    private static uint BuiltinHarnessColor(string kind) => kind switch
    {
        "codex" => 0x8B5CF6, "claude" or "claude_code" => 0xD97757, "pi" => 0x4D9ABF,
        "opencode" or "open_code" => 0x22A06B, "cursor" => 0x9CA3AF, "grok" => 0x71717A,
        "antigravity" => 0x4285F4, _ => 0
    };

    private uint AccountColor(string kind, string id, JsonNode? profile, bool builtin)
    {
        var accent = ((string?)profile?["accent_color"])?.Trim().TrimStart('#');
        if (accent?.Length == 6 && uint.TryParse(accent, NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out uint rgb)) return rgb;
        if (builtin) return BuiltinHarnessColor(kind);
        // Match tcode_core::provider_colors, including collisions between saved profiles.
        uint[] palette = [0xF59E0B, 0x84CC16, 0x14B8A6, 0x06B6D4, 0x3B82F6, 0x4F46E5, 0xD946EF, 0xEC4899, 0xF43F5E, 0x6B7FD7];
        int Slot(string key)
        {
            ulong hash = 0xcbf29ce484222325;
            foreach (byte value in Encoding.UTF8.GetBytes(key)) hash = unchecked((hash ^ value) * 0x100000001b3);
            return (int)(hash % (uint)palette.Length);
        }
        var ids = Fields(Settings?["profiles"]).Select(entry => entry.Key)
            .Concat(Fields(Settings?["acp_agents"]).Select(entry => "acp:" + entry.Key));
        var used = new HashSet<int>();
        foreach (var key in ids.Order(StringComparer.Ordinal))
        {
            int slot = Slot(key);
            if (used.Count < palette.Length)
                while (!used.Add(slot)) slot = (slot + 1) % palette.Length;
            if (key == id) return palette[slot];
        }
        return palette[Slot(id)];
    }

    private static string MaskAccountEmail(string email)
    {
        static string Mask(int length) => new('•', Math.Max(1, length));
        var parts = email.Split('@', 2);
        if (parts.Length == 1) return Mask(email.EnumerateRunes().Count());
        var local = parts[0].EnumerateRunes().ToArray();
        string domain = parts[1];
        int dot = domain.LastIndexOf('.');
        string domainMask = dot < 0 ? Mask(domain.EnumerateRunes().Count()) : Mask(domain[..dot].EnumerateRunes().Count()) + domain[dot..];
        return (local.Length == 0 ? "" : local[0].ToString()) + Mask(local.Length - 1) + "@" + domainMask;
    }

    private static string? EndpointSummary(JsonNode? description, JsonNode? profile)
    {
        if (description == null) return null;
        var entries = Entries(profile?["env"]).ToList();
        string? baseVariable = (string?)description["base_url_env"], keyVariable = (string?)description["key_env"];
        if (!entries.Any(e => (string?)e["name"] is { Length: > 0 } name && (name == baseVariable || name == keyVariable))) return null;
        string? Value(string? name) => name == null ? null : (string?)entries.LastOrDefault(e =>
            (string?)e["name"] == name && (bool?)e["sensitive"] != true)?["value"];
        string? host = Value(baseVariable)?.Split("://", 2)[^1].Split('/')[0];
        return string.Join(" · ", new[] { host, Value((string?)description["model_env"]) }.Where(s => !string.IsNullOrEmpty(s)));
    }

    private string AccountSummary(JsonNode? snapshot)
    {
        if (snapshot?["status"] == null || (bool?)snapshot["checking"] == true) return L("providers.status.checking");
        var auth = snapshot["auth"];
        return ((string?)auth?["status"])?.ToLowerInvariant() switch
        {
            "unauthenticated" => L("providers.harness.signed_out"),
            "authenticated" => string.Join(" · ", new[] { (string?)auth?["label"],
                (string?)auth?["email"] is { Length: > 0 } email ? MaskAccountEmail(email) : null }.Where(s => !string.IsNullOrEmpty(s))),
            _ => ""
        };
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
                if (servers.Value is { Length: 0 }) rows.Add(Text(owner.L("providers.harness.native_mcp_empty")).FontSize(Design.Compact ? 16 : 14));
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
