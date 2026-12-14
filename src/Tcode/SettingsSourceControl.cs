using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node SourceControlSettings()
    {
        var hosts = DataSettings(() =>
        {
            JsonNode? git = Settings?["source_control"];
            string Kind(string host) => (string?)(git?["hosts"]?[host]?["kind"] ?? git?["status"]?[host]?["kind"]) ?? "github";
            return Fields(git?["hosts"]).Concat(Fields(git?["status"])).Select(kv => kv.Key).Append("github.com")
                .Distinct().OrderBy(host => Array.IndexOf(GitKinds, Kind(host))).ThenBy(host => host != GitPublicHost(Kind(host)))
                .ThenBy(host => host, StringComparer.OrdinalIgnoreCase).Select((host, index) =>
                {
                    JsonNode? status = git?["status"]?[host];
                    JsonNode? configured = git?["hosts"]?[host];
                    string kind = Kind(host);
                    string mark = kind is "azure" or "azure_devops" ? "azure-devops" : kind == "gitea" ? "forgejo" : kind;
                    var problem = status?["problem"];
                    bool connect = (bool?)configured?["enabled"] != false && status?["source"] == null &&
                        (string?)problem?["type"] is not ("rejected" or "unverified" or "credentials_unreadable");
                    async Task Open() { if (connect) await ManageSourceHostDialog(host, kind, connect: true); else await SourceHost(host, kind); }
                    return GitHostRow(host, kind, mark, configured, status, connect, Open, index > 0);
                });
        });
        var merging = SettingGroup("source_control.merge_section", SettingSwitch("source_control.remove_agent_credits",
            "remove_agent_credits_on_merge", "remove_agent_credits_on_merge"));
        bool compact = Design.Compact;
        var add = Row(Design.Icon("plus", 16), Text(L("source_control.add_host_menu")).FontSize(compact ? 16 : 14).LineHeight(compact ? 24 : 20))
            .AlignItems(Align.Center).Gap(12).Padding(12, 10).MinHeight(44).Foreground(Design.Blue)
            .Clickable(AddSourceHost).AccessibleName(L("source_control.add_host_menu"));
        var group = Column(SettingsCaption(L("settings.hosts_section")), SettingsCard(Column(hosts,
                SettingsDivider(), add).AlignItems(Align.Stretch).Clip()),
            Text(L("source_control.detection_note")).Color(Design.Muted).FontSize(compact ? 14 : 12).LineHeight(compact ? 20 : 16)
                .Wrap().Padding(12, 8, 0, 0)).AlignItems(Align.Stretch);
        return Column(Text(L("source_control.description")).Color(Design.Muted).FontSize(compact ? 14 : 12).LineHeight(compact ? 20 : 16)
            .Wrap(), group, merging).AlignItems(Align.Stretch).Gap(24);
    }

    private static readonly string[] GitKinds = ["github", "forgejo", "gitea", "gitlab", "bitbucket", "azure"];
    private static string GitKindName(string kind) => kind switch
    {
        "github" => "GitHub", "forgejo" => "Forgejo", "gitea" => "Gitea", "gitlab" => "GitLab",
        "bitbucket" => "Bitbucket", "azure" => "Azure DevOps", _ => kind
    };
    private static string GitPublicHost(string k) => k switch
    {
        "github" => "github.com", "forgejo" => "codeberg.org", "gitea" => "gitea.com",
        "gitlab" => "gitlab.com", "bitbucket" => "bitbucket.org", "azure" => "dev.azure.com", _ => ""
    };
    private string GitSourceLabel(JsonNode source) => (string?)source["type"] switch
    {
        "cli" => L("source_control.order_cli").Replace("%{tool}", (string?)source["tool"] ?? ""),
        "env" => L("source_control.source_env").Replace("%{name}", (string?)source["name"] ?? ""),
        "saved_basic" => L("source_control.source_api_token").Replace("%{email}", (string?)source["email"] ?? ""),
        _ => L("source_control.order_saved")
    };
    private string GitHostStatus(JsonNode? status, bool enabled)
    {
        var problem = status?["problem"];
        return L(!enabled ? "source_control.paused" :
            (string?)problem?["type"] switch
            {
                "rejected" => "source_control.rejected", "unverified" => "source_control.unverified",
                "not_signed_in" => "source_control.not_signed_in", "cli_failed" => "source_control.cli_failed",
                "credentials_unreadable" => "source_control.credentials_unreadable",
                _ => status?["source"] == null ? "source_control.not_connected" : "source_control.connected"
            }).Replace("%{tool}", (string?)problem?["tool"] ?? "").Replace("%{error}", (string?)problem?["error"] ?? "");
    }
    private static string GitKindKey(string kind) => kind == "azure" ? "azure_devops" : kind;
    private static string GitKindIcon(string kind) => kind switch { "azure" => "azure-devops", "gitea" => "forgejo", _ => kind };

    // Keep address editing and the localized refusals in step with HostKind::authority.
    private static string? GitAuthority(string kind, string input, out string host)
    {
        host = input.Trim().ToLowerInvariant();
        foreach (string scheme in new[] { "https://", "http://" })
            if (host.StartsWith(scheme, StringComparison.Ordinal)) { host = host[scheme.Length..]; break; }
        host = host.TrimEnd('/');
        bool DnsName(string name) => name.Length is > 0 and <= 253 && name.Split('.').All(label =>
            label.Length is > 0 and <= 63 && label[0] != '-' && label[^1] != '-' &&
            label.All(c => char.IsAsciiLetterOrDigit(c) || c == '-'));
        if (host.Length == 0) return kind == "azure" ? "error_blank_organization" : "error_blank";
        var parts = host.Split('/', 2);
        if (kind == "azure")
        {
            if (parts[0] == "dev.azure.com" && parts.Length == 1) return "error_blank_organization";
            string organization = parts[0] == "dev.azure.com" ? parts[1].Split('/')[0] :
                parts[0].EndsWith(".visualstudio.com", StringComparison.Ordinal) ? parts[0][..^".visualstudio.com".Length] : host;
            if (!DnsName(organization) || organization.Length > 50 || organization.Contains('.')) return "error_invalid_organization";
            host = "dev.azure.com/" + organization;
            return null;
        }
        var authority = parts[0].Split(':', 2);
        if (!DnsName(authority[0])) return "error_invalid";
        if (kind == "bitbucket" && host != GitPublicHost(kind)) return "error_fixed";
        if (authority.Length == 1 && parts.Length == 1) return null;
        if (kind == "github") return "error_port_path";
        if (kind == "gitlab" && parts.Length != 1) return "error_path";
        if (authority.Length == 2 && (!ushort.TryParse(authority[1], System.Globalization.NumberStyles.None,
            System.Globalization.CultureInfo.InvariantCulture, out ushort port) || port == 0)) return "error_invalid";
        if (parts.Length == 2 && !parts[1].Split('/').All(segment => segment is not ("" or "." or "..") &&
            segment.All(c => char.IsAsciiLetterOrDigit(c) || c is '-' or '_' or '.' or '~'))) return "error_invalid";
        return null;
    }

    private sealed class GitPlatformChoices(int columns) : Layout
    {
        internal void Add(Node tile) => AddChild(tile);

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            const float gap = 8;
            float width = constraints.MaxWidth;
            float cell = Math.Max(0, (width - gap * (columns - 1)) / columns);
            float top = 0;
            for (int start = 0; start < children.Count; start += columns)
            {
                int end = Math.Min(start + columns, children.Count);
                float height = 0;
                for (int i = start; i < end; i++)
                    height = Math.Max(height, children[i].Measure(new Constraints(cell, cell, 0, float.PositiveInfinity)).Height);
                for (int i = start; i < end; i++)
                {
                    children[i].Measure(Constraints.Tight(new Size(cell, height)));
                    children[i].Place((i - start) * (cell + gap), top);
                }
                top += height + gap;
            }
            return new Size(width, Math.Max(0, top - gap));
        }
    }

    private async Task AddSourceHost()
    {
        string currentKind = GitKinds[0], address = "";
        var kind = new Signal<string>(currentKind);
        var current = new Signal<string>(GitPublicHost(currentKind));
        var error = new Signal<string>("");
        var git = Settings?["source_control"];
        var listed = Fields(git?["hosts"]).Concat(Fields(git?["status"])).Select(pair => pair.Key)
            .Append("github.com").ToHashSet(StringComparer.OrdinalIgnoreCase);
        bool confirmed = await SettingsDialog(L("source_control.add_host"), done =>
        {
            string Label(string key) => L("source_control." + key);
            void Continue()
            {
                currentKind = kind.Value;
                string? problem = GitAuthority(currentKind, current.Value, out address);
                if (problem == null && listed.Contains(address)) problem = "error_exists";
                if (problem != null)
                {
                    error.Value = Label(problem).Replace("%{kind}", GitKindName(currentKind))
                        .Replace("%{host}", problem == "error_fixed" ? GitPublicHost(currentKind) : address);
                    return;
                }
                PatchSetting("source_control_host", new JsonObject { ["host"] = address, ["kind"] = currentKind, ["enabled"] = true });
                done(true);
            }
            TextEditorNode? input = null;
            var field = Dynamic(() =>
            {
                string selected = kind.Value;
                input = CollaborationField(TextField(() => current.Value, v => { current.Value = v; error.Value = ""; }), 1, 1)
                    .Focused(s => s.Border(1, window.Theme.Get(Design.Ink).WithAlpha(.22f)).Background(Design.Canvas))
                    .Placeholder(Label("host_placeholder_" + GitKindKey(selected))).Enabled(selected != "bitbucket")
                    .AccessibleName(Label(selected == "azure" ? "organization_label" : "host_label")).ClearButton(false)
                    .OnKeyDown(e => { if (e.Key == Key.Enter) { e.Handled = true; Continue(); } });
                return input;
            });
            void Choose(string selected)
            {
                string typed = current.Value.Trim();
                if (typed.Length == 0 || string.Equals(typed, GitPublicHost(kind.Value), StringComparison.OrdinalIgnoreCase) || selected == "bitbucket")
                    current.Value = selected == "azure" ? "" : GitPublicHost(selected);
                error.Value = "";
                kind.Value = selected;
                window.Post(() => input?.Focus());
            }
            var choices = Dynamic(() =>
            {
                int columns = Design.Compact ? 2 : 3;
                var grid = new GitPlatformChoices(columns)
                    .Role(SemanticRole.RadioGroup).AccessibleName(Label("kind_label"));
                foreach (string key in GitKinds)
                {
                    bool selected = kind.Value == key;
                    var tile = Column(Row(Design.Icon(GitKindIcon(key), 16), Text(GitKindName(key)).FontSize(14).LineHeight(20))
                            .Gap(6).AlignItems(Align.Center), Text(Label("cover_" + GitKindKey(key))).FontSize(12).LineHeight(16).Color(Design.Muted).Wrap())
                        .Gap(2).Padding(9).MinWidth(0).AlignItems(Align.Stretch).AlignSelf(Align.Stretch, Align.Stretch)
                        .Border(1, selected ? Design.Blue : Design.Border).CornerRadius(8)
                        .Role(SemanticRole.RadioButton).Semantics(s => s.Toggled(selected)).Focusable()
                        .AccessibleName(GitKindName(key)).Clickable(() => Choose(key));
                    if (selected) tile.Background(window.Theme.Get(Design.Blue).WithAlpha(.1f));
                    grid.Add(tile);
                }
                return grid;
            });
            var body = Column(Text(Label("kind_label")).FontSize(12).LineHeight(16).Color(Design.Muted), choices,
                Text(() => Label(kind.Value == "azure" ? "organization_label" : "host_label")).FontSize(12).LineHeight(16).Color(Design.Muted).Padding(0, 4, 0, 0),
                field, Text(() => Label("note_" + GitKindKey(kind.Value))).FontSize(Design.Compact ? 14 : 12)
                    .LineHeight(Design.Compact ? 20 : 16).Color(Design.Muted).Wrap(),
                Text(() => error.Value).FontSize(12).LineHeight(16).MinHeight(16).Color(Design.Negative).Wrap())
                .AlignItems(Align.Stretch).Gap(8).Padding(0, Design.Compact ? 0 : 8, 0, 0);
            window.Post(() => input?.Focus());
            return Column(ScrollView(body).MaxHeight(Math.Max(80, window.Size.Height - 156)),
                Row(AlertButton(L("settings.cancel"), () => done(false), outline: true),
                    AccentButton(Label("continue"), Continue).Height(24)).Justify(Justify.End).Gap(8)).AlignItems(Align.Stretch).Gap(12);
        });
        if (confirmed) await ManageSourceHostDialog(address, currentKind, connect: true);
    }

    private Task SourceHost(string host, string kind)
    {
        Command("refresh_host_credentials");
        return ManageSourceHostDialog(host, kind, page: Design.Compact);
    }

    private async Task ManageSourceHostDialog(string host, string kind, bool connect = false, bool page = false)
    {
        JsonNode? Status() => Settings?["source_control"]?["status"]?[host];
        JsonNode? Config() => Settings?["source_control"]?["hosts"]?[host];
        bool Added() => host != GitPublicHost(kind) && ((bool?)Status()?["added"] ?? Config() != null);
        string pr = L("pull_requests.noun." + GitKindKey(kind));
        var token = new Signal<string>("");
        var email = new Signal<string>("");
        var apiToken = new Signal<bool>(Status()?["source"]?["type"]?.ToString() != "saved_bearer");
        var replacing = new Signal<bool>(false);
        var verifying = new Signal<bool>(false);
        var accepted = new Signal<JsonNode?>(null);
        var hostWindow = WindowHost!.AppWindow;
        string Label(string key) => L("source_control." + key).Replace("%{host}", host).Replace("%{pr}", pr);
        Node Note(string text) => Text(text).FontSize(page ? 14 : 12).LineHeight(page ? 20 : 16).Color(Design.Muted).Wrap();
        Node Field(string label, string value) => Row(Text(Label(label)).Width(56).FontSize(page ? 14 : 12)
                .LineHeight(page ? 20 : 16).Color(Design.Muted),
            Text(value).FontSize(page ? 14 : 12).LineHeight(page ? 20 : 16).Wrap().Grow()).Gap(12).AlignItems(Align.Center);
        Node Link(string key, Action click) => Row(Text(Label(key)).FontSize(16))
            .Height(page ? 52 : 24).AlignItems(Align.Center).Justify(page ? Justify.Center : Justify.Start)
            .Foreground(page ? Design.DangerFill : Design.Negative).AccessibleName(Label(key)).Clickable(click).Focusable();
        Node Header() => Row(Design.Icon(GitKindIcon(kind), 18),
                Column(Text(connect ? Label("connect_title") : host).FontSize(18).FontWeight(500),
                    Note(GitKindName(kind) + (Added() ? " · " + Label("origin_added") : ""))).Gap(1))
            .Gap(12).AlignItems(Align.Center).Padding(0, 5);
        Fuju.Scope? editorScope = null;
        IEnumerable<Node> Rows(Action<bool> done)
        {
            JsonNode? status = Status(), config = Config(), source = status?["source"];
            string? sourceType = (string?)source?["type"];
            bool enabled = (bool?)config?["enabled"] ?? true;
            var state = Column(Field("field_status", GitHostStatus(status, enabled))).AlignItems(Align.Stretch).Gap(4);
            if (source != null) state.Add(Field("field_source", GitSourceLabel(source)));
            if ((string?)status?["login"] is { Length: > 0 } login) state.Add(Field("field_account", "@" + login));
            var rows = new List<Node>();
            if (!connect) rows.Add(state);
            var footer = Row().AlignItems(Align.Center).Gap(8);
            var dangers = Column().AlignItems(Align.Stretch);
            void AddDanger(Node action)
            {
                if (!page) { footer.Add(action); return; }
                if (!dangers.Children.IsEmpty) dangers.Add(SettingsDivider());
                dangers.Add(action);
            }
            if (accepted.Value is {} verification)
            {
                var account = verification["account"];
                string accountText = account?["login"] is {} handle ? Label(account["name"] == null ? "connected_as" : "connected_as_named")
                    .Replace("%{login}", "@" + handle).Replace("%{name}", (string?)account["name"] ?? "") : Label("connected");
                rows.Add(Column(Row(Design.Icon("check", 14), Text(accountText).FontSize(14)).Gap(8).Foreground(Design.Positive),
                    Note(Label("connected_body"))).Gap(6));
                if (!page)
                {
                    footer.Add(Spacer().Grow());
                    footer.Add(AccentButton(Label("done"), () => done(true)).Height(24));
                    rows.Add(footer);
                }
                return rows;
            }

            if (sourceType == "cli" && status?["accounts"] is JsonArray { Count: > 1 } accounts)
            {
                var options = Entries(accounts).Select(v => v.ToString()).Prepend("").ToArray();
                rows.Add(SettingRow("source_control.active_account", ComboBox(() => (string?)config?["account"] ?? "",
                    value => PatchSetting("source_control_host", new JsonObject { ["host"] = host, ["kind"] = kind,
                        ["account"] = OptionalValue(value), ["enabled"] = enabled }), () => options,
                    value => value, value => value.Length == 0 ? Label("active_account") : "@" + value)));
            }
            if (sourceType == "env") rows.Add(Note(Label("env_note").Replace("%{name}", (string?)source?["name"] ?? "")));
            if ((bool?)status?["env_overrides_account"] == true) rows.Add(Note(Label("env_override")));
            bool asks = connect || replacing.Value || sourceType is not ("cli" or "env");
            if (asks)
            {
                var credentials = Column().AlignItems(Align.Stretch).Gap(6);
                if (!connect) credentials.Add(Text(Label("new_token")).FontSize(12).LineHeight(16).Color(Design.Muted));
                var help = Column().AlignItems(Align.Start).Gap(6);
                if (kind == "bitbucket" && apiToken.Value)
                    credentials.Add(CollaborationField(TextField(() => email.Value, value => email.Value = value), 1, 1)
                        .Height(page ? 44 : 32).Placeholder(Label("bitbucket_email")).AccessibleName(Label("bitbucket_email_label")));
                credentials.Add(CollaborationField(PasswordBox(() => token.Value, value => token.Value = value), 1, 1)
                    .Height(page ? 44 : 32).Placeholder(Label(connect ? "token_placeholder" : "token_placeholder_new")).AccessibleName(Label(connect ? "token_label" : "new_token")));
                credentials.Add(Note(Label("token_kept")));
                if (kind == "bitbucket")
                {
                    help.Add(CollaborationMenu(() => Label(apiToken.Value ? "bitbucket_api_token" : "bitbucket_access_token"),
                        [RadioMenuFlyoutItem(Label("bitbucket_api_token"), () => apiToken.Value, () => apiToken.Value = true),
                        RadioMenuFlyoutItem(Label("bitbucket_access_token"), () => !apiToken.Value, () => apiToken.Value = false)]));
                    help.Add(Note(Label(apiToken.Value ? "bitbucket_api_desc" : "bitbucket_access_desc")));
                }
                else if (Entries(status?["token_scopes"]).Any())
                {
                    var chips = Wrap(Note(Label("scopes_needed"))).AlignItems(Align.Center).Gap(4);
                    foreach (var scope in Entries(status?["token_scopes"]))
                        chips.Add(Text(scope.ToString()).Font(Design.Mono).FontSize(12).LineHeight(16).Padding(8, 1)
                            .Background(Design.Secondary).CornerRadius(6));
                    help.Add(chips);
                }
                string urlField = kind == "bitbucket" && !apiToken.Value ? "access_token_url" : "token_url";
                if (Uri.TryCreate((string?)status?[urlField], UriKind.Absolute, out var uri) && uri.Scheme == "https")
                {
                    string linkLabel = Label(kind == "bitbucket" ? (apiToken.Value ? "bitbucket_api_link" : "bitbucket_access_link") : "open_token_page");
                    help.Add(Row(Design.Icon("external-link", 12), Text(linkLabel).FontSize(16).LineHeight(24))
                        .AlignItems(Align.Center).Gap(4).Padding(6, 0).Focusable()
                        .AccessibleName(linkLabel).Clickable(() => _ = OpenExternal(uri.AbsoluteUri)));
                }
                if (connect)
                {
                    Node Step(string index, string label, Node content) => Row(
                        Row(Text(index).FontSize(12).Color(Design.Muted)).AlignItems(Align.Center).Justify(Justify.Center)
                            .Width(20).Height(20).CornerRadius(10).Background(Design.Secondary),
                        Column(Text(label).FontSize(14).LineHeight(20), content).Grow().AlignItems(Align.Stretch).Gap(6))
                        .AlignItems(Align.Start).Gap(12);
                    rows.Add(Step("1", Label("connect_step_token"), help));
                    rows.Add(Step("2", Label("token_field"), credentials));
                    if ((string?)status?["problem"]?["type"] == "not_signed_in" &&
                        (string?)status?["problem"]?["command"] is { Length: > 0 } command)
                    {
                        string tool = (string?)status?["problem"]?["tool"] ?? "";
                        rows.Add(Column(Note(Label("cli_alternative").Replace("%{tool}", tool)), Row(
                            Text(command).Font(Design.Mono).FontSize(12).Grow(),
                            Design.IconButton("copy", L("edit_menu.copy"), () => { if (window.Clipboard != null) _ = window.Clipboard.SetTextAsync(command); }, 12, 24))
                            .Gap(8).AlignItems(Align.Center)).Padding(8).Gap(4).Background(Design.Secondary).CornerRadius(8));
                    }
                }
                else { credentials.Add(help); rows.Add(credentials); }
            }
            else rows.Add(Column(SubtleButton(Label("use_token_instead"), () => replacing.Value = true).AlignSelf(Align.Start),
                Note(Label("saved_first"))).AlignItems(Align.Stretch).Gap(2));
            if (sourceType == "cli") rows.Add(Note(Label("cli_logout_note").Replace("%{tool}", (string?)source?["tool"] ?? "")));

            string description = Label("use_desc") + (Added() ? "" : " " + Label("not_removable"));
            if (!connect) rows.Add(Row(Column(Text(Label("use_title")).FontSize(page ? 16 : 14).LineHeight(page ? 24 : 20),
                    Note(description)).Gap(2).AlignItems(Align.Stretch).Grow(),
                    SettingToggle("source_control.use_title", () => enabled, value => PatchSetting("source_control_host",
                        new JsonObject { ["host"] = host, ["kind"] = kind, ["enabled"] = value })))
                .Padding(page ? 13 : 12, page ? 11 : 10).AlignItems(Align.Center).Gap(12).CornerRadius(10)
                .Border(1, Design.Border).Background(Design.Popover));
            if ((bool?)status?["token_set"] == true)
            {
                string fallback = string.Join(" → ", Entries(status?["order"]).Where(s => (string?)s["type"] is "cli" or "env")
                    .Select(s => (string?)s["type"] == "env" ? (string?)s["name"] : GitSourceLabel(s)));
                AddDanger(Link("disconnect", () => _ = ConfirmSetting(Label("disconnect_title"),
                    fallback.Length == 0 ? Label("disconnect_desc") : Label("disconnect_desc_fallback").Replace("%{order}", fallback),
                    "source_control.disconnect_confirm", () => Command("set_host_token", new() { ["host"] = host, ["token"] = null }), danger: true)));
            }
            if (!connect && Added()) AddDanger(Link("remove_host", () => _ = ConfirmSetting(Label("remove_title"), Label("remove_desc"),
                "source_control.remove", () => { PatchSetting("remove_source_control_host", new JsonObject { ["host"] = host }); done(true); }, danger: true)));
            if (!page) footer.Add(Spacer().Grow());
            if (asks)
            {
                if (!page) footer.Add(Button(L("settings.cancel"), () => done(false)).Height(24).FontSize(16));
                bool CanVerify() => !verifying.Value && !string.IsNullOrWhiteSpace(token.Value) &&
                    (kind != "bitbucket" || !apiToken.Value || !string.IsNullOrWhiteSpace(email.Value));
                async Task Verify()
                {
                    if (!CanVerify()) return;
                    string value = token.Value.Trim();
                    string? address = kind == "bitbucket" && apiToken.Value ? email.Value.Trim() : null;
                    verifying.Value = true;
                    JsonNode? result = null;
                    try { result = await SaveSourceToken(host, value, address).ConfigureAwait(false); }
                    catch (Exception ex) when (ex is IOException or OperationCanceledException)
                    {
                        if (ex is IOException) hostWindow.Post(() => Error = ex.Message);
                    }
                    hostWindow.Post(() =>
                    {
                        if (Unmounted.IsCancellationRequested) return;
                        verifying.Value = false;
                        if ((string?)result?["type"] == "accepted") accepted.Value = result;
                    });
                }
                string verifyLabel = Label(verifying.Value ? "verifying" : connect ? "verify_connect" : "verify_save");
                var verify = Row(Text(verifyLabel).FontSize(16).Color(Color.White)).AlignItems(Align.Center)
                    .Justify(Justify.Center).Padding(10, 0).Height(page ? 44 : 24).CornerRadius(10).Background(Design.Blue)
                    .Role(Fuju.Accessibility.SemanticRole.Button).AccessibleName(verifyLabel)
                    .Clickable(() => { editorScope?.Run(() => { _ = Verify(); }); }).Focusable().Enabled(CanVerify).Opacity(() => CanVerify() ? 1 : .5f);
                if (page) rows.Add(verify); else footer.Add(verify);
            }
            else if (!page) footer.Add(AccentButton(Label("done"), () => done(true)).Height(24));
            if (!page) rows.Add(footer);
            if (!dangers.Children.IsEmpty) rows.Add(SettingsCard(dangers));
            return rows;
        }
        Node Body(Action<bool> done)
        {
            editorScope = Fuju.Scope.CurrentScope;
            var platform = new Signal<(JsonNode? Status, JsonNode? Config)>((Status(), Config()));
            Effect.Start(() =>
            {
                _ = SettingsRevision;
                var previous = platform.Peek();
                var status = Status();
                var config = Config();
                if (!JsonNode.DeepEquals(previous.Status, status) || !JsonNode.DeepEquals(previous.Config, config))
                    platform.Value = (status, config);
            });
            return Dynamic(() =>
            {
                _ = platform.Value;
                return Column(Rows(done).ToArray()).AlignItems(Align.Stretch).Gap(16);
            }).Padding(0, page ? 0 : 4, 0, 0);
        }
        if (page)
        {
            SettingsNestedTitle = host;
            SettingsNested = () => Body(_ => SettingsNested = null);
        }
        else await SettingsDialog(connect ? Label("connect_title") : host, Body, titleContent: Header);
    }

    private async Task<JsonNode?> SaveSourceToken(string host, string token, string? email)
    {
        var credentials = new JsonObject { ["host"] = host, ["token"] = token, ["email"] = email };
        var response = await SendCommand("verify_host_token", credentials.DeepClone().AsObject());
        if ((string?)response?["type"] != "token_check") return null;
        var result = response?["content"];
        string? outcome = (string?)result?["type"];
        if (outcome == "accepted") return result;
        string message = L(outcome switch
        {
            "rejected" => "source_control.check_rejected",
            "missing_scopes" => "source_control.check_missing_scopes",
            "unreachable" => "source_control.check_unreachable",
            "unreadable" => "source_control.check_unreadable",
            _ => "source_control.check_unconfirmed"
        }).Replace("%{host}", host).Replace("%{status}", result?["status"]?.ToString() ?? "")
          .Replace("%{scopes}", string.Join(", ", Entries(result?["scopes"]).Select(n => n.ToString())))
          .Replace("%{error}", result?["error"]?.ToString() ?? "");
        if (outcome is "rejected" or "missing_scopes") Error = message;
        else await ConfirmSetting(host, message, "source_control.save_anyway", () => Command("set_host_token", credentials));
        return result;
    }
}
