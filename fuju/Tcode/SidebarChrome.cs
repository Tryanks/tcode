using Fuju;
using Fuju.Accessibility;
using static Fuju.UI;

namespace Tcode;

internal static class SidebarChrome
{
    internal static Node TitleBar(string brand) =>
        Row(Text(brand).FontWeight(500).FontSize(14).Foreground(Design.SidebarInk))
            .Height(52).Padding(Math.Max(8, Design.TrafficInset), 0, 8, 0).AlignItems(Align.Center).WindowDrag();

    internal static Node PhoneTitle(string title, Node machines, Node create, Node settings) =>
        Stack(Text(title).FontSize(16).FontWeight(550).AlignSelf(Align.Center, Align.Center),
            Row(machines, Spacer().Grow(), create, settings).Gap(4).Padding(8, 0).AlignItems(Align.Center)
                .AlignSelf(Align.Stretch, Align.Center)).Height(52);

    internal static Node Search(string label, Func<string> value, Action<string> changed, Action? palette, string inlineLabel)
    {
        bool compact = Design.Compact;
        var editing = new Signal<bool>(palette == null);
        return Dynamic(() =>
        {
            var field = Row(Design.Icon("search", 16).Foreground(Design.Muted)).AlignItems(Align.Center)
                .Gap(8).CornerRadius(9).Height(compact ? 44 : 32).Background(Design.Secondary).Padding(10, 0, 10, 0);
            if (editing.Value || value().Length > 0)
            {
                var input = TextField(value, changed).Placeholder(label).AccessibleName(label).TestId("thread-search")
                    .ClearButton(false).Border(0, Color.Transparent).Background(Color.Transparent)
                    .Padding(0).MinWidth(0).Grow().FontSize(compact ? 15 : 13);
                field.Add(input);
                if (palette != null) field.Add(Design.IconButton("close", label, () => { changed(""); editing.Value = false; }, 12, 20));
            }
            else
            {
                field.Add(Text(label).FontSize(compact ? 15 : 14).Foreground(Design.Muted).Grow());
                if (!compact) field.Add(Text(OperatingSystem.IsMacOS() ? "⌘K" : "Ctrl+K").FontSize(11)
                    .Foreground(Design.Muted).Padding(4, 0).Height(16).Background(Design.Secondary).CornerRadius(5));
                field.Clickable(palette!).Role(SemanticRole.Button).AccessibleName(label).TestId("sidebar-search")
                    .ContextMenu(MenuFlyoutItem(inlineLabel, () => editing.Value = true));
            }
            return Column(field).Padding(compact ? 16 : 8, compact ? 8 : 0, compact ? 16 : 8, 4);
        });
    }

    internal static Node Machine(string label, string name, Action choose, bool? online)
    {
        var line = Row().Height(32).Padding(10, 0, 10, 0).Gap(8).AlignItems(Align.Center).Grow();
        if (online.HasValue) line.Add(Spacer().Width(6).Height(6).CornerRadius(3)
            .Background(online.Value ? Design.Positive : Design.Muted));
        line.Add(Text(name).FontSize(14).MaxLines(1).Grow().Foreground(Design.SidebarInk));
        line.Add(Design.Icon("chevron-right", 14).Foreground(Design.Muted));
        return Column(line
            .CornerRadius(7).Hover(s => s.Background(Design.Hover)).Clickable(choose)
            .Role(SemanticRole.Button).AccessibleName(label).ToolTip(name)).Padding(8, 0, 8, 4);
    }

    internal static Node Section(string name, params Node[] controls)
    {
        var bar = Row().Height(Design.Compact ? 44 : 28).AlignItems(Align.Center).Gap(2)
            .Padding(Design.Compact ? 16 : 8, 0, Design.Compact ? 16 : 8, 0);
        if (Design.Compact) bar.Add(Text(name).FontSize(14).Foreground(Design.Muted));
        bar.Add(Spacer().Grow());
        foreach (var control in controls) bar.Add(control);
        return bar;
    }

    internal static Node Loading()
    {
        Node Bar(float share, float height) => Row(Spacer().Grow(share).Height(height).CornerRadius(4)
            .Background(Design.Secondary), Spacer().Grow(1 - share));
        var rows = Column().AlignItems(Align.Stretch).Padding(16, 8, 16, 0).Gap(4);
        for (int index = 0; index < 3; index++)
            rows.Add(Column(Bar(.7f, 14), Bar(.35f, 11)).AlignItems(Align.Stretch).Height(56)
                .Justify(Justify.Center).Gap(8).Opacity(.3f));
        return rows.Grow();
    }

    internal static Node Footer(string label, Action settings) => Row(
        Row(Design.Icon("settings", 16).Foreground(Design.Muted), Text(label).FontSize(13))
            .Height(32).AlignItems(Align.Center).Padding(10, 0, 10, 0).Gap(8).CornerRadius(7)
            .Hover(s => s.Background(Design.Hover)).Clickable(settings).AccessibleName(label)
            .Role(SemanticRole.Button).Grow()).Height(40).Padding(8, 0, 8, 0).AlignItems(Align.Center);
}
