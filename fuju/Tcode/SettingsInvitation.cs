using System.Text.Json.Nodes;
using Fuju;
using Fuju.Imaging;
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
        var code = new InvitationCode(link);
        return Design.Compact ? Column(fields, code).AlignItems(Align.Stretch).Gap(12).Padding(12)
            : Row(fields.Grow(), code).Gap(12).Padding(12).AlignItems(Align.Center);
    }

    private sealed class InvitationCode(string link) : Component
    {
        private readonly Signal<JsonNode?> result = new(null);

        protected override Node Build()
        {
            var host = AppWindow.Current;
            _ = Render(host, Unmounted);
            return Dynamic(() =>
            {
                if (result.Value is not { } data) return Spacer();
                float side = (int)data["size"]! * (Design.Compact ? 4 : 3);
                return Column(Image(SvgSource.FromText((string)data["svg"]!)).Width(side).Height(side))
                    .Padding(12).AlignSelf(Align.Center).CornerRadius(10).Background(Color.Hex(0xffffff)).Border(1, Design.Border);
            });
        }

        private async Task Render(AppWindow host, CancellationToken stop)
        {
            try
            {
                var code = await Connection.RenderMarkup("qr", new() { ["source"] = link }, stop).ConfigureAwait(false);
                host.Post(() => { if (!stop.IsCancellationRequested) result.Value = code; });
            }
            catch (OperationCanceledException) when (stop.IsCancellationRequested) { }
            catch (IOException) { /* The invitation link stays available for copying and pasting. */ }
        }
    }
}
