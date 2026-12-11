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

    private static string ProviderTitle(string kind) => kind switch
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
            Text($"{run["current"]}   {run["completed"]} / {run["total"]}"),
            Button(L("settings.cancel"), () => Command("cancel_provider_update"))
        } : []),
        SettingsCard(DataSettings(() =>
        {
            var rows = new List<Node>();
            foreach (var harness in Entries(Providers?["harnesses"]))
            {
                string kind = harness["provider"]!.ToString();
                if (kind == "acp") continue;
                string key = ProviderKey(kind);
                string id = BuiltinProfile(kind);
                if (rows.Count > 0) rows.Add(SettingsDivider());
                rows.Add(ProfileCard(kind, id, Settings?["providers"]?[key], harness, builtin: true));
            }
            foreach (var acp in Fields(Settings?["acp_agents"]))
            {
                if (acp.Value is not { } item) continue;
                string id = acp.Key;
                string name = item["name"]?.ToString() ?? id;
                if (rows.Count > 0) rows.Add(SettingsDivider());
                rows.Add(Row(ToggleSwitch(name, () => item["enabled"]?.GetValue<bool>() ?? true, value =>
                    Command("update_acp_agent", new() { ["id"] = id, ["patch"] = new JsonObject
                        { ["kind"] = "set_enabled", ["enabled"] = value } })).Grow(),
                    Button(L("providers.acp.remove"), async ct => await ConfirmSetting(L("providers.acp.remove"),
                        name, "providers.acp.remove", () => Command("remove_acp_agent", new() { ["id"] = id })))).Gap(8));
            }
            return rows;
        })),
        SettingGroup("settings.updates_section", SettingSwitch("settings.provider_updates.title",
            "provider_update_checks_disabled", "provider_update_checks_disabled", inverse: true)).Padding(0, 32, 0, 0)
    ).AlignItems(Align.Stretch).Gap(0);

    private async Task OpenMarketplace()
    {
        if (ShowRegistry) return;
        ShowRegistry = true;
        RegistrySearch = "";
        Command("refresh_acp_registry");
        await SettingsDialog(L("providers.acp.add_agent"), done =>
            {
                var custom = new Signal<bool>(false);
                Node Home() => Column(
                    TextField(() => RegistrySearch, v => RegistrySearch = v).Placeholder(L("providers.acp.search"))
                        .AccessibleName(L("providers.acp.search")).AlignSelf(Align.Stretch).Height(32),
                    ScrollView(DataSettings(() =>
                    {
                        var items = Entries(Providers?["acp_marketplace_items"]).Where(item =>
                            new[] { "name", "id", "description" }.Any(field => item[field]?.ToString()
                                .Contains(RegistrySearch.Trim(), StringComparison.CurrentCultureIgnoreCase) == true)).ToList();
                        if (items.Count == 0)
                        {
                            string key = RegistrySearch.Length > 0 ? "providers.acp.no_matches" :
                                (bool?)Providers?["acp_registry_loaded"] == true ? "providers.acp.empty" : "providers.acp.loading";
                            return [Text(L(key)).FontSize(12).Color(Design.Muted).Padding(12)];
                        }
                        return items.Select(item => AcpMarketplaceRow(item, L, (type, id) => Command(type, new() { ["id"] = id })));
                    })).AlignSelf(Align.Stretch).Background(Design.Secondary).CornerRadius(10).Clip().Height(Math.Max(54, Math.Min(456, window.Size.Height - 118) - 92)),
                    Row(Design.Icon("plus", 14), Text(L("providers.acp.custom")).FontSize(14)).Gap(8).Height(36)
                        .AlignItems(Align.Center).AccessibleName(L("providers.acp.custom")).Clickable(() => custom.Value = true))
                    .AlignItems(Align.Stretch).Gap(12);
                Node Custom()
                {
                    var name = TextField().Placeholder(L("providers.acp.name_placeholder"));
                    var binary = TextField().Placeholder("node");
                    var args = TextArea().Placeholder("/path/to/agent.js --acp");
                    return Column(SubtleButton(L("settings.back"), () => custom.Value = false).AlignSelf(Align.Start),
                        Text(L("providers.acp.custom")).FontSize(16).FontWeight(500), Text(L("providers.acp.custom_help")).Wrap().Color(Design.Muted),
                        name, binary, args,
                        Row(SubtleButton(L("settings.cancel"), () => done(false)), AccentButton(L("providers.acp.add"), () =>
                        {
                            if (OptionalValue(name.Text) is not { } title || OptionalValue(binary.Text) is not { } command) return;
                            Command("add_custom_acp_agent", new() { ["name"] = title, ["command"] = command, ["args"] = Lines(args.Text) });
                            done(true);
                        })).Justify(Justify.End).Gap(6)).AlignItems(Align.Stretch).Gap(10);
                }
                return Column(Dynamic(() => custom.Value ? Custom() : Home()).Grow()).AlignItems(Align.Stretch).Height(Math.Min(456, Math.Max(120, window.Size.Height - 118)));
            }, wide: true);
        ShowRegistry = false;
    }

    internal static Node AcpMarketplaceRow(JsonNode item, Func<string, string> label, Action<string, string> send)
    {
        string id = (string)item["id"]!;
        bool installing = (bool?)item["installing"] == true;
        bool installed = (bool?)item["installed"] == true;
        string action = label(installing ? "providers.acp.cancel_install" : installed ? "providers.acp.installed" : "providers.acp.install");
        string version = (string?)item["version"] ?? "";
        Node status = installing || (!installed && (bool?)item["supported"] == true)
            ? Button(action, () => send(installing ? "cancel_acp_install" : "install_acp_agent", id))
                .FontSize(12).MinHeight(22).Height(24).CornerRadius(10)
            : Text(label(installed ? "providers.acp.installed" : "providers.acp.unsupported")).Color(Design.Muted).FontSize(12);
        var heading = Wrap(Text((string?)item["name"] ?? id).FontSize(16).FontWeight(500).Color(Design.Ink)).Gap(8);
        if (version.Length > 0) heading.Add(Text("v" + version.TrimStart('v')).Font(Design.Mono).FontSize(12).Color(Design.Muted));
        return Row(Design.Icon("box", 16),
            Column(heading, Text((string?)item["description"] ?? "").Color(Design.Muted).FontSize(12).Wrap())
                .AlignItems(Align.Stretch).Gap(2).Grow(), status)
            .AlignItems(Align.Start).Gap(12).Padding(12, 10, 12, 10).MinHeight(44)
            .Hover(style => style.Background(Design.Hover));
    }

    private static JsonArray Lines(string text) => new(text.Split('\n', StringSplitOptions.RemoveEmptyEntries)
        .Select(value => (JsonNode?)JsonValue.Create(value.TrimEnd('\r'))).ToArray());

    private void ProfilePatch(string id, string kind, JsonNode? value) =>
        Command("update_profile_settings", new()
        {
            ["profile_id"] = id, ["patch"] = new JsonObject { ["kind"] = kind, ["value"] = value }
        });

    private Node ProfileCard(string kind, string id, JsonNode? profile, JsonNode harness, bool builtin, bool overview = true)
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
            open.Add(Button(L("providers.login.sign_in"), () => Command("start_provider_login", new() { ["profile_id"] = id })).Height(24));
        Action close = () => SettingsNested = null;
        open.Clickable(() => OpenProfile()).AccessibleName(L("providers.configure").Replace("%{name}", name));
        if (overview && ToolBool(versions, "update_available"))
            open.Add(Design.Icon("download", 14).Foreground(Design.Blue).ToolTip(L("providers.update_title")));
        var toggle = SettingToggle(name, () => enabled, selected =>
            ProfilePatch(id, builtin && overview ? "set_harness_enabled" : "set_enabled", new JsonObject { ["enabled"] = selected }));
        var row = Row(open, toggle).AlignItems(Align.Center).Gap(12).MinHeight(44).Padding(12, 10);
        void OpenProfile()
        {
            SelectedProfile = id;
            if (Design.Compact)
            {
                SettingsNestedTitle = name;
                SettingsNested = FreshDetails;
            }
            else _ = OpenDialog();
        }
        async Task OpenDialog()
        {
            Node Header() => Dynamic(() =>
            {
                _ = SettingsRevision;
                var current = Providers?["provider_snapshots"]?[id];
                var label = Row(Text(name).FontSize(16).LineHeight(24).FontWeight(500)).AlignItems(Align.Center).Gap(8);
                if (overview && (string?)current?["version"] is { Length: > 0 } version)
                    label.Add(Text("v" + version.TrimStart('v')).Font(Design.Mono).FontSize(12).LineHeight(16).Color(Design.Muted));
                var labels = Column(label).AlignItems(Align.Stretch).Gap(2).Grow();
                if (overview && (string?)(harness["launch_summary"] ?? current?["binary"]) is { Length: > 0 } path)
                    labels.Add(Text(path).Font(Design.Mono).FontSize(12).LineHeight(16).Color(Design.Muted).MaxLines(1));
                var header = Row(Design.Icon(HarnessMark(kind), 16), labels).AlignItems(Align.Center).Gap(12);
                if (overview) header.Add(Design.IconButton("rotate-ccw", L("providers.harness.recheck"),
                    () => { Command("refresh_provider_status"); Command("check_provider_versions"); }, 14, 26));
                return header;
            });
            await SettingsDialog(name, done =>
            {
                close = () => done(false);
                return Dynamic(() =>
                {
                    _ = SettingsRevision;
                    var details = FreshDetails();
                    return (bool?)Providers?["provider_snapshots"]?[id]?["installed"] == false && window.Size.Height >= 430
                        ? details : ScrollView(details).MaxHeight(Math.Max(120, window.Size.Height * .88f - (overview ? 86 : 64)));
                });
            }, wide: true, titleContent: Header);
            SelectedProfile = null;
        }
        Node FreshDetails() => DataSettings(() =>
        {
            profile = builtin ? Settings?["providers"]?[ProviderKey(kind)] : Settings?["profiles"]?[id];
            snapshot = Providers?["provider_snapshots"]?[id];
            return [Details()];
        });
        Node Details()
        {
            if ((bool?)snapshot?["installed"] == false && (bool?)snapshot?["checking"] != true &&
                snapshot?["status"] != null && builtin && (string?)harness["binary_name"] is {} binary)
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
            if (builtin && overview && (bool?)harness["account_login"] == true && snapshot != null)
                return HarnessOverview(kind, id, profile, harness, snapshot, close);
            var details = new List<Node>();
            if (builtin && overview)
            {
                var accounts = Fields(Settings?["profiles"]).Where(p => (string?)p.Value?["kind"] == kind)
                    .Select(p => ProfileCard(kind, p.Key, p.Value, harness, false)).ToArray();
                if (accounts.Length > 0) details.Add(SettingGroup("providers.harness.accounts", accounts));
            }
            if (builtin && Providers?["provider_versions"]?[kind] is { } versionState)
            {
                if ((bool?)versionState["update_available"] == true && (bool?)versionState["update_requires_terminal"] != true)
                    details.Add(Button(L("providers.update_now") + " " + versionState["latest"], () =>
                        Command("update_providers", new() { ["providers"] = ToStringArray([kind]) })));
                else if ((string?)versionState["update_command"] is { } manual && (bool?)versionState["update_available"] == true)
                    details.Add(TextField(manual).ReadOnly(true).Header(L("providers.update_now")));
            }
            if (snapshot?["version"] is { } version) details.Add(Text(version.ToString()));
            if (snapshot?["message"] is { } message) details.Add(Text(message.ToString()).Wrap());
            void Input(string label, string key, string patch) => details.Add(Button(L(label), async ct =>
                await EditValue(L(label), profile?[key]?.ToString() ?? "", v => ProfilePatch(id, patch, OptionalValue(v)))));
            Input("providers.harness.name", "display_name", "set_display_name");
            Input("providers.harness.binary_path", "binary_path", "set_binary_path");
            if (builtin && harness["home_path"]?.GetValue<bool>() == true)
                Input("providers.harness.config_dir", "home_path", "set_home_path");
            if (harness["launch_args"]?.GetValue<bool>() == true)
                Input("providers.launch_args", "launch_args", "set_launch_args");
            details.Add(EnvironmentEditor(id, kind, builtin, shared: false));
            if (builtin && harness["account_login"]?.GetValue<bool>() == true)
                details.Add(EnvironmentEditor(id, kind, builtin, shared: true));
            Input("providers.accent", "accent_color", "set_accent_color");
            details.Add(Button(L("providers.models.title"), async ct =>
            {
                var models = TextArea(string.Join("\n", Entries(profile?["custom_models"]).Select(n => n.ToString())))
                    .Header(L("providers.models.title"));
                if (await Form(L("providers.models.title"), models))
                    ProfilePatch(id, "set_custom_models", Lines(models.Text));
            }));
            if (builtin && harness["permission"]?["options"] is JsonArray modes)
                details.Add(ComboBox(() => profile?["default_permission"]?.ToString() ?? harness["permission"]?["recommended"]?.ToString(),
                    value => ProfilePatch(id, "set_default_permission", value),
                    () => Entries(modes).Select(m => m["value"]?.ToString() ?? ""), v => v,
                    v => Entries(modes).FirstOrDefault(m => m["value"]?.ToString() == v)?["label"]?.ToString() ?? v)
                    .AccessibleName(L("providers.harness.default_permission")));
            if (harness["account_login"]?.GetValue<bool>() == true)
            {
                var args = new JsonObject { ["profile_id"] = id };
                details.Add(Row(Button(L("providers.login.sign_in"), () => Command("start_provider_login", args.DeepClone().AsObject())),
                    Button(L("providers.login.sign_out"), async ct =>
                        await ConfirmSetting(L("providers.login.sign_out_confirm_title").Replace("%{name}", name),
                            L("providers.login.sign_out_confirm_body"), "providers.login.sign_out",
                            () => Command("logout_provider", args.DeepClone().AsObject())))).Gap(8));
                if (snapshot?["login"] is { } login)
                {
                    if (Uri.TryCreate((string?)login["content"]?["url"], UriKind.Absolute, out var link) && link.Scheme is "http" or "https")
                        details.Add(Button(L("providers.login.open_browser"), async ct => { await UriLauncher.Open(link); }));
                    foreach (var field in new[] { "url", "code", "message" })
                        if (login["content"]?[field] is { } value) details.Add(TextField(value.ToString()).ReadOnly(true));
                    if (login["type"]?.ToString() == "awaiting_code")
                        details.Add(Button(L("providers.login.code"), async ct => await EditValue(L("providers.login.code"), "", code =>
                            Command("submit_provider_login_code", new() { ["profile_id"] = id, ["code"] = code }), secret: true)));
                    details.Add(Button(L("settings.cancel"), () => Command("cancel_provider_login", args.DeepClone().AsObject())));
                }
            }
            if (builtin && harness["mcp_servers"]?.GetValue<bool>() == true)
                details.Add(Button(L("providers.harness.native_mcp"), async ct =>
                {
                    var response = await Query("native_mcp_servers", new() { ["profile_id"] = id });
                    if (response == null) return;
                    var entries = Entries(response["content"]).Select(e => Text(
                        (string?)e["name"] ?? e.ToString()).Wrap()).ToArray();
                    await Dialog.Show(this, new ContentDialog { Title = L("providers.harness.native_mcp"),
                        Content = () => entries.Length == 0 ? Text(L("providers.harness.native_mcp_empty")) :
                            ScrollView(Column(entries).Gap(6)).Height(220), CloseButtonText = L("spaces.done") });
                }));
            if (builtin && harness["account_login"]?.GetValue<bool>() == true)
                details.Add(Button(L("providers.harness.add_account"), async ct => await NewProfile(kind, endpoint: false)));
            if (builtin && harness["endpoint"]?["profiles"]?.GetValue<bool>() == true)
                details.Add(Button(L("providers.harness.add_endpoint"), async ct => await NewProfile(kind, endpoint: true)));
            if (!builtin)
                details.Add(Button(L("providers.harness.delete"), async ct => await ConfirmSetting(
                    L("providers.delete_confirm_title").Replace("%{name}", name), L("providers.harness.delete_account_body"),
                    "providers.harness.delete", () => Command("delete_profile", new() { ["profile_id"] = id }))));
            return Column(details.ToArray()).AlignItems(Align.Stretch).Gap(8).Padding(8);
        }
        return row;

    }

    private static string HarnessMark(string kind) => kind switch
    {
        "claude_code" => "claude", "codex" => "openai", "open_code" => "opencode",
        "cursor" or "grok" or "antigravity" or "pi" => kind, _ => "box"
    };

    private string TimeLabel(long seconds)
    {
        long elapsed = Math.Max(0, DateTimeOffset.UtcNow.ToUnixTimeSeconds() - seconds);
        return elapsed < 60 ? L("time.just_now") : L(elapsed < 3600 ? "time.minutes_ago" : "time.hours_ago")
            .Replace("%{count}", (elapsed < 3600 ? elapsed / 60 : elapsed / 3600).ToString());
    }

    private Node EnvironmentEditor(string id, string kind, bool builtin, bool shared)
    {
        string secretId = shared ? "harness:" + ProviderKey(kind) : id;
        string field = shared ? "shared_env" : "env";
        string label = L("providers.env.title");
        JsonNode? Current() => builtin ? Settings?["providers"]?[ProviderKey(kind)] : Settings?["profiles"]?[id];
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
            item["sensitive"] = isSecret.Value;
            item["value"] = isSecret.Value ? "" : raw.Value;
            var response = await SendCommand("update_profile_settings", new() { ["profile_id"] = id, ["patch"] = new JsonObject
                { ["kind"] = shared ? "set_shared_env" : "set_env", ["value"] = entries } });
            if (response == null) return;
            if (isSecret.Value && raw.Value.Length > 0)
                await SendCommand("set_profile_secret", new() { ["profile_id"] = secretId, ["name"] = key, ["value"] = raw.Value });
            if (previous != null && (previous != key || !isSecret.Value) && (bool?)original?["sensitive"] == true)
                await SendCommand("set_profile_secret", new() { ["profile_id"] = secretId, ["name"] = previous, ["value"] = null });
        }
        var nodes = new List<Node> { Text(label).FontSize(Design.Compact ? 16 : 14) };
        if (shared) nodes.Add(Text(L("providers.harness.all_accounts")).Color(Design.Muted).FontSize(Design.Compact ? 14 : 12));
        if (!Entries(Current()?[field]).Any()) nodes.Add(Text(L("providers.env.empty")).Color(Design.Muted).FontSize(12));
        var add = SubtleButton("+ " + L("providers.env.add"), async () => await Edit(null));
        add.Border(1, Design.Border).CornerRadius(10).FontSize(16).Height(22);
        nodes.Add(add.AlignSelf(Align.End));
        foreach (var item in Entries(Current()?[field]))
        {
            string key = item["name"]!.ToString();
            nodes.Add(Row(Text(key).Grow(), Button(L("settings.auto_settle.edit"), async ct => await Edit(key)),
                Button(L("providers.env.remove"), async ct =>
                {
                    var entries = Current()?[field]?.DeepClone() as JsonArray;
                    var current = Entries(entries).FirstOrDefault(e => (string?)e["name"] == key);
                    if (current == null || entries == null) return;
                    entries.Remove(current);
                    var saved = await SendCommand("update_profile_settings", new() { ["profile_id"] = id,
                        ["patch"] = new JsonObject { ["kind"] = shared ? "set_shared_env" : "set_env", ["value"] = entries } });
                    if (saved != null && (bool?)current["sensitive"] == true)
                        await SendCommand("set_profile_secret", new() { ["profile_id"] = secretId, ["name"] = key, ["value"] = null });
                })).Gap(6));
        }
        return Column(nodes.ToArray()).AlignItems(Align.Stretch).Gap(4);
    }

    private async Task NewProfile(string kind, bool endpoint)
    {
        var name = TextField().Header(L("providers.harness.account"));
        var address = TextField().Header(L("providers.third_party.base_url"));
        var model = TextField().Header(L("providers.third_party.model"));
        var key = PasswordBox().Header(L("providers.third_party.key"));
        var inherit = new Signal<bool>(false);
        var fields = new List<Node> { name };
        if (endpoint) fields.AddRange([address, model, key]);
        fields.Add(CheckBox(L("providers.inherit_config"), () => inherit.Value, v => inherit.Value = v));
        if (!await Form(L(endpoint ? "providers.harness.add_endpoint" : "providers.harness.add_account"),
            Column(fields.ToArray()).Gap(6), "providers.harness.add") || OptionalValue(name.Text) is not { } title) return;
        var payload = new JsonObject { ["provider"] = kind, ["name"] = title, ["inherit_config"] = inherit.Value };
        if (endpoint)
        {
            payload["base_url"] = address.Text.Trim();
            payload["model"] = OptionalValue(model.Text);
            payload["api_key"] = key.Text;
        }
        Command(endpoint ? "create_third_party_profile" : "create_account_profile", payload);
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
            if ((bool?)builtin?["enabled"] == false) continue;
            if (SupportsUsage(kind, harness["endpoint"], builtin, builtin)) profiles[BuiltinProfile(kind)] = kind;
            foreach (var profile in Fields(Settings?["profiles"]).Where(p => (string?)p.Value?["kind"] == kind && (bool?)p.Value?["enabled"] != false))
                if (SupportsUsage(kind, harness["endpoint"], builtin, profile.Value)) profiles[profile.Key] = kind;
        }
        var heading = Row(SettingsCaption(L("usage.section")).Padding(12, 0, 0, 0).Grow()).Height(20)
            .AlignItems(Align.Center).Gap(8);
        long updated = profiles.Keys.Select(id => (long?)Providers?["provider_usage"]?[id]?["fetched_at"] ?? 0).DefaultIfEmpty().Max();
        if (updated != 0) heading.Add(SettingsDetailText(L("usage.updated").Replace("%{when}", TimeLabel(updated))));
        var checking = Entries(Providers?["usage_checking"]).Select(it => it.ToString()).ToHashSet();
        heading.Add(Design.IconButton("rotate-ccw", L("usage.refresh"), () => Command("refresh_provider_usage"), 12, 20)
            .Enabled(() => checking.Count == 0));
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
            var rows = Column(header, SettingsDivider()).AlignItems(Align.Stretch);
            var windows = Entries(usage?["windows"]).ToArray();
            if (usage?["error"] is {} error)
                rows.Add(Column(SettingsDetailText(L("usage.unavailable")), SettingsDetailText(error.ToString()))
                    .AlignItems(Align.Stretch).Padding(12, 10).Gap(8).MinHeight(44));
            else if (windows.Length == 0)
                rows.Add(SettingsDetailText(L(checking.Contains(id) ? "usage.checking" : "usage.no_data")).Padding(12, 10).MinHeight(44));
            for (int i = 0; i < windows.Length; i++)
            {
                if (i > 0 || usage?["error"] != null) rows.Add(SettingsDivider());
                rows.Add(UsageWindowRow(windows[i]));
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
        string? resets = null;
        if ((long?)item["resets_at"] is { } reset)
        {
            long seconds = Math.Max(0, reset - DateTimeOffset.UtcNow.ToUnixTimeSeconds());
            long minutes = (seconds + 59) / 60, hours = (seconds + 3599) / 3600;
            string span = minutes >= 1440 ? L("time.span_days").Replace("%{days}", (hours / 24).ToString()).Replace("%{hours}", (hours % 24).ToString())
                : minutes >= 60 ? L("time.span_hours").Replace("%{hours}", (minutes / 60).ToString()).Replace("%{minutes}", (minutes % 60).ToString())
                : L("time.span_minutes").Replace("%{minutes}", minutes.ToString());
            resets = seconds == 0 ? L("usage.resets_now") : L("usage.resets_in").Replace("%{duration}", span);
            if (!context) labels.Add(SettingsDetailText(resets));
        }
        var fill = value >= 90 ? Design.DangerFill : value >= 75 ? Design.WarningFill : Design.Blue;
        if (context)
        {
            Node Label(string text) => Text(text).FontSize(Design.Compact ? 14 : 12).LineHeight(Design.Compact ? 20 : 16).Color(Design.Muted);
            var row = Column(Row(Label(category).Grow(), Label($"{Math.Round(value, MidpointRounding.AwayFromZero)}%").Font(Design.Mono)),
                ContextUsageBar(value, 4, fill)).Gap(2).AlignItems(Align.Stretch);
            if (resets != null) row.Add(Label(resets));
            return row;
        }
        var bar = Row().Height(6).AlignItems(Align.Stretch).Clip().CornerRadius(3)
            .Background(() => window.Theme.Get(fill).WithAlpha(.2f)).AccessibleName(category)
            .Role(Fuju.Accessibility.SemanticRole.ProgressIndicator).Semantics(s => s.Range(value, 0, 100));
        if (value > 0) bar.Add(Spacer().Grow((float)(value / 100)).Background(fill));
        if (value < 100) bar.Add(Spacer().Grow((float)(1 - value / 100)).Background(Color.Transparent));
        return Column(Row(labels, SettingsDetailText($"{Math.Round(value, MidpointRounding.AwayFromZero)}%").Font(Design.Mono))
                .AlignItems(Align.Start).Gap(12), bar).AlignItems(Align.Stretch).Padding(12, 10).Gap(8);
    }
}
