using Fuju;
using Fuju.Imaging;
using Net.Codecrete.QrCodeGenerator;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node InvitationRow(string link, string description)
    {
        var copy = Design.IconButton("copy", L("remote.invite.copy"), () =>
        {
            if (window.Clipboard != null) _ = window.Clipboard.SetTextAsync(link);
        });
        var fields = Column(Text(description).Wrap().FontSize(14).Color(Design.Ink),
            Row(TextField(link).ReadOnly(true).AccessibleName(L("remote.invite.title")).Grow(), copy)
                .AlignItems(Align.Center).Gap(4)).AlignItems(Align.Stretch).Gap(8);
        return new BrowserInvitationLayout(fields, new InvitationCode(link)).Padding(12);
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
                .AlignSelf(Align.Center).CornerRadius(8).Background(Color.White).Border(1, Design.Border);
        }
    }
}
