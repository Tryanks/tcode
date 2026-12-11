using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node GitHostRow(string host, string kind, string mark, JsonNode? config, JsonNode? status,
        bool connect, Func<Task> open, bool divider)
    {
        bool compact = Design.Compact;
        bool enabled = (bool?)config?["enabled"] != false;
        string? problem = (string?)status?["problem"]?["type"];
        bool connected = enabled && problem == null && status?["source"] != null;
        bool failed = problem is "rejected" or "credentials_unreadable" or "cli_failed";
        bool warning = problem is "unverified" or "not_signed_in";
        var tone = failed ? Design.DangerFill : warning ? Design.WarningFill : Design.Muted;
        string name = connected && (string?)status?["login"] is { Length: > 0 } login
            ? L("source_control.connected_as").Replace("%{login}", "@" + login) : GitHostStatus(status, enabled);
        bool added = ((bool?)status?["added"] ?? (config != null)) && host != GitPublicHost(kind);
        string detail = (connected || problem == "unverified") && status?["source"] is { } source
            ? GitSourceLabel(source) : GitKindName(kind) + (added ? " · " + L("source_control.origin_added") : "");
        var line = Row().AlignItems(Align.Center).Gap(6);
        if (enabled)
        {
            var dot = Spacer().Width(8).Height(8).CornerRadius(4);
            line.Add(connected || failed || warning ? dot.Background(connected ? Design.SuccessFill : tone) : dot.Border(1, tone));
        }
        line.Add(Text(name).FontSize(compact ? 14 : 12).LineHeight(compact ? 20 : 16).Color(enabled ? tone : Design.Muted));
        line.Add(Text("·").FontSize(compact ? 14 : 12).Color(Design.Muted));
        line.Add(Text(detail).FontSize(compact ? 14 : 12).LineHeight(compact ? 20 : 16).Color(Design.Muted));
        var labels = Column(Text(host).FontSize(compact ? 16 : 14).LineHeight(compact ? 24 : 20).MaxLines(1), line)
            .AlignItems(Align.Stretch).Gap(2).Grow().MinWidth(0);
        var body = Row(Design.Icon(mark, 16), labels).AlignItems(Align.Center).Gap(12).Grow().MinWidth(0);
        if (!enabled) body.Opacity(.6f);
        string actionLabel = L(connect ? "source_control.connect" : "source_control.manage");
        Node action;
        if (compact && !connect) action = Design.Icon("chevron-right", 16).Foreground(Design.Muted);
        else
        {
            var button = Row(Text(actionLabel).FontSize(compact ? 16 : 14).LineHeight(compact ? 24 : 20)
                    .Color(connect ? Color.White : window.Theme.Get(Design.Ink)))
                .Height(compact ? 44 : 32).Padding(10, 0).AlignItems(Align.Center).CornerRadius(10)
                .Role(SemanticRole.Button).AccessibleName(actionLabel).Focusable().Clickable(() => _ = open());
            if (connect) button.Background(Design.Blue);
            else button.Border(1, Design.Input).Hover(style => style.Background(Design.Hover));
            action = button;
        }
        var row = Row(body, action).AlignItems(Align.Center).Gap(12).Padding(12, 10).MinHeight(44)
            .Hover(style => style.Background(Design.Hover)).Role(SemanticRole.Button)
            .AccessibleName(host).Focusable().Clickable(() => _ = open());
        return divider ? Column(SettingsDivider(), row).AlignItems(Align.Stretch) : row;
    }
}
