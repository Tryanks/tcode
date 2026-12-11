using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node SourceControlSettings() => Column(
        SettingFootnote(L("source_control.description")), SettingsCaption(L("settings.hosts_section")),
        SettingsCard(Column(DataSettings(() =>
        {
            JsonNode? git = Settings?["source_control"];
            return Fields(git?["hosts"]).Concat(Fields(git?["status"])).Select(kv => kv.Key).Append("github.com")
                .Distinct().Order(StringComparer.OrdinalIgnoreCase).Select(host =>
                {
                    JsonNode? status = git?["status"]?[host];
                    JsonNode? configured = git?["hosts"]?[host];
                    string kind = (string?)(configured?["kind"] ?? status?["kind"]) ?? "github";
                    string mark = kind is "azure" or "azure_devops" ? "azure-devops" : kind == "gitea" ? "forgejo" : kind;
                    var problem = status?["problem"];
                    string? source = (string?)(status?["source"]?["name"] ?? status?["source"]?["tool"]);
                    string state = L((bool?)configured?["enabled"] == false ? "source_control.paused" :
                        (string?)problem?["type"] switch
                        {
                            "rejected" => "source_control.rejected", "unverified" => "source_control.unverified",
                            "not_signed_in" => "source_control.not_signed_in", "cli_failed" => "source_control.cli_failed",
                            "credentials_unreadable" => "source_control.credentials_unreadable",
                            _ => status?["source"] == null ? "source_control.not_connected" : "source_control.connected"
                        }).Replace("%{tool}", (string?)problem?["tool"] ?? "").Replace("%{error}", (string?)problem?["error"] ?? "");
                    if (status?["login"] is {} login) state += " · @" + login;
                    if (source != null) state += " · " + source;
                    bool connect = (bool?)configured?["enabled"] != false && status?["source"] == null &&
                        (string?)problem?["type"] is not ("rejected" or "unverified" or "credentials_unreadable");
                    async Task Open() { if (connect) await VerifySourceToken(host, kind); else await SourceHost(host, kind); }
                    var body = Row(Design.Icon(mark, 18), Column(Text(host).FontSize(14), Text(state).FontSize(12).Color(Design.Muted).Wrap())
                        .AlignItems(Align.Stretch).Gap(2).Grow()).AlignItems(Align.Center).Gap(12).Grow()
                        .Clickable(async () => await Open()).AccessibleName(host);
                    var button = connect ? AccentButton(L("source_control.connect"), async () => await Open()) :
                        SubtleButton(L("source_control.manage"), async () => await Open());
                    return Row(body, Text(GitKindName(kind)).FontSize(11).Color(Design.Muted), button)
                        .Padding(12, 10).Gap(10).AlignItems(Align.Center).MinHeight(44);
                });
        }), Row(Design.Icon("plus"), Text(L("source_control.add_host_menu")).FontSize(14))
            .AlignItems(Align.Center).Gap(8).Padding(12).Foreground(Design.Blue).Clickable(AddSourceHost)
            .AccessibleName(L("source_control.add_host_menu"))).AlignItems(Align.Stretch)),
        SettingFootnote(L("source_control.detection_note")),
        SettingGroup("source_control.merge_section", SettingSwitch("source_control.remove_agent_credits",
            "remove_agent_credits_on_merge", "remove_agent_credits_on_merge"))).AlignItems(Align.Stretch).Gap(12);

    private static readonly string[] GitKinds = ["github", "forgejo", "gitea", "gitlab", "bitbucket", "azure"];
    private static string GitKindName(string kind) => kind switch
    {
        "github" => "GitHub", "forgejo" => "Forgejo", "gitea" => "Gitea", "gitlab" => "GitLab",
        "bitbucket" => "Bitbucket", "azure" => "Azure DevOps", _ => kind
    };
    private static string GitKindKey(string kind) => kind == "azure" ? "azure_devops" : kind;
    private static string GitKindIcon(string kind) => kind switch { "azure" => "azure-devops", "gitea" => "forgejo", _ => kind };

    private async Task AddSourceHost()
    {
        var kind = new Signal<string>(GitKinds[0]);
        var host = TextField("github.com");
        string DefaultHost(string k) => k switch { "github" => "github.com", "forgejo" => "codeberg.org", "gitea" => "gitea.com",
            "gitlab" => "gitlab.com", "bitbucket" => "bitbucket.org", _ => "" };
        var choices = Column().AlignItems(Align.Stretch).Gap(6);
        foreach (var group in GitKinds.Chunk(Design.Compact ? 2 : 3))
            choices.Add(Row(group.Select(key => (Node)Column(Row(Design.Icon(GitKindIcon(key), 15),
                    Text(GitKindName(key)).FontSize(14)).Gap(6).AlignItems(Align.Center),
                Text(L("source_control.cover_" + GitKindKey(key))).FontSize(12).Color(Design.Muted).Wrap())
                .Gap(4).Padding(8).Grow().Border(1, Design.Border).CornerRadius(6)
                .Background(() => window.Theme.Get(kind.Value == key ? Design.Active : Design.Popover))
                .AccessibleName(GitKindName(key)).Clickable(() => { kind.Value = key; host.Text = DefaultHost(key); })).ToArray()).Gap(6));
        var body = Column(Text(L("source_control.kind_label")).FontSize(12).Color(Design.Muted), choices,
            Text(() => L(kind.Value == "azure" ? "source_control.organization_label" : "source_control.host_label")).FontSize(12).Color(Design.Muted),
            host.AccessibleName(L("source_control.host_label")), Text(() => L("source_control.note_" + GitKindKey(kind.Value))).FontSize(12).Color(Design.Muted).Wrap())
            .AlignItems(Align.Stretch).Gap(8);
        if (await Form(L("source_control.add_host"), body, "source_control.continue") && OptionalValue(host.Text) is {} name)
        {
            if (kind.Value == "azure" && !name.Contains('.') && !name.Contains('/')) name = "dev.azure.com/" + name;
            PatchSetting("source_control_host", new JsonObject { ["host"] = name, ["kind"] = kind.Value, ["enabled"] = true });
        }
    }

    private async Task SourceHost(string host, string kind)
    {
        Command("refresh_host_credentials");
        Node Body(Action<bool> done) => DataSettings(() =>
        {
            JsonNode? status = Settings?["source_control"]?["status"]?[host];
            JsonNode? configured = Settings?["source_control"]?["hosts"]?[host];
            bool enabled = (bool?)configured?["enabled"] ?? true;
            string state = L(!enabled ? "source_control.paused" : status?["source"] == null ? "source_control.not_connected" : "source_control.connected");
            string pr = L("pull_requests.noun." + GitKindKey(kind));
            var token = PasswordBox().Placeholder(L("source_control.token_placeholder_new")).AccessibleName(L("source_control.new_token"));
            var credential = Column(Text(L("source_control.new_token")).FontSize(14), token, SettingFootnote(L("source_control.token_kept")))
                .AlignItems(Align.Stretch).Gap(4);
            if (Entries(status?["token_scopes"]).Select(s => s.ToString()).ToArray() is { Length: > 0 } scopes)
                credential.Add(Text(L("source_control.scopes_needed") + "  " + string.Join("   ", scopes)).Font(Design.Mono).FontSize(12).Color(Design.Muted));
            if ((string?)status?["token_url"] is { Length: > 0 } url && Uri.TryCreate(url, UriKind.Absolute, out var uri) && uri.Scheme == "https")
                credential.Add(SubtleButton(L("source_control.open_token_page").Replace("%{host}", host), () => _ = OpenExternal(uri.AbsoluteUri)).AlignSelf(Align.Start));
            var rows = new List<Node> {
                SettingFootnote(GitKindName(kind) + ((bool?)status?["added"] == true ? " · " + L("source_control.origin_added") : "")),
                SettingsCard(Row(Text(L("source_control.field_status")).FontSize(14).Grow(), Text(state).FontSize(14))
                    .Padding(12).AlignItems(Align.Center)), credential.Padding(0, 12),
                SettingsCard(Row(Column(Text(L("source_control.use_title")).FontSize(14), Text(L("source_control.use_desc")
                        .Replace("%{pr}", pr).Replace("%{host}", host)).FontSize(12).Color(Design.Muted).Wrap())
                    .AlignItems(Align.Stretch).Grow(), SettingToggle("source_control.use_title", () => enabled,
                    v => PatchSetting("source_control_host", new JsonObject { ["host"] = host, ["kind"] = kind, ["enabled"] = v })))
                    .Gap(12).Padding(12).AlignItems(Align.Center)) };
            if (status?["accounts"] is JsonArray { Count: > 0 } accounts)
                rows.Add(SettingRow("source_control.active_account", ComboBox(() => (string?)configured?["account"] ?? "",
                    account => PatchSetting("source_control_host", new JsonObject { ["host"] = host, ["kind"] = kind,
                        ["account"] = OptionalValue(account), ["enabled"] = (bool?)configured?["enabled"] ?? true }),
                    () => new[]{""}.Concat(Entries(accounts).Select(x => x.ToString())), value => value,
                    value => value.Length == 0 ? L("model_picker.automatic") : value)));
            if ((bool?)status?["token_set"] == true)
                rows.Add(SubtleButton(L("source_control.remove") + " " + L("source_control.token_field"), async () =>
                    await ConfirmSetting(L("source_control.remove"), host, "source_control.remove", () =>
                        Command("set_host_token", new() { ["host"] = host, ["token"] = null }))));
            if (configured != null) rows.Add(SubtleButton(L("source_control.remove_host"), async () =>
                await ConfirmSetting(L("source_control.remove_title").Replace("%{host}", host), host, "source_control.remove", () =>
                {
                    PatchSetting("remove_source_control_host", new JsonObject { ["host"] = host });
                    done(true);
                })));
            var verify = AccentButton(L("source_control.verify_save"), async () =>
            {
                if (token.Text.Length > 0) await SaveSourceToken(host, token.Text, null);
            }).Enabled(() => token.Text.Length > 0);
            if (Design.Compact)
            {
                rows.RemoveAt(0);
                rows[0] = Row(Text(L("source_control.field_status")).FontSize(14).Color(Design.Muted), Text(state).FontSize(16))
                    .Gap(24).Padding(0, 4).AlignItems(Align.Center);
                var remove = configured == null ? null : rows[^1];
                if (remove != null) rows.RemoveAt(rows.Count - 1);
                rows.Add(verify.Height(44).AlignSelf(Align.Stretch));
                if (remove != null) rows.Add(SettingsCard(remove.Height(52).AlignSelf(Align.Stretch).Foreground(Design.Negative)));
            }
            else rows.Add(Row(SubtleButton(L("settings.cancel"), () => done(false)), verify).Justify(Justify.End).Gap(8));
            return rows;
        }, 10);
        if (Design.Compact)
        {
            SettingsNestedTitle = host;
            SettingsNested = () => Body(_ => SettingsNested = null);
        }
        else await SettingsDialog(host, Body);
    }

    private async Task VerifySourceToken(string host, string kind)
    {
        var token = PasswordBox().Header(L("source_control.token_field"));
        var email = TextField().Header(L("source_control.bitbucket_email"));
        var status = Settings?["source_control"]?["status"]?[host];
        var body = Column(Text(L("source_control.connect_step_token").Replace("%{host}", host)).FontSize(14).Wrap());
        if (Entries(status?["token_scopes"]).Select(s => s.ToString()).ToArray() is { Length: > 0 } scopes)
            body.Add(Text(L("source_control.scopes_needed") + " · " + string.Join(", ", scopes)).FontSize(12).Color(Design.Muted).Wrap());
        if ((string?)status?["token_url"] is { Length: > 0 } url && Uri.TryCreate(url, UriKind.Absolute, out var uri) && uri.Scheme == "https")
            body.Add(SubtleButton(L("source_control.open_token_page").Replace("%{host}", host), () => _ = OpenExternal(uri.AbsoluteUri)));
        body.Add(token);
        if (kind == "bitbucket") body.Add(email);
        body.Add(SettingFootnote(L("source_control.token_kept")));
        body.AlignItems(Align.Stretch).Gap(10);
        if (!await Form(L("source_control.connect_title").Replace("%{host}", host),
            body, "source_control.verify_connect") || token.Text.Length == 0) return;
        await SaveSourceToken(host, token.Text, OptionalValue(email.Text));
    }

    private async Task SaveSourceToken(string host, string token, string? email)
    {
        var credentials = new JsonObject { ["host"] = host, ["token"] = token, ["email"] = email };
        var response = await SendCommand("verify_host_token", credentials.DeepClone().AsObject());
        if ((string?)response?["type"] != "token_check") return;
        var result = response?["content"];
        string? outcome = (string?)result?["type"];
        if (outcome == "accepted") return;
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
    }
}
