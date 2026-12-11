using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node SourceControlSettings() => Column(Text(L("source_control.description")).Wrap(),
        Button(L("source_control.add_host"), async ct =>
        {
            var host = TextField().Header(L("source_control.host_label"));
            var kind = new Signal<string>("github");
            var picker = ComboBox(() => kind.Value, v => kind.Value = v,
                ["github", "forgejo", "gitea", "gitlab", "bitbucket", "azure"]).AccessibleName(L("source_control.kind_label"));
            if (await Form(L("source_control.add_host"), Column(picker, host).Gap(8), "source_control.add_host")
                && OptionalValue(host.Text) is { } name)
                PatchSetting("source_control_host", new JsonObject { ["host"] = name, ["kind"] = kind.Value, ["enabled"] = true });
        }),
        Button(L("providers.refresh"), () => Command("refresh_host_credentials")),
        DataSettings(() =>
        {
            JsonNode? git = Settings?["source_control"];
            return Fields(git?["hosts"]).Concat(Fields(git?["status"])).Select(kv => kv.Key)
                .Distinct().Order(StringComparer.OrdinalIgnoreCase).Select(host =>
                {
                    JsonNode? status = git?["status"]?[host];
                    JsonNode? configured = git?["hosts"]?[host];
                    string kind = (string?)(configured?["kind"] ?? status?["kind"]) ?? "github";
                    var rows = new List<Node> { Text(host).FontSize(18) };
                    if (status?["login"] is { } account) rows.Add(Text(account.ToString()));
                    rows.Add(ToggleSwitch(host, () => (bool?)configured?["enabled"] ?? true, v =>
                        PatchSetting("source_control_host", new JsonObject { ["host"] = host, ["kind"] = kind, ["enabled"] = v })));
                    rows.Add(Button(L("source_control.connect"), async ct => await VerifySourceToken(host, kind)));
                    if ((bool?)status?["token_set"] == true)
                        rows.Add(Button(L("source_control.remove") + " " + L("source_control.token_field"), async ct =>
                            await ConfirmSetting(L("source_control.remove"), host, "source_control.remove", () =>
                                Command("set_host_token", new() { ["host"] = host, ["token"] = null }))));
                    if (configured != null)
                        rows.Add(Button(L("source_control.remove_host"), async ct => await ConfirmSetting(
                            L("source_control.remove_title").Replace("%{host}", host), host, "source_control.remove", () =>
                                PatchSetting("remove_source_control_host", new JsonObject { ["host"] = host }))));
                    return Column(rows.ToArray()).Gap(6);
                });
        })).Gap(10);

    private async Task VerifySourceToken(string host, string kind)
    {
        var token = PasswordBox().Header(L("source_control.token_field"));
        var email = TextField().Header(L("source_control.bitbucket_email"));
        var body = kind == "bitbucket" ? Column(token, email).Gap(8) : Column(token);
        if (!await Form(L("source_control.connect_title").Replace("%{host}", host),
            body, "source_control.verify_save") || token.Text.Length == 0) return;
        var credentials = new JsonObject { ["host"] = host, ["token"] = token.Text, ["email"] = OptionalValue(email.Text) };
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
