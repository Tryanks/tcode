using System.Globalization;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node HarnessAccount(string kind, string id, Func<JsonNode?> profile, JsonNode harness, Action back)
    {
        bool endpoint = id != BuiltinProfile(kind) && EndpointSummary(harness["endpoint"], profile()) != null;
        Node Status()
        {
            var current = Providers?["provider_snapshots"]?[id];
            var rows = Column().AlignItems(Align.Stretch).Gap(24);
            if (((string?)current?["status"])?.ToLowerInvariant() is "warning" or "error" &&
                !string.Equals((string?)current["diagnostic"], "unauthenticated", StringComparison.OrdinalIgnoreCase) &&
                HarnessDiagnostic(harness, current) is { Length: > 0 } detail)
                rows.Add(HarnessNotice(window.Theme.Get(Design.WarningFill), HarnessSecondary(detail)));
            if (!endpoint && HarnessSignIn(kind, id, harness, current) is {} login) rows.Add(login);
            return rows.Children.IsEmpty ? Spacer().Height(0) : rows.Padding(0, 0, 0, 24);
        }
        var page = Column(HarnessLive(() => [Providers?["provider_snapshots"]?[id]], Status)).AlignItems(Align.Stretch);
        if (endpoint) page.Add(HarnessEndpoint(id, harness["endpoint"]!).Padding(0, 0, 0, 24));
        var options = Column().AlignItems(Align.Stretch).Gap(24);
        options.Add(HarnessLive(() => [profile()?["display_name"], profile()?["accent_color"]],
            () => HarnessAccountName(kind, id, profile())));
        if (!endpoint) options.Add(HarnessModels(kind, id));
        options.Add(HarnessLive(() => [profile()], () => HarnessAccountOptions(kind, id, profile(), harness, endpoint, back)));
        page.Add(options);
        return page;
    }

    private Node HarnessAccountName(string kind, string id, JsonNode? profile)
    {
        var snapshot = Providers?["provider_snapshots"]?[id];
        var colors = Row().AlignItems(Align.Center).Gap(8);
        foreach (string hex in new[] { "#2563eb", "#16a34a", "#ea580c", "#dc2626", "#7c3aed", "#0891b2" })
        {
            bool active = string.Equals((string?)profile?["accent_color"], hex, StringComparison.OrdinalIgnoreCase);
            var color = Color.Hex(uint.Parse(hex.AsSpan(1), NumberStyles.HexNumber));
            string label = L("providers.accent_select").Replace("%{color}", hex);
            var swatch = Row().Width(22).Height(22).CornerRadius(11).Background(color).Focusable()
                .Role(SemanticRole.RadioButton).AccessibleName(label).Semantics(s => s.Selected(active))
                .Clickable(() => ProfilePatch(id, "set_accent_color", active ? null : hex));
            if (active) swatch.Border(2, Design.Ink);
            colors.Add(swatch);
        }
        return HarnessGroup(L("providers.harness.name"), [
            HarnessField(id, profile, "display_name", "set_display_name", L("providers.harness.name"),
                L("providers.harness.shown_as").Replace("%{name}", HarnessDisplayName(kind, id, profile, snapshot))),
            HarnessRow(L("providers.accent"), null, colors)]);
    }

    private Node HarnessAccountOptions(string kind, string id, JsonNode? profile, JsonNode harness, bool endpoint, Action back)
    {
        bool builtin = id == BuiltinProfile(kind);
        var panel = Column().AlignItems(Align.Stretch).Gap(24);
        string name = (string?)profile?["display_name"] ?? (builtin ? ProviderTitle(kind) : id);
        var advanced = new List<Node>();
        if ((string?)harness["config_dir_env"] is {} variable)
        {
            if (builtin) advanced.Add(HarnessField(id, profile, "home_path", "set_home_path", L("providers.harness.config_dir"),
                variable, (string?)harness["default_config_dir"] ?? ""));
            else if ((string?)profile?["home_path"] is {} path)
                advanced.Add(HarnessRow(L("providers.harness.config_dir"), path, IsLocalHost
                    ? HarnessButton(L("chat.reveal_in_file_manager"), () => RevealProject(path)) : Spacer(), false));
        }
        if (profile?["binary_path"] != null)
            advanced.Add(HarnessField(id, profile, "binary_path", "set_binary_path", L("providers.harness.binary"), L("providers.harness.own_override")));
        if (profile?["launch_args"] != null)
            advanced.Add(HarnessField(id, profile, "launch_args", "set_launch_args", L("providers.launch_args"), L("providers.harness.own_override")));
        advanced.Add(EnvironmentEditor(id, kind, builtin, false, endpoint ? harness["endpoint"] : null, account: true).Padding(12, 10));
        panel.Add(HarnessGroup(L("providers.harness.advanced"), advanced));
        if (!builtin)
        {
            string key = endpoint ? "providers.harness.delete_endpoint" : "providers.harness.delete_account";
            panel.Add(HarnessDangerRow(L(key), L(key + "_body"), L("providers.harness.delete"), () =>
                _ = ConfirmSetting(L("providers.delete_confirm_title").Replace("%{name}", name), L(key + "_body"), key, () =>
                { Command("delete_profile", new() { ["profile_id"] = id }); back(); }, danger: true)));
        }
        return panel;
    }

    private static string HarnessDisplayName(string kind, string id, JsonNode? profile, JsonNode? snapshot)
    {
        string product = ProviderTitle(kind);
        string? name = ((string?)profile?["display_name"])?.Trim();
        if (string.IsNullOrEmpty(name) && string.Equals((string?)snapshot?["auth"]?["status"], "authenticated", StringComparison.OrdinalIgnoreCase))
            name = ((string?)snapshot?["auth"]?["email"])?.Split('@')[0].Trim();
        if (string.IsNullOrEmpty(name)) name = id == BuiltinProfile(kind) ? null : id;
        return name == null ? product : product + " (" + name + ")";
    }

    private Node HarnessEndpoint(string id, JsonNode endpoint)
    {
        var rows = new List<Node>();
        foreach (string type in new[] { "base_url", "key", "model" })
        {
            if ((string?)endpoint[type + "_env"] is not { Length: > 0 } variable) continue;
            bool secret = type == "key";
            string label = L("providers.third_party." + type);
            string Read()
            {
                if (secret) return "";
                var entry = Entries(Settings?["profiles"]?[id]?["env"]).LastOrDefault(e => (string?)e["name"] == variable);
                return (bool?)entry?["sensitive"] == true ? "" : (string?)entry?["value"] ?? "";
            }
            bool Stored()
            {
                _ = SettingsRevision;
                return Entries(Providers?["secret_names"]?[id]).Any(n => n.ToString() == variable);
            }
            Task<JsonNode?> SetKey(string? key) => SendCommand("set_profile_secret",
                new() { ["profile_id"] = id, ["name"] = variable, ["value"] = key });
            async Task Save(string text)
            {
                var current = Settings?["profiles"]?[id];
                if (current == null) return;
                string? next = OptionalValue(text);
                if (secret && next == null) return;
                var previous = Entries(current["env"]).LastOrDefault(e => (string?)e["name"] == variable);
                if (secret && (bool?)previous?["sensitive"] == true)
                {
                    await SetKey(next);
                    return;
                }
                if ((bool?)endpoint["field_updates"] == true)
                {
                    var edit = new JsonObject { ["field"] = type, ["text"] = secret ? null : next };
                    var saved = await SendCommand("update_profile_settings", new() { ["profile_id"] = id,
                        ["patch"] = new JsonObject { ["kind"] = "set_endpoint_field", ["value"] = edit } }).ConfigureAwait(false);
                    if (secret && saved != null) await SetKey(next).ConfigureAwait(false);
                    return;
                }
                await SaveLegacy(current, (string?)previous?["value"], next);
            }
            async Task SaveLegacy(JsonNode current, string? previous, string? next)
            {
                var entries = current["env"]?.DeepClone() as JsonArray ?? new();
                JsonArray? choices = null;
                if (type == "model")
                {
                    var models = Entries(current["custom_models"]).Select(m => m.ToString())
                        .Where(m => m != previous).ToList();
                    if (next != null && !models.Contains(next)) models.Add(next);
                    choices = ToStringArray(models);
                }
                foreach (var old in Entries(entries).Where(e => (string?)e["name"] == variable).ToArray()) entries.Remove(old);
                if (next != null) entries.Add((JsonNode)new JsonObject { ["name"] = variable, ["value"] = secret ? "" : next, ["sensitive"] = secret });
                if (await SendCommand("update_profile_settings", new() { ["profile_id"] = id, ["patch"] = new JsonObject
                    { ["kind"] = "set_env", ["value"] = entries } }).ConfigureAwait(false) == null) return;
                if (secret) await SetKey(next).ConfigureAwait(false);
                if (choices != null) ProfilePatch(id, "set_custom_models", choices);
            }
            var input = HarnessInput(Read(), "", label, text => _ = Save(text), secret, clearOnCommit: secret, read: secret ? null : Read);
            Node control = input;
            if (secret)
            {
                Effect.Start(() => input.Placeholder(L(Stored() ? "providers.harness.key_saved" : "providers.third_party.key_hint")));
                var remove = Show(Stored, () => Design.IconButton("trash-2", L("providers.harness.remove_key"), () =>
                    _ = ConfirmSetting(L("providers.harness.remove_key"), L("providers.harness.remove_key_body"),
                        "controls.delete", () => _ = SetKey(null), danger: true), 14, Design.Compact ? 44 : 30));
                control = Row(input.MinWidth(0).Grow(), remove).Gap(6).AlignItems(Align.Center);
            }
            rows.Add(HarnessRow(label, variable, control));
        }
        return HarnessGroup(L("providers.harness.endpoint"), rows);
    }

    private Node? HarnessSignIn(string kind, string id, JsonNode harness, JsonNode? snapshot)
    {
        string auth = ((string?)snapshot?["auth"]?["status"] ?? "unknown").ToLowerInvariant();
        if (auth == "unknown" && (bool?)snapshot?["installed"] == true && (bool?)snapshot["checking"] != true) return null;
        var defaults = Settings?["providers"]?[ProviderKey(kind)];
        var own = id == BuiltinProfile(kind) ? defaults : Settings?["profiles"]?[id];
        bool manages = (bool?)harness["account_login"] == true && SupportsUsage(kind, harness["endpoint"], defaults, own);
        var args = new JsonObject { ["profile_id"] = id };
        var rows = new List<Node>();
        if (auth == "authenticated")
        {
            string? email = (string?)snapshot?["auth"]?["email"];
            var revealed = new Signal<bool>(false);
            var title = Row().AlignItems(Align.Center).Gap(8);
            if (email == null) title.Add(SettingsBodyText(L("providers.status.authenticated")));
            else title.Add(Dynamic(() => HarnessButton(revealed.Value ? email : MaskAccountEmail(email), () => revealed.Value = !revealed.Value)));
            if ((string?)snapshot?["auth"]?["label"] is { Length: > 0 } label) title.Add(SettingsDetailText(label).Padding(6, 2).Background(Design.Secondary).CornerRadius(4));
            var account = Column(title).Grow().Gap(2).AlignItems(Align.Start);
            if (!manages && (string?)harness["sign_in_command"] is {} command)
                account.Add(SettingsDetailText(L("providers.harness.switch_account").Replace("%{command}", command)));
            var row = Row(account).Padding(12, 10).AlignItems(Align.Center).Gap(8);
            if (manages) row.Add(HarnessButton(L("providers.login.sign_out"), () =>
                _ = ConfirmSetting(L("providers.login.sign_out_confirm_title").Replace("%{name}", ProviderTitle(kind)),
                    L("providers.login.sign_out_confirm_body"), "providers.login.sign_out",
                    () => Command("logout_provider", args.DeepClone().AsObject()), danger: true)));
            rows.Add(row);
        }
        else
        {
            var caption = Column(Text(L("providers.harness.signed_out")).FontSize(14).LineHeight(20), HarnessSecondary(manages ? L("providers.harness.sign_in_help")
                : snapshot?["status"] != null && (bool?)snapshot["checking"] != true ? HarnessDiagnostic(harness, snapshot) : L("providers.status.checking"))).Grow().Gap(2).AlignItems(Align.Stretch);
            var row = Row(caption).AlignItems(Align.Center).Gap(8).Padding(12, 10);
            if (manages) row.Add(HarnessPrimary(L("providers.login.sign_in"), () => _ = HarnessLogin(kind, id, (string?)Settings?["profiles"]?[id]?["display_name"] ?? ProviderTitle(kind), true)));
            rows.Add(row);
        }
        return HarnessGroup(L("providers.harness.account"), rows);
    }
}
