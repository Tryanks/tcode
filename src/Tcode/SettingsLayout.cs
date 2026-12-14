using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using Fuju.Graphics;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial bool SettingsDetail { get; set; }
    [State] private partial Func<Node>? SettingsNested { get; set; }
    [State] private partial string SettingsNestedTitle { get; set; } = "";
    [State] private partial bool? SettingsAdvanced { get; set; }

    private sealed record SettingLink(string Key, string Icon, bool Advanced = false);

    private static readonly SettingLink[] DeviceLinks = [
        new("settings.general", "settings"), new("settings.remote", "network"),
        new("settings.spaces", "users"), new("settings.group", "hard-drive"), new("settings.traverse", "link")
    ];

    private static readonly SettingLink[] MachineLinks = [
        new("settings.threads", "message-square"), new("control.title", "layers"),
        new("collaborations.title", "git-merge"), new("settings.providers", "bot"),
        new("settings.source_control", "github"), new("settings.usage", "chart-pie"), new("settings.plugins", "puzzle"),
        new("settings.archived", "inbox"), new("settings.computer_use", "layout-dashboard", true),
        new("settings.browser", "globe", true), new("settings.maintenance", "settings-2", true)
    ];

    private string settingsOrigin = "threads";

    private string SettingsParent() => L(SettingsNested != null ? SettingsSection :
        SettingsDetail ? "settings.title" : settingsOrigin switch
        {
            "chat" => "mobile.thread",
            "hosts" => "hosts.title",
            "tools" => "chat.panels",
            _ => "mobile.threads"
        });

    private bool SettingsBack()
    {
        if (Design.Compact && SettingsNested != null) { SettingsNested = null; SelectedProfile = null; return true; }
        if (Design.Compact && SettingsDetail) { SettingsDetail = false; return true; }
        SettingsDetail = false;
        if (Design.Compact && settingsOrigin is "threads" or "hosts" or "arrange" or "tools") Page = settingsOrigin;
        else OpenConversation();
        return true;
    }

    private Node SettingsView() => Show(() => Design.Compact,
        () => Column(SettingsHeader(true), Show(() => SettingsDetail, SettingsContent, () => SettingsNavigation(true)).Grow())
            .AlignItems(Align.Stretch).Background(DesignWindow.CompactPageSurface).Grow(),
        () => Row(Column(Row(Text(L("app.name")).FontSize(14).FontWeight(400).Color(Design.SidebarInk))
                    .Padding(Math.Max(8, Design.TrafficInset), 0, 8, 0).Height(52).AlignItems(Align.Center),
                SettingsNavigation(false),
                Row(Design.Icon("arrow-left", 14).Foreground(Design.Muted), Text(L("settings.back")).FontSize(14)).Gap(8).Height(40).Padding(20, 0).AlignItems(Align.Center)
                    .Hover(style => style.Background(Design.Hover)).Clickable(() => SettingsBack()).AccessibleName(L("settings.back")))
                .Width(255).AlignItems(Align.Stretch).Background(Design.Sidebar),
            Column(SettingsHeader(false), SettingsContent()).AlignItems(Align.Stretch).Grow().Background(DesignWindow.PageSurface))
            .AlignItems(Align.Stretch).Grow()).Grow();

    private Node SettingsHeader(bool compact)
    {
        if (compact)
            return CompactNavigationBar(() => SettingsNested != null ? SettingsNestedTitle : L(SettingsDetail ? SettingsSection : "settings.title"),
                SettingsParent, () => SettingsBack(), () => true,
                () => Design.IconButton("search", L("sidebar.search"), OpenPalette, 16, 44));
        var bar = Row(Text(L("settings.title")).FontSize(16).FontWeight(500).Color(Design.Ink).Grow());
        return Row(Column(bar.AlignItems(Align.Center)).MaxWidth(768).Grow(), Design.Caption())
            .Justify(Justify.Center).AlignItems(Align.Center).Height(52).Padding(24, 0);
    }

    internal static Node CompactNavigationBar(Func<string> title, Func<string> parent, Action back, Func<bool> canGoBack, Func<Node> right)
    {
        var window = AppWindow.Current;
        var leading = Show(canGoBack, () => Dynamic(() =>
        {
            string label = parent();
            var button = Row(Design.Icon("chevron-left", 16),
                    Show(() => window.Size.Width >= 408, () => Text(label).FontSize(16).MaxLines(1).MinWidth(0)))
                .Height(44).Padding(12, 0).AlignItems(Align.Center).Gap(8).Clickable(back)
                .Focusable().Role(SemanticRole.Button).AccessibleName(label).TestId("compact-back");
            window.Post(() => { if (button.IsMounted && window.FocusedNode == null) button.Focus(); });
            return button;
        }));
        // Reserve equal side slots. A translated parent label must never paint
        // over the title when the keyboard or a split view narrows the window.
        float SideWidth() => window.Size.Width < 408 ? 52 : Math.Min(160, window.Size.Width * .30f);
        var heading = Text(title).FontSize(16).FontWeight(500).Color(Design.Ink).MaxLines(1)
            .Grow().MinWidth(0).TextAlign(TextAlignment.Center).Padding(4, 0).Clip().TestId("compact-heading");
        return Column(Row(Row(leading).Width(SideWidth).AlignItems(Align.Center).Clip(), heading,
                Row(right()).Width(SideWidth).AlignItems(Align.Center).Justify(Justify.End).Clip(), Design.Caption())
            .Height(52).Padding(8, 0).AlignItems(Align.Center), FadedHairline()).AlignItems(Align.Stretch);
    }

    private Node SettingsNavigation(bool compact)
    {
        bool hostsLocally = !DesignWindow.MobileLayout && !OperatingSystem.IsBrowser();
        var hasHost = new Signal<bool>(false);
        var hostName = new Signal<string?>(null);
        Effect.Start(() =>
        {
            _ = SettingsRevision;
            hasHost.Value = HasHostSettings;
            hostName.Value = IsLocalHost && !hostsLocally ? null :
                (string?)Settings?["remote_host_name"] ?? (string?)Hosting?["host_name"];
        });
        return ScrollView(Dynamic(() => SettingsNavigationGroups(compact, hostsLocally, hasHost.Value, hostName)))
            .AlignSelf(Align.Stretch).Grow();
    }

    private Node SettingsNavigationGroups(bool compact, bool hostsLocally, bool hasHost, Signal<string?> hostName)
    {
        var groups = Column().AlignItems(Align.Stretch).Gap(compact ? 24 : 16);
        void AddGroup(Node caption, IEnumerable<SettingLink> links)
        {
            var available = links.Where(link => (link.Key == "settings.general" || hasHost)
                && (link.Key != "settings.browser" || !OperatingSystem.IsBrowser())).ToArray();
            if (available.Length == 0) return;
            Node Rows(IEnumerable<SettingLink> links)
            {
                var rows = Column().AlignItems(Align.Stretch).Gap(compact ? 0 : 2);
                foreach (var link in links)
                {
                    if (compact && !rows.Children.IsEmpty) rows.Add(SettingsDivider());
                    rows.Add(SettingsNavRow(link, compact));
                }
                return rows;
            }
            var rows = Rows(available.Where(link => !link.Advanced));
            var advanced = available.Where(it => it.Advanced).ToArray();
            var group = Column(caption, compact ? SettingsCard(rows) : rows).AlignItems(Align.Stretch);
            if (advanced.Length > 0)
            {
                bool expanded = SettingsAdvanced ?? IsLocalHost;
                group.Add(Row(Design.Icon(expanded ? "chevron-down" : "chevron-right", 14),
                        Text(L("settings.advanced")).FontSize(12).Color(Design.Muted)).Gap(compact ? 5 : 3).Padding(12, compact ? 10 : 8, 12, compact ? 10 : 8)
                    .AccessibleName(L("settings.advanced")).Clickable(() => SettingsAdvanced = !expanded));
                if (expanded)
                {
                    var extra = Rows(advanced);
                    group.Add(compact ? SettingsCard(extra) : extra);
                }
            }
            groups.Add(group);
        }
        // Native phone clients connect to an existing host. Only desktop clients
        // expose hosting settings as preferences for this device.
        AddGroup(SettingsCaption(L("settings.this_device")), hostsLocally ? DeviceLinks : DeviceLinks.Take(1));
        var caption = Dynamic(() => SettingsCaption(hostName.Value is { Length: > 0 } name
            ? L("settings.machine_settings").Replace("%{name}", name) : L("settings.machine_settings_fallback")));
        AddGroup(caption, OperatingSystem.IsBrowser() ? DeviceLinks.Skip(1).Take(3).Concat(MachineLinks) : MachineLinks);
        return groups.Padding(compact ? 16 : 8, compact ? 16 : 2, compact ? 16 : 8, 12);
    }

    private Node SettingsNavRow(SettingLink link, bool compact) => Dynamic(() =>
    {
        var active = !compact && SettingsSection == link.Key;
        var icon = Design.Icon(link.Icon, compact ? 16 : 14).Foreground(active ? Design.Ink : Design.Muted);
        var row = Row(icon, Text(L(link.Key)).Color(Design.Ink)
            .FontWeight(active ? 500 : 400).FontSize(compact ? 16 : 14).Grow()).Gap(compact ? 12 : 6)
            .AlignItems(Align.Center).Height(compact ? 56 : 32).Padding(compact ? 16 : 10, 0, compact ? 16 : 10, 0)
            .CornerRadius(compact ? 0 : 10).Hover(style => style.Background(Design.Hover))
            .AccessibleName(L(link.Key)).Clickable(() => SetSettingsSection(link.Key))
            .TestId("settings-nav-" + link.Key.Split('.')[^1]);
        if (active) row.Background(Design.Active);
        if (compact) row.Add(Design.Icon("chevron-right", 16).Foreground(Design.Muted));
        return row;
    });

    private ScrollViewNode? settingsScroll;

    private Node SettingsContent() => settingsScroll = ScrollView(Dynamic(() =>
    {
        var section = Design.Compact && SettingsNested != null ? SettingsNested() : SettingsSection switch
        {
            "settings.general" => DeviceSettings(),
            "settings.threads" => ThreadSettings(),
            "settings.projects_section" => ProjectSettings(),
            "settings.providers" => ProviderSettings(),
            "control.title" => ControlSettings(),
            "settings.plugins" => PluginSettings(),
            "collaboration.title" or "collaborations.title" => CollaborationSettings(),
            "settings.usage" => UsageSettings(),
            "settings.browser" => BrowserSettings(),
            "settings.computer_use" => ComputerSettings(),
            "settings.source_control" => SourceControlSettings(),
            "settings.remote" => RemoteSettings(),
            "settings.traverse" => TraverseSettings(),
            "settings.spaces" => SpaceSettings(),
            "settings.group" => GroupSettings(),
            "settings.archived" => ArchivedSettings(),
            _ => MaintenanceSettings()
        };
        return Row(Column(section).AlignItems(Align.Stretch).MaxWidth(768).Grow())
            .Justify(Justify.Center).Padding(Design.Compact ? 16 : 24, 24, Design.Compact ? 16 : 24, 24);
    })).AlignSelf(Align.Stretch).Grow().TestId("settings-content");

    private static TextNode SettingsBodyText(string text) =>
        Text(text).FontSize(Design.Compact ? 16 : 14).LineHeight(Design.Compact ? 24 : 20);
    private static TextNode SettingsDetailText(string text) => Design.WrappedLabel(text).Color(Design.Muted)
        .FontSize(Design.Compact ? 14 : 12).LineHeight(Design.Compact ? 20 : 16);

    private static Node SettingsDivider() => Row(Spacer().Grow().Height(1).Background(Design.Border)).Padding(12, 0, 0, 0);

    internal static Node SettingsCaption(string caption) => Text(caption).FontSize(12).LineHeight(16).FontWeight(500)
        .Color(Design.Muted).Padding(12, 0, 0, 8);

    internal static Node SettingsCard(Node content) => new SettingsCardFrame(Column(content).AlignItems(Align.Stretch)
        .Padding(1).Background(Design.Popover).Border(1, Design.Border).CornerRadius(10).Clip());

    private static Node SettingFootnote(string text) => Design.WrappedLabel(text).Color(Design.Muted).FontSize(Design.Compact ? 14 : 12).LineHeight(Design.Compact ? 20 : 16).Padding(12, 4, 12, 0);

    private static Node SettingPanel(Node content) => SettingsCard(content.AlignSelf(Align.Stretch).Padding(12));

    private Node SettingGroup(string key, params Node[] rows)
    {
        var body = Column(rows).AlignItems(Align.Stretch);
        return Column(SettingsCaption(L(key)), SettingsCard(body)).AlignItems(Align.Stretch);
    }

    private Node SettingRow(string key, Node control, Node? reset = null, bool inlineControl = false)
    {
        var caption = Design.WrappedLabel(L(key)).FontSize(Design.Compact ? 16 : 14).LineHeight(Design.Compact ? 24 : 20).FontWeight(400).Color(Design.Ink);
        Node title = reset == null ? caption : Row(caption, reset).AlignItems(Align.Center).Gap(4);
        var labels = Column(title).AlignItems(Align.Stretch).Gap(2);
        var descKey = key == "settings.reset_all" ? "settings.restore_description" : key.EndsWith(".title", StringComparison.Ordinal) ? key[..^5] + "description" : key + "_description";
        if (L(descKey) != descKey) labels.Add(SettingsDetailText(L(descKey)));
        if (Design.Compact && !inlineControl)
            return Column(labels, control).AlignItems(Align.Start).Gap(8).Padding(12, 10, 12, 10).MinHeight(44);
        return Row(labels.Grow(), control).Gap(12).Padding(12, 10, 12, 10)
            .AlignItems(Align.Center).MinHeight(44);
    }

    private Node SettingToggle(string key, Func<bool> value, Action<bool> set, bool includeLabel = false, Node? reset = null)
    {
        var track = Row(Dynamic(() => Row(Spacer().Width(16).Height(16).CornerRadius(8)
                    .Background(() => Design.Compact ? window.Theme.Get(Design.Canvas).WithAlpha(1) : window.Theme.Get(Design.Canvas)))
                    .Justify(value() ? Justify.End : Justify.Start).AlignItems(Align.Center).Grow().Padding(2)))
            .Width(36).Height(20).AlignItems(Align.Stretch).CornerRadius(10)
            .Background(() => window.Theme.Get(value() ? Design.Blue : Design.Secondary));
        Node target = includeLabel ? SettingRow(key, track, reset, inlineControl: true) : track;
        return target.Clickable(() => set(!value())).Focusable().Role(SemanticRole.Switch).Semantics(s => s.Toggled(value()))
            .AccessibleName(L(key));
    }
}
