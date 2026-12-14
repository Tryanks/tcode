using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node WebAccess() => Dynamic(() =>
    {
        _ = SettingsRevision;
        if (!IsLocalHost || Common.BrowserAccess is not JsonObject state) return Stack();
        bool enabled = (bool?)state["enabled"] == true;
        bool configured = (bool?)state["configured"] == true;
        var rows = new List<Node>
        {
            SettingToggle("web_access.title", () => enabled, v => _ = ConfigureBrowser(v ? "enable" : "disable"), includeLabel: true)
        };
        if ((string?)state["error"] is { } error) rows.Add(SettingsDetailText(error).Color(Design.Negative).Padding(12));
        if ((string?)state["address"] is { } address && (string?)state["fingerprint"] is { } fingerprint)
        {
            rows.Add(SettingsDivider());
            rows.Add(Row(Column(SettingsBodyText(address).Wrap(), SettingsDetailText("SHA-256 · " + fingerprint).Wrap())
                .AlignItems(Align.Stretch).Grow().Gap(6),
                Button(L("web_access.copy"), async ct =>
                {
                    if (window.Clipboard != null) await window.Clipboard.SetTextAsync(address);
                })).Gap(12).AlignItems(Align.Center).Padding(12));
        }
        rows.Add(SettingsDivider());
        rows.Add(SettingRow("web_access.password.title", Button(L(configured ? "web_access.change" : "web_auth.setup"),
            async ct => await BrowserPassword(configured))));
        foreach (var device in Entries(state["devices"]))
        {
            var id = Field(device, "id");
            var name = Field(device, "name");
            var created = DateTimeOffset.FromUnixTimeSeconds((long?)device["created_unix"] ?? 0).ToLocalTime();
            var status = L((bool?)device["online"] == true ? "web_access.connected" : "remote.path.offline");
            rows.Add(SettingsDivider());
            rows.Add(Row(Column(SettingsBodyText(name), SettingsDetailText($"{status} · {created:g}")).Gap(4).Grow(),
                Button(L("remote.devices.revoke"), async ct =>
                {
                    if (await Dialog.Show(L("remote.devices.revoke_title").Replace("%{name}", name),
                        L("web_access.revoke"), L("remote.devices.revoke"), close: L("settings.cancel")) ==
                        ContentDialogResult.Primary) await ConfigureBrowser("revoke", id: id);
                })).AlignItems(Align.Center).Gap(8).Padding(12));
        }
        return SettingGroup("web_access.section", rows.ToArray());
    });

    private async Task ConfigureBrowser(string action, string? password = null, string? id = null)
    {
        if (!IsLocalHost || !HasHostSettings) return;
        var fields = new JsonObject { ["action"] = action };
        if (id != null) fields["id"] = id;
        if (password != null)
        {
            fields["password"] = password;
            fields["revoke"] = true;
        }
        await SendCommand("configure_browser", fields);
    }

    private async Task BrowserPassword(bool change)
    {
        var password = PasswordBox().AccessibleName(L("web_auth.password")).Placeholder(L("web_auth.password"));
        var confirm = PasswordBox().AccessibleName(L("web_auth.confirm")).Placeholder(L("web_auth.confirm"));
        var form = Column(SettingsDetailText(L("web_access.password.description")), password, confirm)
            .AlignItems(Align.Stretch).Gap(10);
        if (!await Form(L(change ? "web_access.change" : "web_auth.setup"), form)) return;
        if (password.Text != confirm.Text) { await ShowWorkspaceNotice(L("web_auth.mismatch")); return; }
        if (password.Text.EnumerateRunes().Count() < 8 || Encoding.UTF8.GetByteCount(password.Text) > 1024)
        {
            await ShowWorkspaceNotice(L("web_auth.minimum"));
            return;
        }
        await ConfigureBrowser("set_password", password.Text);
    }

#if TCODE_BROWSER
    private Node WebSession() => SettingGroup("web_access.section", Row(SettingsBodyText(Connection.BrowserDeviceName).Grow(),
        Button(L("web_access.logout"), async ct =>
        {
            try { await BrowserSession.SignOutAsync(Unmounted); }
            catch (Exception) when (!Unmounted.IsCancellationRequested) { Error = L("web_auth.network"); }
        })).Padding(12).Gap(8).AlignItems(Align.Center));
#endif
}
