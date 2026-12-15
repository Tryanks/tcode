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
        if (enabled && configured)
        {
            var choices = Entries(Hosting?["spaces"]).Select(space =>
            {
                var id = Field(space, "id");
                var name = Field(space, "name");
                return MenuFlyoutItem(name, () => _ = BrowserInvite(id, name));
            }).Prepend(MenuFlyoutItem(L("web_access.view"), () => _ = BrowserInvite(null, L("web_access.view")))).ToArray();
            rows.Add(SettingsDivider());
            rows.Add(SettingRow("web_access.guest.title", DropDownButton(L("web_access.invite"), choices)));
            if ((long?)state["invite_expires_unix"] is { } expiry)
            {
                string time = DateTimeOffset.FromUnixTimeSeconds(expiry).ToLocalTime().ToString("t");
                rows.Add(Row(SettingsDetailText(L("web_access.pending").Replace("%{time}", time)).Grow(),
                    Button(L("web_access.cancel"), () => _ = ConfigureBrowser("cancel_invitation")))
                    .AlignItems(Align.Center).Gap(8).Padding(12));
            }
        }
        foreach (var device in Entries(state["devices"]))
        {
            var id = Field(device, "id");
            var name = Field(device, "name");
            var created = DateTimeOffset.FromUnixTimeSeconds((long?)device["created_unix"] ?? 0).ToLocalTime();
            var status = L((bool?)device["online"] == true ? "web_access.connected" : "remote.path.offline");
            var role = (string?)device["space_id"] is { } space
                ? (string?)HostedSpace(space)?["name"] ?? space
                : L((bool?)device["view_only"] == true ? "web_access.view" : "web_access.full");
            rows.Add(SettingsDivider());
            rows.Add(Row(Column(SettingsBodyText(name).Wrap(), SettingsDetailText($"{role} · {status} · {created:g}").Wrap()).Gap(4).Grow(),
                Button(L("remote.devices.revoke"), async ct =>
                {
                    if (await Dialog.Show(L("remote.devices.revoke_title").Replace("%{name}", name),
                        L("web_access.revoke"), L("remote.devices.revoke"), close: L("settings.cancel")) ==
                        ContentDialogResult.Primary) await ConfigureBrowser("revoke", id: id);
                })).AlignItems(Align.Center).Gap(8).Padding(12));
        }
        return SettingGroup("web_access.section", rows.ToArray());
    });

    private async Task BrowserInvite(string? space, string name)
    {
        if (!IsLocalHost || !HasHostSettings) return;
        try
        {
            var response = await Query("browser_invitation",
                new() { ["access"] = space == null ? "view" : "space", ["space_id"] = space });
            if ((string?)response?["content"]?["code"] is not { } code || Unmounted.IsCancellationRequested) return;
            await SettingsDialog(L("web_access.code"), close => Column(
                SettingsBodyText(name).Wrap(), SettingsDetailText(L("web_access.redeem")).Wrap(),
                TextField(code).ReadOnly(true).AccessibleName(L("web_access.code")),
                Row(AccentButton(L("edit_menu.copy"), async ct =>
                {
                    if (window.Clipboard != null)
                    {
                        await window.Clipboard.SetTextAsync(code);
                        close(true);
                    }
                }).Enabled(() => window.Clipboard != null)).Justify(Justify.End))
                .AlignItems(Align.Stretch).Gap(12));
        }
        catch (Exception error) when (!Unmounted.IsCancellationRequested) { Error = error.Message; }
    }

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
