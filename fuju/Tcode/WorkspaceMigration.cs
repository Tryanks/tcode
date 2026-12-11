using System.Text.Json.Nodes;
using Fuju;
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

    private Node MigrationView() => Column(
        Text(L("migration.title")).FontSize(23),
        Text(() => L("migration.description").Replace("%{path}", migrationRoot)).Wrap(),
        Text(MigrationDescription).Wrap(),
        Show(() => MigrationState == "running", () => Dynamic(() =>
        {
            var p = migrationProgress.Value;
            double total = (long?)p?["total_bytes"] ?? 0;
            double done = (long?)p?["bytes"] ?? 0;
            return total > 0 ? ProgressBar(() => 100 * Math.Min(done, total) / total) : ProgressBar();
        })),
        Button(L("settings.cancel"), CancelMigration).Visible(() => MigrationState == "running"),
        AccentButton(L("hosts.local.retry"), Connect).Visible(() => MigrationState is "failed" or "cancelled")
    ).Gap(12).Padding(24).Grow();
}
