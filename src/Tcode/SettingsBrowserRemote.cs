using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node BrowserRemoteSettings() => Show(() =>
    {
        _ = SettingsRevision;
        return Hosting != null;
    }, () => Column(SettingGroup("remote.host.section", PairingToggle(true)),
            Show(AcceptingPairings, () => SettingGroup("remote.invite.title", InvitationRow())),
            SettingGroup("remote.devices.section", PairedDeviceList())).AlignItems(Align.Stretch).Gap(24),
        () => Dynamic(() =>
        {
            _ = SettingsRevision;
            return SettingGroup("remote.host.section", SettingFootnote(HostingNotice()).Padding(12));
        }));

    private Node PairedDeviceList()
    {
        var state = new Signal<JsonNode?>(null);
        Effect.Start(() =>
        {
            _ = SettingsRevision;
            var before = state.Peek();
            var current = Hosting;
            if (!JsonNode.DeepEquals(before?["devices"], current?["devices"]) ||
                !JsonNode.DeepEquals(before?["spaces"], current?["spaces"]) ||
                !JsonNode.DeepEquals(before?["group"], current?["group"]) || (before == null) != (current == null))
                state.Value = current;
        });
        return Dynamic(() => Column(state.Value is { } host ? PairedDevices(host) : []).AlignItems(Align.Stretch));
    }

    private Node[] PairedDevices(JsonNode host)
    {
        var devices = new List<Node>();
        foreach (var device in Entries(host["devices"]))
        {
            if (devices.Count != 0) devices.Add(SettingsDivider());
            string id = Field(device, "id"), name = Field(device, "name");
            string platform = Field(device, "platform");
            var titles = Row(SettingsBodyText(platform.Length == 0 ? name : $"{name} · {platform}").Wrap().Grow())
                .AlignItems(Align.Center).Gap(8);
            string? spaceId = (string?)device["access"]?["content"]?["space_id"];
            string? spaceName = Entries(host["spaces"]).FirstOrDefault(s => Field(s, "id") == spaceId)?["name"]?.ToString();
            if (!string.IsNullOrEmpty(spaceName))
                titles.Add(Row(Design.Icon("users", 14), Text(spaceName).FontSize(12).LineHeight(16))
                    .AlignItems(Align.Center).Gap(4).Padding(8, 1).MaxWidth(160)
                    .Background(Design.MutedSurface).CornerRadius(10).Clip());
            var info = device["path"];
            string pathLabel = MachineRoute.From(info).Label(locale);
            var group = (string?)host["group"]?["name"];
            bool groupDevice = group != null && (string?)device["access"]?["type"] == "full" &&
                id.Length == 64 && id.All(char.IsAsciiHexDigit);
            var revoke = HostingActionButton("remote.devices.revoke", async () =>
            {
                string title = L(groupDevice ? "group.remove_device.title" : "remote.devices.revoke_title").Replace("%{name}", name);
                string body = L(groupDevice ? "group.remove_device.description" : "remote.devices.revoke_description").Replace("%{group}", group ?? "");
                if (await SettingsAlert(title, body, groupDevice ? "group.remove_device.action" : "remote.devices.revoke", danger: true))
                    await ChangeHosting("revoke_device", id);
            }, danger: true);
            var controls = Row(SettingsDetailText(pathLabel).Color(info == null ? Design.Muted : Design.SuccessFill),
                revoke).AlignItems(Align.Center).Gap(12);
            Node row = Design.Compact
                ? Column(titles, controls.AlignSelf(Align.Stretch).Justify(Justify.SpaceBetween)).AlignItems(Align.Stretch).Gap(8)
                : Row(titles.Grow(), controls).AlignItems(Align.Center).Gap(12);
            devices.Add(row.Padding(12, 10).MinHeight(44));
        }
        if (devices.Count == 0) devices.Add(SettingsDetailText(L("remote.devices.empty")).Padding(12));
        return devices.ToArray();
    }
}
