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
        Row(Button(L("providers.refresh"), () => Command("refresh_provider_status")),
            Button(L("settings.updates_section"), () => Command("check_provider_versions"))).Gap(6),
        DataSettings(() => Providers?["update_run"] is { } run ? new Node[]
        {
            Text($"{run["current"]}   {run["completed"]} / {run["total"]}"),
            Button(L("settings.cancel"), () => Command("cancel_provider_update"))
        } : []),
        DataSettings(() =>
        {
            var rows = new List<Node>();
            foreach (var harness in Entries(Providers?["harnesses"]))
            {
                string kind = harness["provider"]!.ToString();
                if (kind == "acp") continue;
                string key = ProviderKey(kind);
                string id = BuiltinProfile(kind);
                rows.Add(ProfileCard(kind, id, Settings?["providers"]?[key], harness, builtin: true));
                foreach (var profile in Fields(Settings?["profiles"]).Where(p => p.Value?["kind"]?.ToString() == kind))
                    rows.Add(ProfileCard(kind, profile.Key, profile.Value, harness, builtin: false));
            }
            foreach (var acp in Fields(Settings?["acp_agents"]))
            {
                if (acp.Value is not { } item) continue;
                string id = acp.Key;
                string name = item["name"]?.ToString() ?? id;
                rows.Add(Row(ToggleSwitch(name, () => item["enabled"]?.GetValue<bool>() ?? true, value =>
                    Command("update_acp_agent", new() { ["id"] = id, ["patch"] = new JsonObject
                        { ["kind"] = "set_enabled", ["enabled"] = value } })).Grow(),
                    Button(L("providers.acp.remove"), async ct => await ConfirmSetting(L("providers.acp.remove"),
                        name, "providers.acp.remove", () => Command("remove_acp_agent", new() { ["id"] = id })))).Gap(8));
            }
            return rows;
        }),
        Button(L("providers.acp.add_agent"), () =>
        {
            ShowRegistry = !ShowRegistry;
            if (ShowRegistry) Command("refresh_acp_registry");
        }),
        Show(() => ShowRegistry, () => Column(
            TextField(() => RegistrySearch, v => RegistrySearch = v).Placeholder(L("providers.acp.search")).AccessibleName(L("providers.acp.search")).AlignSelf(Align.Stretch),
            Button(L("providers.acp.custom"), async ct =>
            {
                var name = TextField().Header(L("providers.harness.unnamed"));
                var command = TextField().Header(L("providers.harness.binary"));
                var args = TextArea().Header(L("providers.launch_args"));
                if (await Form(L("providers.acp.custom"), Column(name, command, args).Gap(8), "providers.acp.add")
                    && OptionalValue(name.Text) is { } title && OptionalValue(command.Text) is { } binary)
                    Command("add_custom_acp_agent", new() { ["name"] = title, ["command"] = binary,
                        ["args"] = Lines(args.Text) });
            }),
            DataSettings(() =>
            {
                return Entries(Providers?["acp_marketplace_items"]).Where(item =>
                    new[] { "name", "id", "description" }.Any(field => item[field]?.ToString()
                        .Contains(RegistrySearch, StringComparison.CurrentCultureIgnoreCase) == true))
                    .Select(item => AcpMarketplaceRow(item, L, (type, id) => Command(type, new() { ["id"] = id })));
            })).Gap(8))
    ).Gap(10);

    internal static Node AcpMarketplaceRow(JsonNode item, Func<string, string> label, Action<string, string> send)
    {
        string id = (string)item["id"]!;
        bool installing = (bool?)item["installing"] == true;
        bool installed = (bool?)item["installed"] == true;
        string action = label(installing ? "providers.acp.cancel_install" : installed ? "providers.acp.installed" : "providers.acp.install");
        return Row(Column(Text((string?)item["name"] ?? id).FontWeight(600),
                Text((string?)item["description"] ?? "").Wrap()).Gap(3).Grow(),
            Text((string?)item["version"] ?? ""), Button(action, () => send(installing ? "cancel_acp_install" : "install_acp_agent", id))
                .Enabled(installing || (!installed && (bool?)item["supported"] == true))).AlignItems(Align.Center).Gap(8);
    }

    private static JsonArray Lines(string text) => new(text.Split('\n', StringSplitOptions.RemoveEmptyEntries)
        .Select(value => (JsonNode?)JsonValue.Create(value.TrimEnd('\r'))).ToArray());

    private void ProfilePatch(string id, string kind, JsonNode? value) =>
        Command("update_profile_settings", new()
        {
            ["profile_id"] = id, ["patch"] = new JsonObject { ["kind"] = kind, ["value"] = value }
        });

    private Node ProfileCard(string kind, string id, JsonNode? profile, JsonNode harness, bool builtin)
    {
        string name = profile?["display_name"]?.ToString() ?? (builtin ? ProviderTitle(kind) : id);
        JsonNode? snapshot = Providers?["provider_snapshots"]?[id];
        var row = Row(ToggleSwitch(name, () => profile?["enabled"]?.GetValue<bool>() ?? true, enabled =>
            ProfilePatch(id, builtin ? "set_harness_enabled" : "set_enabled", new JsonObject { ["enabled"] = enabled })).Grow(),
            Button(L("settings.auto_settle.edit"), () => SelectedProfile = SelectedProfile == id ? null : id)).Gap(8);
        return Column(row, Show(() => SelectedProfile == id, () =>
        {
            var details = new List<Node>();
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
            return Column(details.ToArray()).Gap(6);
        })).Gap(6);
    }

    private Node EnvironmentEditor(string id, string kind, bool builtin, bool shared)
    {
        string secretId = shared ? "harness:" + ProviderKey(kind) : id;
        string field = shared ? "shared_env" : "env";
        string label = L(shared ? "providers.harness.all_accounts" : "providers.env.title");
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
        var nodes = new List<Node> { Text(label), Button(L("providers.env.add"), async ct => await Edit(null)) };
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
        return Column(nodes.ToArray()).Gap(4);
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

    private Node UsageSettings() => Column(Button(L("usage.refresh"), () => Command("refresh_provider_usage")),
        DataSettings(() => Fields(Providers?["provider_usage"]).Select(entry =>
        {
            var info = entry.Value;
            var rows = new List<Node> { Text(entry.Key + "  " + info?["plan"]).FontSize(18) };
            if (info?["error"] is { } error) rows.Add(Text(error.ToString()).Wrap());
            foreach (var window in Entries(info?["windows"]))
                rows.Add(Text($"{window["scope"] ?? window["kind"]}   {window["used_percent"]}%"));
            return Column(rows.ToArray()).Gap(4);
        }))).Gap(10);
}
