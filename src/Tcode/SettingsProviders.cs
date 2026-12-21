using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial string? SelectedProfile { get; set; }
    [State] private partial string RegistrySearch { get; set; } = "";
    [State] private partial bool ShowRegistry { get; set; }

    private static string ProviderKey(string kind) => kind switch
    {
        "claude_code" => "claude", "open_code" => "opencode", _ => kind
    };

    private static string BuiltinProfile(string kind) => kind switch
    {
        "cursor" or "grok" or "antigravity" => "native:" + kind, _ => ProviderKey(kind)
    };

    internal static string ProviderTitle(string kind) => kind switch
    {
        "claude_code" => "Claude Code", "open_code" => "OpenCode", "codex" => "Codex",
        "cursor" => "Cursor", "grok" => "Grok", "antigravity" => "Antigravity", "acp" => "ACP", _ => kind
    };

    private static IEnumerable<KeyValuePair<string, JsonNode?>> Fields(JsonNode? node) =>
        node is JsonObject obj ? obj : [];

    private Node ProviderSettings() => Column(
        Row(SettingsCaption(L("settings.providers_section")).Grow(),
            DataSettings(() => (long?)Providers?["providers_checked_at"] is {} seconds
                ? [Text(L("providers.checked").Replace("%{when}", TimeLabel(seconds))).FontSize(12).Color(Design.Muted)] : []),
            Row(Design.Icon("plus", 12), Text(L("providers.acp.add_agent")).FontSize(Design.Compact ? 16 : 14)).AlignItems(Align.Center)
                .Gap(4).Height(20).Padding(6, 0).Border(1, Design.Border).CornerRadius(10)
                .Clickable(async () => await OpenMarketplace()).AccessibleName(L("providers.acp.add_agent")),
            Design.IconButton("rotate-ccw", L("providers.refresh"), () =>
                { Command("refresh_provider_status"); Command("check_provider_versions"); }, 12, 20))
            .AlignItems(Align.Center).Gap(8).Padding(0, 0, 0, 7),
        DataSettings(() => Providers?["update_run"] is { } run ? new Node[]
        {
            Text(new RuntimeText(locale).Update("provider_update_progress", run.AsObject(), out _)).Wrap(),
            Button(L("settings.cancel"), () => Command("cancel_provider_update")).Enabled(!ToolBool(run, "stopping"))
        } : []),
        ApplicationUpdates(),
        SettingsCard(ProviderList()),
        SettingGroup("settings.updates_section", SettingSwitch("settings.provider_updates.title",
            "provider_update_checks_disabled", "provider_update_checks_disabled", inverse: true)).Padding(0, 32, 0, 0)
    ).AlignItems(Align.Stretch).Gap(0);

    private JsonNode? HarnessDescriptor(string kind, string id) => Entries(Providers?["harnesses"]).FirstOrDefault(h =>
        kind == "acp" ? (string?)h["acp_agent_id"] == id : (string?)h["provider"] == kind);

    private Node ProviderList()
    {
        IEnumerable<(string Kind, string Id, bool First)> Items()
        {
            _ = SettingsRevision;
            bool first = true;
            foreach (var harness in Entries(Providers?["harnesses"]))
            {
                if ((string?)harness["provider"] is not { } kind || kind == "acp") continue;
                yield return (kind, BuiltinProfile(kind), first);
                first = false;
            }
            foreach (var (id, value) in Fields(Settings?["acp_agents"]))
            {
                if (value == null) continue;
                yield return ("acp", id, first);
                first = false;
            }
        }
        return Column(For(Items, item => item, item =>
        {
            var row = item.Kind == "acp" ? AcpListRow(item.Id) :
                ProfileCard(item.Kind, item.Id, HarnessDescriptor(item.Kind, item.Id)!, builtin: true);
            return item.First ? row : Column(SettingsDivider(), row).AlignItems(Align.Stretch);
        })).AlignItems(Align.Stretch);
    }

    private Node AcpListRow(string id)
    {
        JsonNode? Agent() => Settings?["acp_agents"]?[id];
        string Name() => (string?)Agent()?["name"] ?? id;
        bool Enabled() => (bool?)Agent()?["enabled"] ?? true;
        JsonNode? Descriptor() => HarnessDescriptor("acp", id);
        var content = HarnessLive(() => [Agent(), Descriptor()], () =>
        {
            var heading = Row(Text(Name()).FontSize(16).LineHeight(24).FontWeight(500)).AlignItems(Align.Center).Gap(8);
            if ((string?)Agent()?["version"] is { Length: > 0 } version)
                heading.Add(Text("v" + version.TrimStart('v')).Font(Design.Mono).FontSize(12).Color(Design.Muted));
            var labels = Column(heading, SettingsDetailText(Enabled() ? "ACP" : L("providers.status.disabled")))
                .Grow().Gap(2).AlignItems(Align.Stretch);
            var view = Row(Design.Icon("box", 14), labels).Grow().Gap(12).AlignItems(Align.Center);
            if (Descriptor()?["registry_update"] != null) view.Add(Design.Icon("download", 14).Foreground(Design.Blue));
            return view;
        });
        return HarnessActionRow(content, Name, Enabled, value => Command("update_acp_agent", new()
            { ["id"] = id, ["patch"] = new JsonObject { ["kind"] = "set_enabled", ["enabled"] = value } }),
            () => { if (Descriptor() is { } descriptor) OpenHarness("acp", id, descriptor); }, () => Descriptor() != null);
    }

    private Node HarnessActionRow(Node contents, Func<string> name, Func<bool> isOn, Action<bool> set, Action configure, Func<bool>? available = null)
    {
        var open = Row(contents.Grow()).Grow().AlignItems(Align.Center).Focusable()
            .Role(Fuju.Accessibility.SemanticRole.Button).Clickable(configure);
        if (available != null) open.Enabled(() => { _ = SettingsRevision; return available(); });
        var toggle = SettingToggle(name(), () => { _ = SettingsRevision; return isOn(); }, set);
        Effect.Start(() =>
        {
            _ = SettingsRevision;
            string caption = name();
            open.AccessibleName(L("providers.configure").Replace("%{name}", caption));
            toggle.AccessibleName(caption);
        });
        return Row(open, toggle).AlignItems(Align.Center).Gap(12).MinHeight(44).Padding(12, 10);
    }

    private void ProfilePatch(string id, string kind, JsonNode? value) =>
        Command("update_profile_settings", new()
        {
            ["profile_id"] = id, ["patch"] = new JsonObject { ["kind"] = kind, ["value"] = value }
        });

    private Node ProfileCard(string kind, string id, JsonNode harness, bool builtin, bool overview = true, Action? select = null)
    {
        JsonNode? Profile() => builtin ? Settings?["providers"]?[ProviderKey(kind)] : Settings?["profiles"]?[id];
        string Name() => (string?)Profile()?["display_name"] ?? (builtin ? ProviderTitle(kind) : id);
        bool Enabled() => ((bool?)Profile()?["enabled"] ?? true) || overview && Fields(Settings?["profiles"]).Any(p =>
            (string?)p.Value?["kind"] == kind && ((bool?)p.Value?["enabled"] ?? true));
        var contents = HarnessLive(() => [Profile(), HarnessDescriptor(kind, id), overview ? Settings?["profiles"] : null,
            Providers?["provider_snapshots"]?[id], Providers?["provider_versions"]?[kind]], () =>
                ProfileCardContent(kind, id, Profile(), HarnessDescriptor(kind, id) ?? harness, builtin, overview));
        return HarnessActionRow(contents, Name, Enabled,
            value => ProfilePatch(id, builtin && overview ? "set_harness_enabled" : "set_enabled", new JsonObject { ["enabled"] = value }),
            select ?? (() => OpenHarness(kind, id, HarnessDescriptor(kind, id) ?? harness)));
    }

    private Node ProfileCardContent(string kind, string id, JsonNode? profile, JsonNode harness, bool builtin, bool overview)
    {
        string name = profile?["display_name"]?.ToString() ?? (builtin ? ProviderTitle(kind) : id);
        JsonNode? snapshot = Providers?["provider_snapshots"]?[id];
        var heading = Row(Text(name).FontSize(overview ? 16 : 14).LineHeight(overview ? 24 : 20)
            .FontWeight(overview ? 500 : 400).Color(Design.Ink)).Gap(8).AlignItems(Align.Center);
        if (!overview && builtin) heading.Add(Text(L("providers.harness.default")).FontSize(12).Color(Design.Ink).Padding(8, 0).Background(Design.Secondary).CornerRadius(4));
        var endpoint = overview || builtin ? null : EndpointSummary(harness["endpoint"], profile);
        if (endpoint != null)
            heading.Add(Text(L("providers.harness.endpoint_profile")).FontSize(12).Foreground(Design.Blue)
                .Background(() => window.Theme.Get(Design.Blue).WithAlpha(.12f)).Padding(8, 0).CornerRadius(4));
        var versions = Providers?["provider_versions"]?[kind];
        if (overview && ((string?)snapshot?["version"] ?? (string?)versions?["installed"]) is { Length: > 0 } version)
            heading.Add(Text("v" + version.TrimStart('v')).Font(Design.Mono).FontSize(12).Color(Design.Muted));
        var title = Column(heading).AlignItems(Align.Stretch).Gap(2);
        var accounts = overview ? Fields(Settings?["profiles"]).Where(p => (string?)p.Value?["kind"] == kind).ToArray() : [];
        bool enabled = ((bool?)profile?["enabled"] ?? true) || accounts.Any(p => (bool?)p.Value?["enabled"] ?? true);
        bool ready = (bool?)snapshot?["checking"] != true && snapshot?["status"] != null;
        string? detail = endpoint ?? AccountSummary(snapshot);
        if (overview)
        {
            detail = !ready ? L("providers.status.checking") : !enabled ? L("providers.status.disabled")
                : accounts.Length > 0 ? L("providers.harness.profile_count").Replace("%{count}", (accounts.Length + 1).ToString())
                : string.Equals((string?)snapshot?["auth"]?["status"], "authenticated", StringComparison.OrdinalIgnoreCase)
                    ? (string?)snapshot?["auth"]?["label"] : null;
        }
        if (detail is { Length: > 0 } who)
            title.Add(Text(who).FontSize(12).LineHeight(16).Color(Design.Muted));
        string? badge = !ready ? null : (bool?)snapshot?["installed"] != true ? "providers.harness.not_installed" :
            (string?)snapshot?["diagnostic"] switch
            {
                "FailedCli" or "failed_cli" => "providers.harness.failed",
                "Unauthenticated" or "unauthenticated" => "providers.harness.signed_out",
                "MissingApiKey" or "missing_api_key" or "IndeterminateAuth" or "indeterminate_auth" or
                    "SharedCredentials" or "shared_credentials" => "providers.status.needs_attention",
                _ when snapshot?["supported_from"] != null => "providers.harness.outdated",
                _ => null
            };
        var glyph = Design.Icon(HarnessMark(kind), overview ? 14 : 16);
        if (overview && kind == "claude_code") glyph.Foreground(Color.Hex(BuiltinHarnessColor(kind)));
        else if (!overview)
        {
            uint color = AccountColor(kind, id, profile, builtin);
            if (color != 0) glyph.Foreground(Color.Hex(color));
        }
        var open = Row(glyph, title.Grow()).AlignItems(Align.Center).Gap(12).Grow();
        if (overview && badge != null)
        {
            var tone = badge is "providers.harness.not_installed" or "providers.harness.failed" ? Design.Negative : Design.Warning;
            open.Add(Text(L(badge)).FontSize(12).Color(tone).Padding(6, 2).CornerRadius(6)
                .Background(() => window.Theme.Get(tone).WithAlpha(.12f)));
        }
        if (!overview && endpoint == null && (bool?)harness["account_login"] == true && (bool?)snapshot?["installed"] == true
            && string.Equals((string?)snapshot["auth"]?["status"], "unauthenticated", StringComparison.OrdinalIgnoreCase))
            open.Add(Button(L("providers.login.sign_in"), () => _ = HarnessLogin(kind, id, name, true)).Height(24));
        if (overview && ToolBool(versions, "update_available"))
            open.Add(Design.Icon("download", 14).Foreground(Design.Blue).ToolTip(L("providers.update_title")));
        return open;
    }

    private Node MissingHarness(string id, JsonNode? profile, JsonNode harness, string binary)
    {
        var path = TextField((string?)profile?["binary_path"] ?? "").Placeholder(L("providers.harness.binary_path"))
            .AccessibleName(L("providers.harness.binary_path")).ClearButton(false).Width(118).Height(32);
        var missing = Column(Text(L("providers.harness.not_found").Replace("%{binary}", binary)).Wrap().FontSize(14))
            .AlignItems(Align.Stretch).Gap(12);
        if ((string?)harness["install_command"] is {} install)
        {
            missing.Add(Text(L("providers.harness.install")).Color(Design.Muted).FontSize(12));
            missing.Add(Row(Text(install).Font(Design.Mono).FontSize(13).Wrap().Grow(),
                Design.IconButton("copy", L("chat.copy"), () =>
                { if (window.Clipboard != null) _ = window.Clipboard.SetTextAsync(install); }, 14, 24)).Gap(8).Padding(8, 0)
                .Background(Design.Secondary).CornerRadius(8));
            missing.Add(Text(L("providers.harness.install_help")).Wrap().FontSize(12).Color(Design.Muted));
        }
        var check = Button(L("providers.harness.recheck"), () =>
            {
                if (path.Text != ((string?)profile?["binary_path"] ?? "")) ProfilePatch(id, "set_binary_path", OptionalValue(path.Text));
                Command("refresh_provider_status");
            }).Height(26);
        var where = Text(L("providers.harness.elsewhere")).FontSize(14);
        var controls = Row(path, check).Gap(8).AlignItems(Align.Center);
        Node location = Design.Compact ? Column(where, controls).AlignItems(Align.Stretch).Gap(6)
            : Row(where.Grow(), controls).AlignItems(Align.Center);
        missing.Add(SettingsCard(location.Padding(12)));
        return missing;
    }

    private static string HarnessMark(string kind) => kind switch
    {
        "claude_code" => "claude", "codex" => "openai", "open_code" => "opencode",
        "cursor" or "grok" or "antigravity" or "pi" => kind, _ => "box"
    };

    private string TimeLabel(long seconds)
    {
        long elapsed = Math.Max(0, DateTimeOffset.UtcNow.ToUnixTimeSeconds() - HereSeconds(seconds));
        if (elapsed < 60) return L("time.just_now");
        var (unit, divisor) = elapsed switch
        {
            < 3600 => ("minutes", 60), < 86400 => ("hours", 3600), _ => ("days", 86400)
        };
        return L("time." + unit + "_ago").Replace("%{count}", (elapsed / divisor).ToString());
    }

    private Node EnvironmentEditor(string id, string kind, bool builtin, bool shared, JsonNode? endpoint = null, bool account = false)
    {
        bool acp = kind == "acp";
        string secretId = acp ? "acp:" + id : shared ? "harness:" + ProviderKey(kind) : id;
        string field = shared ? "shared_env" : "env";
        string label = L(endpoint == null ? "providers.env.title" : "providers.harness.other_env");
        JsonNode? Current() => acp ? Settings?["acp_agents"]?[id] : builtin ? Settings?["providers"]?[ProviderKey(kind)] : Settings?["profiles"]?[id];
        Task<JsonNode?> Save(JsonArray entries) => acp
            ? SendCommand("update_acp_agent", new() { ["id"] = id, ["patch"] = new JsonObject { ["kind"] = "set_env", ["env"] = entries } })
            : SendCommand("update_profile_settings", new() { ["profile_id"] = id, ["patch"] = new JsonObject
                { ["kind"] = shared ? "set_shared_env" : "set_env", ["value"] = entries } });
        async Task Edit(string? previous)
        {
            var original = Entries(Current()?[field]).FirstOrDefault(e => (string?)e["name"] == previous);
            var name = TextField(previous ?? "").Header(L("providers.env.name_placeholder"));
            var isSecret = new Signal<bool>((bool?)original?["sensitive"] ?? false);
            var raw = new Signal<string>((string?)original?["value"] ?? "");
            var body = Column(name, ToggleSwitch(L("providers.env.sensitive"), () => isSecret.Value, v => isSecret.Value = v),
                Dynamic(() => (isSecret.Value ? PasswordBox(() => raw.Value, v => raw.Value = v) : TextField(() => raw.Value, v => raw.Value = v))
                    .Header(L("providers.env.value_placeholder")))).Gap(6);
            if (!await Form(label, body) || OptionalValue(name.Text) is not { } key) return;
            if (isSecret.Value && raw.Value.Length == 0 &&
                ((bool?)original?["sensitive"] != true || previous != key)) return;
            var entries = Current()?[field]?.DeepClone() as JsonArray ?? new JsonArray();
            var existing = Entries(entries).FirstOrDefault(e => (string?)e["name"] == previous);
            if (Entries(entries).Any(e => (string?)e["name"] == key && !ReferenceEquals(e, existing))) return;
            var item = existing ?? new JsonObject();
            if (existing == null) entries.Add(item);
            item["name"] = key;
            bool sensitive = isSecret.Value;
            string value = raw.Value;
            item["sensitive"] = sensitive;
            item["value"] = sensitive ? "" : value;
            bool removePrevious = previous != null && (previous != key || !sensitive) && (bool?)original?["sensitive"] == true;
            if (await Save(entries).ConfigureAwait(false) == null) return;
            if (sensitive && value.Length > 0 && await SendCommand("set_profile_secret",
                new() { ["profile_id"] = secretId, ["name"] = key, ["value"] = value }).ConfigureAwait(false) == null) return;
            if (removePrevious)
                await SendCommand("set_profile_secret", new() { ["profile_id"] = secretId, ["name"] = previous, ["value"] = null }).ConfigureAwait(false);
        }
        var nodes = new List<Node> { Text(label).FontSize(Design.Compact ? 16 : 14) };
        if (shared || account) nodes.Add(Text(L(shared ? "providers.harness.all_accounts" : "providers.harness.this_account")).Color(Design.Muted).FontSize(Design.Compact ? 14 : 12));
        var visible = Entries(Current()?[field]).Where(item => endpoint == null || !new[] { "base_url_env", "model_env", "key_env" }.Any(k => (string?)endpoint[k] == (string?)item["name"])).ToArray();
        if (visible.Length == 0) nodes.Add(Text(L("providers.env.empty")).Color(Design.Muted).FontSize(12));
        var add = SubtleButton("+ " + L("providers.env.add"), async () => await Edit(null));
        add.Border(1, Design.Border).CornerRadius(10).FontSize(16).Height(22);
        nodes.Add(add.AlignSelf(Align.End));
        foreach (var item in visible)
        {
            string key = item["name"]!.ToString();
            nodes.Add(Row(Text(key).Grow(), Button(L("settings.auto_settle.edit"), async ct => await Edit(key)),
                Button(L("providers.env.remove"), async ct =>
                {
                    var entries = Current()?[field]?.DeepClone() as JsonArray;
                    var current = Entries(entries).FirstOrDefault(e => (string?)e["name"] == key);
                    if (current == null || entries == null) return;
                    entries.Remove(current);
                    var saved = await Save(entries).ConfigureAwait(false);
                    if (saved != null && (bool?)current["sensitive"] == true)
                        await SendCommand("set_profile_secret", new() { ["profile_id"] = secretId, ["name"] = key, ["value"] = null }).ConfigureAwait(false);
                })).Gap(6));
        }
        return Column(nodes.ToArray()).AlignItems(Align.Stretch).Gap(4);
    }

    private static bool SupportsUsage(string kind, JsonNode? endpoint, JsonNode? harnessSettings, JsonNode? profile)
    {
        if (endpoint == null) return false;
        var keys = new Dictionary<string, JsonNode>(StringComparer.Ordinal);
        foreach (var field in Entries(harnessSettings?["shared_env"]).Concat(Entries(profile?["env"])))
            if ((string?)field["name"] is {} name) keys[name] = field;
        string nativeUrl = kind switch { "claude_code" => "https://api.anthropic.com", "codex" => "https://api.openai.com/v1", _ => "" };
        foreach (var (name, field) in keys)
        {
            bool secret = (bool?)field["sensitive"] == true;
            string text = ((string?)field["value"] ?? "").Trim();
            if (!secret && text.Length == 0) continue;
            if (name == (string?)endpoint["key_env"] || kind == "claude_code" && name == "ANTHROPIC_AUTH_TOKEN" || kind == "codex" && name == "CODEX_API_KEY") return false;
            if (name == (string?)endpoint["base_url_env"] && (secret || !text.TrimEnd('/').Equals(nativeUrl, StringComparison.OrdinalIgnoreCase))) return false;
            bool alternateBackend = kind == "claude_code" && name is ("CLAUDE_CODE_USE_BEDROCK" or "CLAUDE_CODE_USE_VERTEX" or "CLAUDE_CODE_USE_FOUNDRY") || kind == "antigravity" && name == "AGY_ADC_AUTH";
            if (alternateBackend && text is not ("0" or "false")) return false;
        }
        return true;
    }

    private Node UsageSettings() => DataSettings(() =>
    {
        var profiles = new Dictionary<string, string>();
        foreach (var harness in Entries(Providers?["harnesses"]))
        {
            string kind = (string)harness["provider"]!;
            var builtin = Settings?["providers"]?[ProviderKey(kind)];
            if ((bool?)builtin?["enabled"] != false && SupportsUsage(kind, harness["endpoint"], builtin, builtin))
                profiles[BuiltinProfile(kind)] = kind;
            foreach (var profile in Fields(Settings?["profiles"]).Where(p => (string?)p.Value?["kind"] == kind && (bool?)p.Value?["enabled"] != false))
                if (SupportsUsage(kind, harness["endpoint"], builtin, profile.Value)) profiles[profile.Key] = kind;
        }
        var heading = Row(SettingsCaption(L("usage.section")).Padding(12, 0, 0, 0).Grow()).Height(20)
            .AlignItems(Align.Center).Gap(8);
        long updated = profiles.Keys.Select(id => (long?)Providers?["provider_usage"]?[id]?["fetched_at"] ?? 0).DefaultIfEmpty().Max();
        if (updated != 0) heading.Add(SettingsDetailText(L("usage.updated").Replace("%{when}", TimeLabel(updated))));
        var checking = Entries(Providers?["usage_checking"]).Select(it => it.ToString()).ToHashSet();
        heading.Add(Design.IconButton("rotate-ccw", L("usage.refresh"), () => Command("refresh_provider_usage"), 12, 20)
            .Enabled(() => profiles.Count > 0 && !profiles.Keys.Any(checking.Contains)));
        var cards = new List<Node> { heading };
        if (profiles.Count == 0)
            cards.Add(SettingsCard(SettingsDetailText(L("usage.no_profiles")).Padding(12, 10)));
        foreach (var (id, kind) in profiles)
        {
            var usage = Providers?["provider_usage"]?[id];
            var profile = Settings?["profiles"]?[id];
            bool builtin = id == BuiltinProfile(kind);
            string product = ProviderTitle(kind);
            string? qualifier = OptionalValue((string?)(builtin ? Settings?["providers"]?[ProviderKey(kind)] : profile)?["display_name"] ?? "")
                ?? (builtin ? null : id);
            var glyph = Design.Icon(HarnessMark(kind), 16);
            uint color = AccountColor(kind, id, profile, builtin);
            if (color != 0) glyph.Foreground(Color.Hex(color));
            var header = Row(glyph, SettingsBodyText(qualifier == null ? product : $"{product} ({qualifier})").Grow())
                .AlignItems(Align.Center).Gap(12).MinHeight(44).Padding(12, 10);
            if (OptionalValue((string?)usage?["plan"] ?? "") is { } plan)
                header.Add(Text(char.ToUpperInvariant(plan[0]) + plan[1..]).FontSize(12).LineHeight(16).Color(Design.Muted)
                    .FontWeight(500).Padding(8, 1).CornerRadius(6).Background(Design.Secondary));
            Node Divider() => SettingsDivider().Opacity(.6f);
            var rows = Column(header, Divider()).AlignItems(Align.Stretch);
            var windows = Entries(usage?["windows"]).ToArray();
            if (usage?["error"] is {} error)
            {
                rows.Add(Divider());
                rows.Add(Column(SettingsDetailText(L("usage.unavailable")), SettingsDetailText(error.ToString()))
                    .AlignItems(Align.Stretch).Padding(12, 10).Gap(8).MinHeight(44));
            }
            else if (windows.Length == 0)
            {
                rows.Add(Divider());
                rows.Add(SettingsDetailText(L(checking.Contains(id) ? "usage.checking" : "usage.no_data")).Padding(12, 10).MinHeight(44));
            }
            foreach (var entry in windows)
            {
                rows.Add(Divider());
                rows.Add(UsageWindowRow(entry));
            }
            cards.Add(SettingsCard(rows));
        }
        return cards;
    }, 12);

    private Node UsageWindowRow(JsonNode item, bool context = false)
    {
        double value = Math.Clamp((double?)item["used_percent"] ?? 0, 0, 100);
        string category = item["kind"] is JsonObject other ? L("usage.window.minutes").Replace("%{count}", other["other"]?["minutes"]?.ToString() ?? "")
            : L("usage.window." + (string?)item["kind"]);
        if ((string?)item["scope"] is { Length: > 0 } scope) category = L("usage.window.scoped").Replace("%{window}", category).Replace("%{scope}", scope);
        var labels = Column(Text(category).FontSize(12).LineHeight(16).FontWeight(500).Color(Design.Muted)).Gap(2).Grow();
        double? target = null;
        string? resets = null;
        if ((long?)item["resets_at"] is { } reset)
        {
            long seconds = Math.Max(0, HereSeconds(reset) - DateTimeOffset.UtcNow.ToUnixTimeSeconds());
            target = UsageTarget(item["kind"], seconds);
            long minutes = (seconds + 59) / 60, hours = (seconds + 3599) / 3600;
            string span = minutes >= 1440 ? L("time.span_days").Replace("%{days}", (hours / 24).ToString()).Replace("%{hours}", (hours % 24).ToString())
                : minutes >= 60 ? L("time.span_hours").Replace("%{hours}", (minutes / 60).ToString()).Replace("%{minutes}", (minutes % 60).ToString())
                : L("time.span_minutes").Replace("%{minutes}", minutes.ToString());
            resets = seconds == 0 ? L("usage.resets_now") : L("usage.resets_in").Replace("%{duration}", span);
            if (PaceLabel(value, target) is string pace) resets += " · " + L("usage.pace." + pace);
            if (!context) labels.Add(SettingsDetailText(resets));
        }
        var fill = value >= 90 ? Design.DangerFill : value >= 75 ? Design.WarningFill : Design.Blue;
        if (context)
        {
            Node Label(string text) => Text(text).FontSize(Design.Compact ? 14 : 12).LineHeight(Design.Compact ? 20 : 16).Color(Design.Muted);
            var row = Column(Row(Label(category).Grow(), Label($"{Math.Round(value, MidpointRounding.AwayFromZero)}%").Font(Design.Mono)),
                WithPace(ContextUsageBar(value, 4, fill), target)).Gap(2).AlignItems(Align.Stretch);
            if (resets != null) row.Add(Label(resets));
            return row;
        }
        var bar = Row().Height(6).AlignItems(Align.Stretch).Clip().CornerRadius(3)
            .Background(() => window.Theme.Get(fill).WithAlpha(.2f)).AccessibleName(category)
            .Role(Fuju.Accessibility.SemanticRole.ProgressIndicator).Semantics(s => s.Range(value, 0, 100));
        if (value > 0) bar.Add(Spacer().Grow((float)(value / 100)).Background(fill));
        if (value < 100) bar.Add(Spacer().Grow((float)(1 - value / 100)).Background(Color.Transparent));
        return Column(Row(labels, SettingsDetailText($"{Math.Round(value, MidpointRounding.AwayFromZero)}%").Font(Design.Mono))
                .AlignItems(Align.Start).Gap(12), WithPace(bar, target)).AlignItems(Align.Stretch).Padding(12, 10).Gap(8);
    }
}
