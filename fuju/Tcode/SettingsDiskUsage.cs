using System.Globalization;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly HashSet<string> expandedDiskProviders = new(StringComparer.Ordinal);

    private static string MeasuredSize(long bytes)
    {
        if (bytes < 1024) return $"{bytes} B";
        double value = bytes / 1024.0;
        string unit = "KB";
        if (value >= 1024) { value /= 1024; unit = "MB"; }
        if (value >= 1024) { value /= 1024; unit = "GB"; }
        return value.ToString("F1", CultureInfo.InvariantCulture) + " " + unit;
    }

    private IEnumerable<Node> MaintenanceUsageSections()
    {
        if (storageMigration != null)
        {
            double moved = (double?)storageMigration["moved"] ?? 0, total = (double?)storageMigration["total"] ?? 0;
            double fraction = total > 0 ? Math.Clamp(moved / total, 0, 1) : 0;
            var track = Row().Height(6).AlignItems(Align.Stretch).CornerRadius(3).Clip()
                .Background(() => window.Theme.Get(Design.Blue).WithAlpha(.2f)).Role(SemanticRole.ProgressIndicator)
                .AccessibleName(L("settings.storage_migration.title")).Semantics(s => s.Range(fraction * 100, 0, 100));
            if (fraction > 0) track.Add(Spacer().Grow((float)fraction).Background(Design.Blue));
            if (fraction < 1) track.Add(Spacer().Grow((float)(1 - fraction)));
            var progress = Column(Row(Text(L("settings.storage_migration.title")).FontSize(12).LineHeight(16)
                    .Color(Design.Muted).Wrap().Grow(), SettingsDetailText($"{Math.Floor(100 * fraction)}%").Font(Design.Mono))
                    .AlignItems(Align.Start).Gap(12), track)
                .AlignItems(Align.Stretch).Gap(8).Padding(12, 10);
            if ((bool?)storageMigration["waiting_for_space"] == true)
                progress.Add(SettingsDetailText(L("settings.storage_migration.waiting_for_space")));
            yield return SettingGroup("settings.storage_migration.section", progress);
        }

        bool measuring = (bool?)diskUsage?["measuring"] == true;
        var latest = diskUsage?["last"];
        var heading = Row(SettingsCaption(L("settings.disk_usage.section")).Padding(12, 0, 0, 0).Grow())
            .AlignItems(Align.End).Gap(8).Padding(0, 0, 0, 8);
        if (latest?["tcode"] is not { } tcode)
        {
            yield return Column(heading, SettingsCard(SettingsEmptyRow(L("settings.disk_usage.measuring")))).AlignItems(Align.Stretch);
            yield break;
        }
        string measured = measuring ? L("settings.disk_usage.measuring")
            : L("settings.disk_usage.measured").Replace("%{ago}", TimeLabel((long?)latest["measured_at"] ?? 0));
        heading.Add(SettingsDetailText(measured));
        heading.Add(SubtleButton(L("settings.disk_usage.measure_again"), () => Command("measure_disk_usage"))
            .Height(20).FontSize(14).Padding(6, 0).Enabled(() => !measuring));

        string[] fields = ["conversations", "images", "worktrees", "other"];
        var colors = new[] { Design.Blue, Design.WarningFill, Design.SuccessFill, Design.Muted };
        long size = fields.Sum(field => (long?)tcode[field] ?? 0);
        var bar = Row().AlignItems(Align.Stretch).Height(6).CornerRadius(3).Clip().Background(Design.Secondary);
        var legend = Wrap().Gap(16).LineGap(4);
        for (int i = 0; i < fields.Length; i++)
        {
            long bytes = (long?)tcode[fields[i]] ?? 0;
            if (bytes > 0) bar.Add(Spacer().Grow((float)((double)bytes / Math.Max(1, size))).Background(colors[i]));
            legend.Add(Row(Spacer().Width(8).Height(8).CornerRadius(4).Background(colors[i]),
                SettingsDetailText(L("settings.disk_usage." + fields[i]) + " " + MeasuredSize(bytes))).AlignItems(Align.Center).Gap(6));
        }
        var contents = Column(Row(SettingsBodyText(L("settings.disk_usage.tcode")).Grow(), SettingsBodyText(MeasuredSize(size))),
            bar, legend).AlignItems(Align.Stretch).Padding(12, 10).Gap(8);
        yield return Column(heading, SettingsCard(contents),
            SectionFootnote(L("settings.disk_usage.caption").Replace("%{dir}", (string?)tcode["dir"] ?? ""))).AlignItems(Align.Stretch);

        var providers = Entries(latest["providers"]).ToArray();
        if (providers.Length == 0) yield break;
        var rows = Column().AlignItems(Align.Stretch);
        foreach (var provider in providers)
        {
            if (!rows.Children.IsEmpty) rows.Add(SettingsDivider());
            rows.Add(DiskProviderRow(provider));
        }
        yield return SettingGroup("settings.disk_usage.providers_section", rows);
    }

    private Node DiskProviderRow(JsonNode provider)
    {
        string kind = (string?)provider["provider"] ?? "";
        var accounts = Entries(provider["accounts"]).ToArray();
        var only = accounts.Length == 1 ? accounts[0] : null;
        string Directories(JsonNode account) => string.Join(", ", Entries(account["dirs"]).Select(item => item.ToString()));
        string detail = only == null
            ? L("settings.disk_usage.accounts").Replace("%{count}", accounts.Length.ToString())
            : Directories(only);
        bool unfolds = accounts.Length > 1 || (only != null && Entries(only["parts"]).Any());
        bool expanded = unfolds && expandedDiskProviders.Contains(kind);
        var header = Row(unfolds ? Design.Icon(expanded ? "chevron-down" : "chevron-right", 16).Foreground(Design.Muted) : Spacer().Width(16),
                Column(SettingsBodyText(ProviderTitle(kind)), SettingsDetailText(detail)).AlignItems(Align.Stretch).Gap(2).Grow(),
                SettingsBodyText(MeasuredSize((long?)provider["bytes"] ?? 0))).AlignItems(Align.Center).Gap(12);
        if (unfolds) header.AccessibleName(ProviderTitle(kind)).Role(SemanticRole.Button).Focusable().Clickable(() =>
        {
            if (!expandedDiskProviders.Add(kind)) expandedDiskProviders.Remove(kind);
            SettingsRevision++;
        });
        var result = Column(header).AlignItems(Align.Stretch).Padding(12, 10).Gap(8);
        if (!expanded)
        {
            if (unfolds) result.Add(Spacer().Height(0));
            return result;
        }
        var lines = Column().AlignItems(Align.Stretch).Padding(0, 8, 0, 0);
        void Add(string name, string? subheading, long bytes)
        {
            var labels = Column(SettingsBodyText(name)).AlignItems(Align.Stretch).Gap(2).Grow();
            if (subheading != null) labels.Add(SettingsDetailText(subheading));
            lines.Add(Row(labels, SettingsDetailText(MeasuredSize(bytes))).AlignItems(Align.Center).Gap(12).Padding(28, 4, 0, 4));
        }
        if (only == null)
        {
            foreach (var account in accounts)
            {
                string id = (string?)account["profile_id"] ?? "";
                string name = (string?)Settings?["profiles"]?[id]?["display_name"] ?? ProviderTitle(kind);
                Add(name, Directories(account), (long?)account["bytes"] ?? 0);
            }
        }
        else
        {
            long rest = (long?)only["bytes"] ?? 0;
            foreach (var part in Entries(only["parts"]))
            {
                long bytes = (long?)part["bytes"] ?? 0;
                rest -= bytes;
                Add((string?)part["name"] ?? "", null, bytes);
            }
            if (rest > 0) Add(L("settings.disk_usage.rest"), null, rest);
        }
        result.Add(lines);
        return result;
    }
}
