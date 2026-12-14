using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private async Task HarnessLogin(string kind, string id, string name, bool start)
    {
        var args = new JsonObject { ["profile_id"] = id };
        void Begin() => Command("start_provider_login", args.DeepClone().AsObject());
        if (start) Begin();
        bool seen = false;
        bool success = await SettingsDialog(L("providers.login.title").Replace("%{name}", name), close =>
        {
            var code = TextField().Placeholder(L("providers.login.code_hint")).AccessibleName(L("providers.login.code"));
            void Submit()
            {
                string value = code.Text.Trim();
                if (value.Length == 0) return;
                code.Text = "";
                Command("submit_provider_login_code", new() { ["profile_id"] = id, ["code"] = value });
            }
            code.OnKeyDown(e => { if (e.Key == Key.Enter) { Submit(); e.Handled = true; } });
            return Dynamic(() =>
            {
                _ = SettingsRevision;
                var snapshot = Providers?["provider_snapshots"]?[id];
                var login = snapshot?["login"];
                string? state = ((string?)login?["type"])?.Replace("_", "").ToLowerInvariant();
                if (login != null) seen = true;
                if (seen && login == null && string.Equals((string?)snapshot?["auth"]?["status"], "authenticated", StringComparison.OrdinalIgnoreCase))
                    window.Post(() => close(true));
                var body = Column().AlignItems(Align.Stretch).Gap(16);
                var actions = Row(SubtleButton(L("settings.cancel"), () => close(false))).Justify(Justify.End).AlignItems(Align.Center).Gap(8);
                if (state is "awaitingcode" or "awaitingdevice")
                {
                    var data = login?["content"];
                    bool device = state == "awaitingdevice";
                    body.Add(SettingsDetailText(L(device ? "providers.login.device_instructions" : "providers.login.instructions")));
                    if (device && (string?)data?["code"] is {} deviceCode)
                        body.Add(Row(Text(deviceCode).Font(Design.Mono).FontSize(16), SubtleButton(L("providers.login.copy_code"), () =>
                            { if (window.Clipboard != null) _ = window.Clipboard.SetTextAsync(deviceCode); })).AlignItems(Align.Center).Gap(8));
                    if (Uri.TryCreate((string?)data?["url"], UriKind.Absolute, out var url) && url.Scheme is "http" or "https")
                    {
                        var links = Row(Button(L("providers.login.open_browser"), () => _ = OpenExternal(url.AbsoluteUri))).Gap(8);
                        if (!device) links.Add(SubtleButton(L("providers.login.copy_link"), () =>
                            { if (window.Clipboard != null) _ = window.Clipboard.SetTextAsync(url.AbsoluteUri); }));
                        body.Add(links);
                    }
                    if (!device)
                    {
                        body.Add(Column(SettingsCaption(L("providers.login.code")), code).AlignItems(Align.Stretch).Gap(6));
                        actions.Add(AccentButton(L("providers.login.continue"), Submit));
                    }
                }
                else if (state == "failed" || seen && login == null)
                {
                    if ((string?)login?["content"]?["message"] is {} reason)
                        body.Add(SettingsDetailText(L("providers.login.failed").Replace("%{message}", reason)).Color(Design.Negative));
                    actions.Add(AccentButton(L("providers.login.retry"), () => { seen = false; Begin(); }));
                }
                else body.Add(Row(Fuju.Fluent.FluentUI.ProgressRing().Width(16).Height(16),
                    SettingsDetailText(L("providers.login.waiting").Replace("%{name}", ProviderTitle(kind)))).AlignItems(Align.Center).Gap(8));
                body.Add(actions);
                return body;
            });
        }, compactSheet: true);
        if (!success) Command("cancel_provider_login", args.DeepClone().AsObject());
    }

    private string HarnessDiagnostic(JsonNode harness, JsonNode? snapshot)
    {
        if ((string?)snapshot?["message"] is {} message && message.Trim().Length > 0) return message.Trim();
        string? command = (string?)harness["sign_in_command"];
        var key = ((string?)snapshot?["diagnostic"])?.Replace("_", "").ToLowerInvariant() switch
        {
            "missingcli" => "providers.probe.missing", "failedcli" => "providers.probe.failed_run",
            "unauthenticated" when (bool?)harness["account_login"] == true => "providers.probe.signed_out_here",
            "unauthenticated" => command == null ? "providers.probe.signed_out_provider" : "providers.probe.signed_out_command",
            "indeterminateauth" => "providers.probe.indeterminate_auth", "sharedcredentials" => "providers.status.shared_credentials",
            "missingapikey" => "providers.probe.missing_key", _ => null
        };
        return key == null ? "" : L(key).Replace("%{binary}", (string?)harness["binary_name"] ?? "").Replace("%{command}", command ?? "")
            .Replace("%{variable}", (string?)harness["endpoint"]?["key_env"] ?? "");
    }
}
