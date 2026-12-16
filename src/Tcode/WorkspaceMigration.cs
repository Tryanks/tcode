using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Theming;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial string MigrationState { get; set; } = "";
    private readonly Signal<JsonNode?> migrationProgress = new(null);
    private string migrationRoot = "";

    private void UpdateMigration(JsonNode status)
    {
        if (MigrationState == "stopping") return;
        switch ((string?)status["state"])
        {
            case "migrating":
                migrationRoot = (string?)status["root"] ?? "";
                migrationProgress.Value = null;
                MigrationState = "running";
                break;
            case "progress": migrationProgress.Value = status; break;
            case "failed": migrationProgress.Value = status; MigrationState = "failed"; break;
            case "cancelled": MigrationState = "cancelled"; break;
            case "ready": MigrationState = ""; break;
        }
    }

    private async Task CancelMigration()
    {
        var active = connection;
        if (active == null || MigrationState != "running") return;
        MigrationState = "stopping";
        await active.DisposeAsync().ConfigureAwait(false);
        window.Post(() =>
        {
            if (!Current(active)) return;
            Online = false;
            Error = "";
            MigrationState = "cancelled";
        });
    }

    private string MigrationDescription()
    {
        var value = migrationProgress.Value;
        var phase = (string?)value?["phase"] ?? "scanning";
        var bytes = (long?)value?["bytes"] ?? 0;
        var totalBytes = (long?)value?["total_bytes"] ?? 0;
        return MigrationState switch
        {
            "failed" => L("migration.failed").Replace("%{reason}", (string?)value?["reason"] ?? ""),
            "stopping" => L("migration.quitting"),
            "cancelled" => L("migration.cancelled"),
            _ => L("migration." + (phase == "relocating" && totalBytes > 0 ? "relocating_copy" : phase))
                .Replace("%{path}", migrationRoot).Replace("%{bytes}", MigrationBytes(bytes))
                .Replace("%{total_bytes}", MigrationBytes(totalBytes))
                .Replace("%{done}", (value?["done"]?.ToString()) ?? "0").Replace("%{total}", (value?["total"]?.ToString()) ?? "0")
        };
    }

    private static string MigrationBytes(long bytes) => bytes switch
    {
        < 1024 => $"{bytes} B",
        < 1024 * 1024 => $"{bytes / 1024d:N1} KiB",
        < 1024L * 1024 * 1024 => $"{bytes / (1024d * 1024):N1} MiB",
        _ => $"{bytes / (1024d * 1024 * 1024):N1} GiB"
    };

    private double MigrationPercent()
    {
        var value = migrationProgress.Value;
        string? phase = (string?)value?["phase"];
        if (phase is "publishing" or "archiving") return 100;
        if (phase is not ("relocating" or "importing")) return 0;
        long total = (long?)value?["total_bytes"] ?? 0, done = (long?)value?["bytes"] ?? 0;
        if (phase == "relocating" && total == 0)
        {
            total = (long?)value?["total"] ?? 0;
            done = (long?)value?["done"] ?? 0;
        }
        return total <= 0 ? 0 : 100d * Math.Clamp((double)done / total, 0, 1);
    }

    private Node MigrationView()
    {
        var actions = Row(
            Button(L("quit.confirm"), async ct =>
            {
                if (MigrationState == "running") await CancelMigration();
                if (!Unmounted.IsCancellationRequested) await window.Close();
            }).Enabled(() => MigrationState != "stopping"))
            .Justify(Justify.End).Gap(8);
        var content = Column(
            Text(L("migration.title")).FontSize(18).FontWeight(600).Color(Design.Ink),
            Text(() => L("migration.description").Replace("%{path}", migrationRoot)).FontSize(13).Color(Design.Muted).Wrap(),
            Show(() => MigrationState == "running", () => ProgressBar(MigrationPercent)),
            Show(() => MigrationState == "stopping", () => ProgressBar()),
            Text(MigrationDescription).FontSize(13).Color(() => window.Theme.Get(MigrationState == "failed" ? Design.Negative : Design.Muted)).Wrap(),
            actions).AlignItems(Align.Stretch).Gap(16).Padding(16)
            .Width(() => Math.Min(448, Math.Max(120, window.Size.Width - 32)))
            .Background(Design.Popover).Border(1, Design.Border).CornerRadius(14).Elevation(ThemeElevation.Popup)
            .Role(SemanticRole.Dialog).AccessibleName(L("migration.title")).TestId("migration-dialog");
        return Column(Spacer().Height(() => window.Size.Height / 10), content)
            .AlignItems(Align.Center).Grow().FocusScope(contain: true)
            .Background(() => window.Theme.IsDark ? Color.Argb(0x80000000) : window.Theme.Get(Design.Ink).WithAlpha(.32f));
    }
}
