using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private enum HarnessPage { Overview, Profile, AddAccount, AddEndpoint }

    private void OpenHarness(string kind, string id, JsonNode harness)
    {
        var page = new Signal<HarnessPage>(HarnessPage.Overview);
        var selected = new Signal<string>(id);
        var caption = kind == "acp" ? (string?)Settings?["acp_agents"]?[id]?["name"] ?? ProviderTitle(kind) : ProviderTitle(kind);
        JsonNode? Profile(string profileId) => profileId == id ? Settings?["providers"]?[ProviderKey(kind)] : Settings?["profiles"]?[profileId];
        void Navigate(HarnessPage next, string? profile = null)
        {
            if (profile != null) selected.Value = profile;
            page.Value = next;
            if (Design.Compact) settingsScroll?.ScrollTo(0, 0, animate: false);
        }
        void Back() => Navigate(HarnessPage.Overview);
        string ProfileName() => (string?)Profile(selected.Value)?["display_name"] ?? (selected.Value == id ? caption : selected.Value);
        Node Header() => Dynamic(() =>
        {
            _ = SettingsRevision;
            if (page.Value == HarnessPage.Overview) return HarnessHeader(kind, id, harness);
            string title = page.Value switch
            {
                HarnessPage.Profile => ProfileName(),
                HarnessPage.AddAccount => L("providers.harness.add_account"),
                _ => L("providers.harness.add_endpoint")
            };
            var row = Row().AlignItems(Align.Center).Gap(8);
            if (page.Value == HarnessPage.Profile)
            {
                uint tint = AccountColor(kind, selected.Value, Profile(selected.Value), selected.Value == id);
                row.Add(Design.Icon(HarnessMark(kind), 16).Foreground(tint == 0 ? window.Theme.Get(Design.Ink) : Color.Hex(tint)));
            }
            row.Add(Text(title).FontSize(16).LineHeight(24).FontWeight(500));
            return Column(HarnessButton(caption, Back, "chevron-left", textSize: 12), row).AlignItems(Align.Start).Gap(4);
        });
        Node Body(Action close) => Dynamic(() =>
        {
            var current = page.Value;
            var profileId = selected.Value;
            return Reactive.Untracked(() => current switch
            {
                HarnessPage.Profile => HarnessLive(() => [JsonValue.Create(profileId != id &&
                    EndpointSummary(harness["endpoint"], Profile(profileId)) != null)],
                    () => HarnessAccount(kind, profileId, () => Profile(profileId), harness, Back)),
                HarnessPage.AddAccount or HarnessPage.AddEndpoint => HarnessCreate(kind, harness, current == HarnessPage.AddEndpoint,
                    profile => Navigate(HarnessPage.Profile, profile), Back),
                HarnessPage.Overview when kind == "acp" => HarnessLive(() => [Settings?["acp_agents"]?[id]],
                    () => AcpHarnessOverview(id, harness, close)),
                _ => HarnessLive(() => [Profile(id), Settings?["profiles"],
                    JsonValue.Create(HarnessMissing(Providers?["provider_snapshots"]?[id]))],
                    () => HarnessOverview(kind, id, Profile(id), harness, profile => Navigate(HarnessPage.Profile, profile),
                        endpoint => Navigate(endpoint ? HarnessPage.AddEndpoint : HarnessPage.AddAccount), close))
            });
        });
        SelectedProfile = id;
        if (Design.Compact)
        {
            SettingsNestedTitle = caption;
            SettingsNested = () => Column(Header(), Body(() => SettingsNested = null)).AlignItems(Align.Stretch).Gap(24);
            settingsScroll?.ScrollTo(0, 0, animate: false);
        }
        else _ = Dialog();
        async Task Dialog()
        {
            await SettingsDialog(caption, done => ScrollView(Body(() => done(false)))
                .MaxHeight(() => Math.Max(80, window.Size.Height * .9f - 120)), wide: true, titleContent: () => Column(Header()).AlignItems(Align.Stretch));
            SelectedProfile = null;
        }
    }

    private Node HarnessLive(Func<JsonNode?[]> inputs, Func<Node> content)
    {
        var previous = inputs();
        var revision = new Signal<int>(0);
        Effect.Start(() =>
        {
            _ = SettingsRevision;
            var current = inputs();
            if (current.Length == previous.Length && current.Zip(previous, JsonNode.DeepEquals).All(equal => equal)) return;
            previous = current;
            revision.Value = revision.Peek() + 1;
        });
        return Dynamic(() => { _ = revision.Value; return Reactive.Untracked(content); });
    }

    private static bool HarnessMissing(JsonNode? snapshot) => (bool?)snapshot?["installed"] == false &&
        (bool?)snapshot["checking"] != true && snapshot["status"] != null;

    private Node HarnessHeader(string kind, string id, JsonNode harness)
    {
        var snapshot = Providers?["provider_snapshots"]?[id];
        var agent = kind == "acp" ? Settings?["acp_agents"]?[id] : null;
        string? version = (string?)(agent?["version"] ?? snapshot?["version"] ?? Providers?["provider_versions"]?[kind]?["installed"]);
        string? path = (string?)(harness["launch_summary"] ?? snapshot?["binary"]);
        var title = Row(Text((string?)agent?["name"] ?? ProviderTitle(kind)).FontSize(16).LineHeight(24).FontWeight(500)).AlignItems(Align.Center).Gap(8);
        if (!string.IsNullOrEmpty(version))
            title.Add(Text("v" + version.TrimStart('v')).Font(Design.Mono).FontSize(12).LineHeight(16).Color(Design.Muted));
        if (kind == "acp") title.Add(Text("ACP").FontSize(12).Padding(6, 0).Background(Design.Secondary).CornerRadius(4));
        var labels = Column(title).AlignItems(Align.Stretch).Gap(2).Grow();
        if (!string.IsNullOrEmpty(path))
            labels.Add(Text(path).Font(Design.Mono).FontSize(12).LineHeight(16).Color(Design.Muted).MaxLines(1));
        return Row(Design.Icon(HarnessMark(kind), 16), labels,
            (kind != "acp" && (snapshot == null || (bool?)snapshot["checking"] == true) ? Fuju.Fluent.FluentUI.ProgressRing().Width(14).Height(14).AccessibleName(L("providers.status.checking")) : Design.IconButton("rotate-ccw", L("providers.harness.recheck"), () =>
            {
                Command("refresh_provider_status");
                Command("check_provider_versions");
                Command("refresh_acp_registry");
                RefreshModels(kind, id, kind == "acp" ? id : null);
            }, 14, 20))).AlignItems(Align.Center).Gap(12);
    }

    private static Node HarnessButton(string label, Action select, string? icon = null, bool outlined = false, int? textSize = null)
    {
        var row = Row().Gap(4).Height(20).Padding(6, 0).AlignItems(Align.Center).Justify(Justify.Center)
            .CornerRadius(8).Hover(s => s.Background(Design.Hover)).Focusable().Role(SemanticRole.Button)
            .AccessibleName(label).Clickable(select);
        if (outlined) row.Border(1, Design.Border);
        if (icon != null) row.Add(Design.Icon(icon, 12));
        row.Add(Text(label).FontSize(textSize ?? (Design.Compact ? 16 : 14)).LineHeight(20).MaxLines(1));
        return row;
    }

    private static Node HarnessPrimary(string label, Action select, bool small = false) =>
        HarnessButton(label, select).Height(small ? 24 : 20).Padding(small ? 10 : 6, 0).CornerRadius(8)
            .Background(Design.Blue).Foreground(Color.White);

    private static Node HarnessNotice(Color color, Node text, Node? action = null)
    {
        var row = Row(text.Grow()).AlignItems(Align.Center).Gap(8).Padding(13, 11)
            .Background(color.WithAlpha(.12f)).Border(1, color.WithAlpha(.22f)).CornerRadius(10);
        if (action != null) row.Add(action);
        return row;
    }

    private Node HarnessDangerRow(string title, string description, string label, Action action)
    {
        var labels = Column(SettingsBodyText(title), SettingsDetailText(description)).Gap(2).Grow().AlignItems(Align.Stretch);
        var button = AlertButton(label, action, danger: true).Height(20).Padding(6, 0);
        return SettingsCard(Row(labels, button).Padding(12, 10).MinHeight(44).Gap(12).AlignItems(Align.Center));
    }

    private static TextNode HarnessSecondary(string text) => Design.WrappedLabel(text).FontSize(12).LineHeight(16).Color(Design.Muted);

    private Node HarnessRow(string title, string? description, Node control, bool field = true)
    {
        var labels = Column(SettingsBodyText(title)).AlignItems(Align.Stretch).Gap(2);
        if (!string.IsNullOrEmpty(description)) labels.Add(SettingsDetailText(description));
        if (Design.Compact) return Column(labels, control).MinHeight(44).AlignItems(Align.Stretch).Gap(8).Padding(12, 10);
        if (field) control.Width(240);
        return Row(labels.Grow(), control).MinHeight(44).Padding(12, 10).Gap(12).AlignItems(Align.Center);
    }

    private Node HarnessGroup(string title, IEnumerable<Node> rows, Node? action = null)
    {
        var list = Column().AlignItems(Align.Stretch);
        foreach (var row in rows)
        {
            if (!list.Children.IsEmpty) list.Add(SettingsDivider());
            list.Add(row);
        }
        var caption = SettingsCaption(title);
        Node header = action == null ? caption : Row(caption, action).Gap(4).AlignItems(Align.Center);
        return Column(header, SettingsCard(list)).AlignItems(Align.Stretch);
    }

    private TextEditorNode HarnessInput(string initial, string placeholder, string name, Action<string> change,
        bool secret = false, bool clearOnCommit = false, Func<string>? read = null)
    {
        var field = secret ? PasswordBox(initial) : TextField(initial);
        field.Placeholder(placeholder).AccessibleName(name).ClearButton(false).Font(Design.Sans).FontSize(14)
            .LineHeight(20).Padding(10, 0).Height(Design.Compact ? 44 : 32).CornerRadius(10)
            .Border(1, Design.Input).Background(window.Theme.Get(Design.Canvas).WithAlpha(1));
        var saved = initial;
        if (read != null)
        {
            var observed = initial;
            Effect.Start(() =>
            {
                _ = SettingsRevision;
                var current = read();
                if (current == observed) return;
                observed = current;
                if (!field.IsFocused && saved != current) field.Text = saved = current;
            });
        }
        void Commit()
        {
            if (saved == field.Text) return;
            saved = field.Text;
            change(saved);
            if (clearOnCommit) field.Text = saved = "";
        }
        field.OnFocusChanged(focused => { if (!focused) Commit(); });
        field.OnKeyDown(e => { if (e.Key == Key.Enter) { Commit(); e.Handled = true; } });
        return field;
    }

    private Node HarnessField(string id, JsonNode? settings, string field, string patch, string title, string? hint, string placeholder = "") =>
        HarnessRow(title, hint, HarnessInput((string?)settings?[field] ?? "", placeholder, title,
            text => ProfilePatch(id, patch, OptionalValue(text))));

    private IEnumerable<Node> HarnessUpdates(string kind)
    {
        if (Providers?["provider_versions"]?[kind] is not { } version) yield break;
        var diagnostic = (string?)version["update_error"] ?? (string?)version["latest_error"];
        if (!string.IsNullOrWhiteSpace(diagnostic))
            yield return Text(diagnostic).Wrap().FontSize(12).Color(Design.Negative);
        if ((bool?)version["update_available"] != true || (string?)version["update_command"] is not { } command)
            yield break;
        if ((bool?)version["update_requires_terminal"] == true)
            yield return TextField(command).ReadOnly(true).AccessibleName(L("providers.update_now"));
        else if (Providers?["update_run"] == null)
            yield return HarnessButton(L("providers.update_now") + " " + version["latest"], () =>
                Command("update_providers", new() { ["providers"] = ToStringArray([kind]) }), "download", outlined: true);
    }

    private Node HarnessOverview(string kind, string id, JsonNode? profile, JsonNode harness, Action<string> select, Action<bool> add, Action close)
    {
        var snapshot = Providers?["provider_snapshots"]?[id];
        var sections = Column().AlignItems(Align.Stretch).Gap(24);
        sections.Add(HarnessLive(() => [Providers?["provider_versions"]?[kind], Providers?["update_run"]], () =>
        {
            var rows = HarnessUpdates(kind).ToArray();
            return Column(rows).AlignItems(Align.Stretch).Gap(8).Visible(rows.Length > 0);
        }));
        if (HarnessMissing(snapshot) &&
            (string?)harness["binary_name"] is { } binary)
        {
            sections.Add(MissingHarness(id, profile, harness, binary));
            return sections;
        }
        var profiles = Fields(Settings?["profiles"]).Where(p => (string?)p.Value?["kind"] == kind).ToArray();
        bool endpoints = (bool?)harness["endpoint"]?["profiles"] == true;
        bool shared = profiles.Length > 0 || endpoints || (bool?)harness["account_login"] == true;
        if (shared)
        {
            Node AccountRow(string accountId, bool builtin) =>
                ProfileCard(kind, accountId, harness, builtin, false, () => select(accountId));
            var accounts = Column(AccountRow(id, true)).AlignItems(Align.Stretch);
            foreach (var account in profiles)
            {
                accounts.Add(SettingsDivider());
                accounts.Add(AccountRow(account.Key, false));
            }
            var actions = Row().AlignItems(Align.Center).Gap(4);
            if ((bool?)harness["account_login"] == true && harness["config_dir_env"] != null)
                actions.Add(HarnessButton(L("providers.harness.add_account"), () => add(false), "plus"));
            if (endpoints) actions.Add(HarnessButton(L("providers.harness.add_endpoint"), () => add(true), "plus"));
            var label = SettingsCaption(L(endpoints ? "providers.harness.accounts" : "providers.harness.accounts_only"));
            var accountSection = Column().AlignItems(Align.Stretch);
            accountSection.Add(Design.Compact ? label : Row(label.Grow(), actions).AlignItems(Align.Center));
            accountSection.Add(SettingsCard(accounts));
            if (Design.Compact && !actions.Children.IsEmpty) accountSection.Add(actions.Padding(0, 8, 0, 0));
            sections.Add(accountSection);
        }
        else
        {
            if (HarnessSignIn(kind, id, harness, snapshot) is {} login) sections.Add(login);
            sections.Add(HarnessModels(kind, id));
        }
        var run = new List<Node>();
        string? sharedHint = shared ? L("providers.harness.all_accounts") : null;
        if (harness["permission"]?["options"] is JsonArray options && options.Count > 0)
        {
            var picker = HarnessPermissionPicker(id, profile, harness["permission"]!, options);
            var controls = Row(picker).AlignItems(Align.Center).Gap(6);
            if (profile?["default_permission"] != null)
                controls.Add(Design.IconButton("rotate-ccw", L("settings.reset"), () => ProfilePatch(id, "set_default_permission", null), 12, 20));
            run.Add(HarnessRow(L("providers.harness.default_permission"), L("providers.harness.default_permission_help"), controls, false));
        }
        if ((string?)harness["binary_name"] is {} executable)
            run.Add(HarnessField(id, profile, "binary_path", "set_binary_path", L("providers.harness.binary"), sharedHint,
                L("providers.harness.binary_placeholder").Replace("%{binary}", executable)));
        if (!shared && (string?)harness["config_dir_env"] is {} config)
            run.Add(HarnessField(id, profile, "home_path", "set_home_path", L("providers.harness.config_dir"), config, (string?)harness["default_config_dir"] ?? ""));
        if ((bool?)harness["launch_args"] == true)
            run.Add(HarnessField(id, profile, "launch_args", "set_launch_args", L("providers.launch_args"), sharedHint));
        foreach (var toggle in Entries(harness["toggles"]))
        {
            string key = toggle.ToString();
            run.Add(HarnessRow(L("providers.toggle." + key), L("providers.toggle." + key + "_help"), SettingToggle(L("providers.toggle." + key),
                () => (bool?)profile?["pi_" + key] == true, value => ProfilePatch(id, "set_toggle", new JsonObject { ["id"] = key, ["enabled"] = value })), false));
        }
        run.Add(EnvironmentEditor(id, kind, true, shared).Padding(12, 10));
        sections.Add(HarnessGroup(L("providers.harness.run"), run));
        if ((bool?)harness["native_mcp_config"] == true)
            sections.Add(new NativeServers(this, id, ProviderTitle(kind)));
        var integrations = new List<Node>();
        Node Integration(string title, string hint) => Column(SettingsBodyText(L(title)), SettingsDetailText(hint))
            .AlignItems(Align.Stretch).Gap(2).Padding(12, 10);
        if (Entries(harness["plugins"]?["actions"]).Any() || (bool?)harness["plugins"]?["marketplaces"] == true)
            integrations.Add(Row(Integration("providers.harness.plugins", L("providers.harness.plugins_help")).Grow(),
                Design.Icon("chevron-right", 14)).AlignItems(Align.Center).Padding(0, 0, 12, 0).Focusable()
                .AccessibleName(L("providers.harness.plugins")).Clickable(() => { close(); PluginHarness = kind; SetSettingsSection("settings.plugins"); }));
        if ((bool?)harness["mcp_servers"] != true) integrations.Add(Integration("providers.harness.mcp", L("providers.mcp_unavailable")));
        if ((bool?)harness["native_computer_use"] == true)
            integrations.Add(Integration("providers.harness.computer_use", L("providers.native_computer_use").Replace("%{name}", ProviderTitle(kind))));
        if (integrations.Count != 0) sections.Add(HarnessGroup(L("providers.harness.integrations"), integrations));
        return sections;
    }
}
