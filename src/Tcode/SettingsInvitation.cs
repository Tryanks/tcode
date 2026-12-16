using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using Fuju.Imaging;
using Net.Codecrete.QrCodeGenerator;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node InvitationRow()
    {
        var invitation = new Signal<(string? Link, string? Group)>(default);
        Effect.Start(() =>
        {
            _ = SettingsRevision;
            invitation.Value = ((string?)Hosting?["invite"], (string?)Hosting?["group"]?["name"]);
        });
        return Dynamic(() =>
        {
            var (link, group) = invitation.Value;
            var expires = Math.Clamp((long?)Hosting?["expires_in_secs"] ?? 0, 0, 86400);
            return new DeviceInvitation(this, link, group, Common.HostingReceivedAt.AddSeconds(expires));
        });
    }

    private async Task CopyInvitation(string link, string success)
    {
        if (window.Clipboard is not { } clipboard) return;
        try
        {
            await clipboard.SetTextAsync(link);
            if (!Unmounted.IsCancellationRequested) await ShowWorkspaceNotice(L(success), success: true);
        }
        catch (Exception error)
        {
            if (!Unmounted.IsCancellationRequested) await ShowWorkspaceNotice(error.Message);
        }
    }

    private sealed class InvitationCode(string link) : Component
    {
        protected override Node Build()
        {
            QrCode code;
            try { code = QrCode.EncodeText(link, QrCode.Ecc.Medium); }
            catch (DataTooLongException error) { return Text(error.Message).Wrap(); }

            const int quietZone = 4;
            var width = code.Size + quietZone * 2;
            var preferred = Design.Compact ? 4 : 3;
            int module = Math.Clamp((int)(AppWindow.Current.Size.Width - 48) / width, 1, preferred);
            int side = width * module;
            return Image(ImageSource.FromBytes(code.ToPngBitmap(quietZone, module))).Width(side).Height(side)
                .AlignSelf(Align.Center).CornerRadius(8).Background(Color.White).Border(1, Design.Border).TestId("invitation-qr");
        }
    }

    private sealed class InvitationLayout : Layout
    {
        internal InvitationLayout(Node text, Node qr)
        {
            AddChild(text);
            AddChild(qr);
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            const float gap = 24;
            var code = children[1].Measure(Constraints.Unbounded);
            float width = float.IsFinite(constraints.MaxWidth) ? constraints.MaxWidth : 200 + gap + code.Width;
            if (Design.Compact)
            {
                var text = children[0].Measure(new Constraints(0, width, 0, float.PositiveInfinity));
                children[1].Place((width - code.Width) / 2, 0);
                children[0].Place((width - text.Width) / 2, code.Height + gap);
                return new Size(width, code.Height + gap + text.Height);
            }
            bool stacked = width < 200 + gap + code.Width;
            float textWidth = Math.Max(200, stacked ? width : width - code.Width - gap);
            var textSize = children[0].Measure(new Constraints(textWidth, textWidth, 0, float.PositiveInfinity));
            children[0].Place(0, 0);
            children[1].Place(stacked ? 0 : textWidth + gap, stacked ? textSize.Height + gap : 0);
            return new Size(width, stacked ? textSize.Height + gap + code.Height : Math.Max(textSize.Height, code.Height));
        }
    }

    private sealed class DeviceInvitation(Workspace owner, string? link, string? group, DateTimeOffset expiresAt) : Component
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
            Node Renew(bool primary = false) => owner.HostingActionButton("remote.invite.new",
                () => _ = owner.ChangeHosting("new_invitation"), outline: !primary, primary: primary);
            if (link == null) return Row(Renew(primary: true)).Padding(12, 10);
            return Show(() => remaining.Value > 0, () =>
            {
                var details = Column(SettingsBodyText(owner.L("hosts.invite.description")).Wrap());
                if (group != null) details.Add(SettingsDetailText(owner.L("group.invitation_note").Replace("%{name}", group)));
                if (!OperatingSystem.IsBrowser())
                    details.Add(TextField(link).ReadOnly(true).AccessibleName(owner.L("remote.invite.title")).AlignSelf(Align.Stretch));
                details.Add(Text(() =>
                    {
                        var time = TimeSpan.FromSeconds(remaining.Value);
                        string countdown = time.TotalHours >= 1 ? $"{(long)time.TotalHours}:{time.Minutes:D2}:{time.Seconds:D2}" : $"{time.Minutes}:{time.Seconds:D2}";
                        return owner.L("remote.invite.expires").Replace("%{time}", countdown);
                    }).FontSize(12).LineHeight(16).Color(Design.Muted));
                details.Add(Wrap(owner.HostingActionButton("remote.invite.copy",
                    () => _ = owner.CopyInvitation(link, "remote.invite.copied"), outline: true), Renew()).Gap(8));
                details.AlignItems(Align.Stretch).Gap(12).MinWidth(200).Grow();
                return new InvitationLayout(details, new InvitationCode(link)).Padding(12);
            }, () => Row(SettingsBodyText(owner.L("remote.invite.expired")).Wrap().Grow(), Renew(primary: true))
                .AlignItems(Align.Center).Gap(12).Padding(12, 10).MinHeight(44));
        }
    }
}
