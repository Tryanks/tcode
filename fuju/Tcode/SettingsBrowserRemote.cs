using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node BrowserRemoteSettings() => Dynamic(() =>
    {
        _ = SettingsRevision;
        if (Hosting is not { } host) return Stack();
        bool accepting = (bool?)host["enabled"] == true;
        var section = Column(SettingGroup("remote.host.section",
            SettingToggle("remote.pairing.title", () => accepting,
                value => _ = ChangeHosting("set_enabled", value), includeLabel: true))).AlignItems(Align.Stretch).Gap(24);
        if (accepting)
        {
            long expires = (long?)host["expires_in_secs"] ?? 0;
            section.Add(SettingGroup("remote.invite.title",
                new BrowserInvitation(this, (string?)host["invite"], (string?)host["group"]?["name"], Common.HostingReceivedAt.AddSeconds(expires))));
        }
        var devices = new List<Node>();
        foreach (var device in Entries(host["devices"]))
        {
            if (devices.Count != 0) devices.Add(SettingsDivider());
            string id = Field(device, "id"), name = Field(device, "name");
            string platform = Field(device, "platform");
            var titles = Column(SettingsBodyText(platform.Length == 0 ? name : $"{name} · {platform}")).AlignItems(Align.Stretch).Gap(2);
            string? spaceId = (string?)device["access"]?["content"]?["space_id"];
            string? spaceName = Entries(host["spaces"]).FirstOrDefault(s => Field(s, "id") == spaceId)?["name"]?.ToString();
            if (!string.IsNullOrEmpty(spaceName)) titles.Add(SettingsDetailText(spaceName));
            var info = device["path"];
            string path = info == null ? "offline" : (bool?)info["direct"] == true
                ? ((bool?)info["lan"] == true ? "lan" : "tunnel") : "relay";
            string pathLabel = L("remote.path." + path);
            if (path == "relay" && Uri.TryCreate(Field(info, "relay"), UriKind.Absolute, out var relay) && relay.Host.Length > 0)
            {
                const string suffix = ".relay.n0.iroh.link";
                string region = relay.Host.EndsWith(suffix, StringComparison.Ordinal) ? relay.Host[..^suffix.Length] : relay.Host;
                pathLabel = L("remote.path.relay_region").Replace("%{region}", region);
            }
            var group = (string?)host["group"]?["name"];
            bool groupDevice = group != null && (string?)device["access"]?["type"] == "full" &&
                id.Length == 64 && id.All(char.IsAsciiHexDigit);
            var revoke = BrowserAccessButton(L("remote.devices.revoke"), async () =>
            {
                string title = L(groupDevice ? "group.remove_device.title" : "remote.devices.revoke_title").Replace("%{name}", name);
                string body = L(groupDevice ? "group.remove_device.description" : "remote.devices.revoke_description").Replace("%{group}", group ?? "");
                if (await SettingsAlert(title, body, groupDevice ? "group.remove_device.action" : "remote.devices.revoke", danger: true))
                    await ChangeHosting("revoke_device", id);
            }, danger: true);
            devices.Add(Row(titles.Grow(), SettingsDetailText(pathLabel), revoke).AlignItems(Align.Center)
                .Gap(8).Padding(12, 8).MinHeight(44));
        }
        if (devices.Count == 0) devices.Add(SettingsDetailText(L("remote.devices.empty")).Padding(12));
        section.Add(SettingGroup("remote.devices.section", devices.ToArray()));
        return section;
    });

    private static Node BrowserAccessButton(string text, Action action, bool danger = false) =>
        Row(Text(text).FontSize(12).LineHeight(16).Color(danger ? Design.Danger : Design.Ink)).AlignItems(Align.Center).Justify(Justify.Center)
            .Height(24).Padding(8, 0).Border(1, Design.Input).CornerRadius(6).Hover(style => style.Background(Design.Hover))
            .Role(SemanticRole.Button).AccessibleName(text).Focusable().Clickable(action);

    private sealed class BrowserInvitationLayout : Layout
    {
        internal BrowserInvitationLayout(Node text, Node qr)
        {
            AddChild(text);
            AddChild(qr);
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            const float gap = 24;
            var code = children[1].Measure(Constraints.Unbounded);
            float width = float.IsFinite(constraints.MaxWidth) ? constraints.MaxWidth : 200 + gap + code.Width;
            bool stacked = width < 200 + gap + code.Width;
            float textWidth = Math.Max(200, stacked ? width : width - code.Width - gap);
            var textSize = children[0].Measure(new Constraints(textWidth, textWidth, 0, float.PositiveInfinity));
            children[0].Place(0, 0);
            children[1].Place(stacked ? 0 : textWidth + gap, stacked ? textSize.Height + gap : 0);
            return new Size(width, stacked ? textSize.Height + gap + code.Height : Math.Max(textSize.Height, code.Height));
        }
    }

    private sealed class BrowserInvitation(Workspace owner, string? link, string? group, DateTimeOffset expiresAt) : Component
    {
        protected override Node Build()
        {
            long Remaining() => Math.Max(0, (long)Math.Ceiling((expiresAt - DateTimeOffset.UtcNow).TotalSeconds));
            long initial = Remaining();
            var remaining = new Signal<long>(initial);
            var host = AppWindow.Current;
            if (link != null && initial > 0)
            {
                var timer = new PeriodicTimer(TimeSpan.FromSeconds(1));
                Unmounted.Register(timer.Dispose);
                _ = Tick();
                async Task Tick()
                {
                    while (await timer.WaitForNextTickAsync().ConfigureAwait(false))
                    {
                        long seconds = Remaining();
                        host.Post(() => { if (!Unmounted.IsCancellationRequested) remaining.Value = seconds; });
                        if (seconds == 0) break;
                    }
                }
            }
            Node Renew() => BrowserAccessButton(owner.L("remote.invite.new"), () => _ = owner.ChangeHosting("new_invitation"));
            return Show(() => link != null && remaining.Value > 0, () =>
            {
                var details = Column(SettingsBodyText(owner.L("hosts.invite.description")).Wrap());
                if (group != null) details.Add(SettingsDetailText(owner.L("group.invitation_note").Replace("%{name}", group)));
                details.Add(Text(() =>
                    {
                        var time = TimeSpan.FromSeconds(remaining.Value);
                        string countdown = time.TotalHours >= 1 ? $"{(long)time.TotalHours}:{time.Minutes:D2}:{time.Seconds:D2}" : $"{time.Minutes}:{time.Seconds:D2}";
                        return owner.L("remote.invite.expires").Replace("%{time}", countdown);
                    }).FontSize(12).LineHeight(16).Color(Design.Muted));
                details.Add(Wrap(BrowserAccessButton(owner.L("remote.invite.copy"), () =>
                    {
                        if (host.Clipboard != null) _ = host.Clipboard.SetTextAsync(link!);
                    }), Renew()).Gap(8));
                details.AlignItems(Align.Stretch).Gap(12).MinWidth(200).Grow();
                return new BrowserInvitationLayout(details, new InvitationCode(link!)).Padding(12);
            }, () => Row(SettingsBodyText(owner.L("remote.invite.expired")).Wrap().Grow(), Renew())
                .AlignItems(Align.Center).Gap(8).Padding(12));
        }
    }
}
