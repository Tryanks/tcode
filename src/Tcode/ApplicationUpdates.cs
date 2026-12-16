using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node ApplicationUpdates() => DataSettings(() =>
    {
        var rows = new List<Node>();
#if TCODE_DESKTOP
        if (IsLocalHost && LoginShell.Failure is { } problem)
            rows.Add(SettingsDetailText(L("providers.login_shell_unread").Replace("%{error}", problem)).Padding(12));
#endif
        if (Providers?["tcode_update"] is not JsonObject state) return rows;
        if (state["check_error"] is { } error)
            rows.Add(SettingsDetailText(L("providers.tcode_update_unchecked").Replace("%{error}", error.ToString())).Padding(12));
        if ((bool?)state["update_available"] != true || (string?)state["latest"] is not { } version ||
            !Uri.TryCreate((string?)state["release_url"], UriKind.Absolute, out var target) || target.Scheme != "https" ||
            !target.IsDefaultPort || target.Host != "github.com" || target.UserInfo.Length > 0 ||
            !target.AbsolutePath.StartsWith("/Tryanks/tcode/releases/tag/", StringComparison.OrdinalIgnoreCase)) return rows;
        var title = L("providers.tcode_update_available").Replace("%{version}", version);
        rows.Add(Row(Column(SettingsBodyText(title), SettingsDetailText(L("providers.tcode_update_message")))
                .AlignItems(Align.Stretch).Gap(4).Grow(),
            Button(L("providers.view_release"), async ct =>
            {
                if (!await UriLauncher.Open(target.AbsoluteUri)) Error = target.AbsoluteUri;
            }).AccessibleName(L("providers.tcode_update_aria"))).AlignItems(Align.Center).Gap(10).Padding(12));
        return rows;
    });
}
