using Fuju;
using Fuju.Accessibility;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node DesktopPluginTabs() => ScrollView(Dynamic(() =>
    {
        _ = SettingsRevision;
        var tabs = Row().AlignItems(Align.Center).Gap(4).Padding(4, 0).Border(new Insets(0, 0, 0, 1), Design.Border);
        foreach (var harness in PluginHarnesses())
        {
            string kind = (string)harness["provider"]!;
            var accounts = PluginProfiles(kind).ToArray();
            if (accounts.Length == 0) continue;
            string name = ProviderTitle(kind);
            bool selected = kind == PluginHarness;
            var content = Row(Text(name).FontSize(14).Color(selected ? Design.Ink : Design.Muted),
                    Text(InstalledUserPlugins(accounts).ToString()).FontSize(14).Color(Design.Muted))
                .AlignItems(Align.Center).Gap(6).Height(39);
            if (selected) content.Border(new Insets(0, 0, 0, 2), Design.Ink);
            tabs.Add(Column(content).AlignItems(Align.Stretch).Padding(10, 0).CornerRadius(6)
                .Role(SemanticRole.Tab).Focusable().AccessibleName(name).Hover(style => style.Background(Design.Hover))
                .Clickable(() => { PluginBrowsing = false; LoadPlugins(kind); }));
        }
        if (tabs.Children.IsEmpty) return SettingFootnote(PluginLabel("no_providers"));
        return tabs;
    }), ScrollAxes.Horizontal).Height(40).AlignSelf(Align.Stretch).Clip();

    private static Node DesktopPluginHeading(string caption, PluginAccount[] accounts, Node? lead = null)
    {
        var label = Row(Text(caption).FontSize(12).LineHeight(16).Color(Design.Muted)).AlignItems(Align.Center).Gap(8).Grow();
        if (lead != null) label.Add(lead);
        var heading = Row(label).AlignItems(Align.Center).Gap(0).Padding(12, 0, 12, 8);
        foreach (var account in accounts)
        {
            heading.Add(Row(Spacer().Width(8).Height(8).CornerRadius(4).Background(Color.Hex(account.Color)),
                    Text(account.Name).FontSize(12).LineHeight(16).Color(Design.Muted).MaxLines(1))
                .Width(120).Gap(4).AlignItems(Align.Center).Justify(Justify.Center).Clip());
        }
        heading.Add(Spacer().Width(28));
        return heading;
    }

    private Node? DesktopUnmanagedPlugins()
    {
        var rows = Column().AlignItems(Align.Stretch);
        foreach (var harness in Entries(Providers?["harnesses"]))
        {
            if (harness["plugins"]?["unmanaged"] == null || (string?)harness["provider"] is not { } kind ||
                !PluginProfiles(kind).Any()) continue;
            if (!rows.Children.IsEmpty) rows.Add(SettingsDivider());
            string name = ProviderTitle(kind);
            rows.Add(Column(Text(name).FontSize(14).LineHeight(20).Color(Design.Ink),
                    Text(PluginLabel("unmanaged.editor_only", name)).FontSize(12).LineHeight(16).Color(Design.Muted).Wrap())
                .Gap(2).Padding(12, 10).AlignItems(Align.Stretch));
        }
        return rows.Children.IsEmpty ? null : Column(SettingsCaption(PluginLabel("other_harnesses")), SettingsCard(rows)).AlignItems(Align.Stretch);
    }
}
