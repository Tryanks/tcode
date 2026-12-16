using Fuju;
using Fuju.Fluent;
using Fuju.Input;
using Fuju.Theming;
using Fuju.Accessibility;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node PaletteView() => new PaletteDialog(this);

    private sealed class PaletteDialog(Workspace owner) : Component
    {
        protected override Node Build() => owner.RenderPalette(Unmounted);
    }

    private Node RenderPalette(CancellationToken lifetime)
    {
        bool picker = paletteProject != null;
        var search = new Signal<string>("");
        int initial = picker ? DraftProjectMatches("").FindIndex(item => item.Current) : 0;
        var selected = new Signal<int>(Math.Max(0, initial));
        var pages = new PaletteSearch(lifetime);
        var options = new List<Node>();
        ScrollViewNode? scroll = null;
        void SearchFor(string value)
        {
            search.Value = value;
            selected.Value = 0;
            scroll?.ScrollTo(0, 0, animate: false);
            if (!picker) pages.Search(value.Trim(), PaletteHosts());
        }
        List<PaletteItem> Matches() => picker ? DraftProjectMatches(search.Value.Trim()) : CommandMatches(search.Value.Trim(), pages);
        void Choose(PaletteItem item)
        {
            if (item.KeepOpen) { item.Select(); return; }
            DismissPalette();
            if (conversationScope is { IsDisposed: false } scope) scope.Run(item.Select);
        }
        void Reveal()
        {
            if (selected.Value < options.Count && options[selected.Value] is { IsMounted: true } item)
                scroll?.ScrollIntoView(item);
        }
        string Label(string key)
        {
            _ = LanguageRevision;
            return L("palette." + key);
        }
        string Placeholder() => Label(picker ? "projects_placeholder" : "placeholder");
        var input = TextField(() => search.Value, SearchFor)
            .Placeholder(Placeholder).AccessibleName(Placeholder).TestId("palette-query").Height(38).Grow()
            .Foreground(Design.Ink).Font(Design.Sans).FontSize(14).Background(Color.Transparent).Border(0, Color.Transparent)
            .Hover(s => s.Background(Color.Transparent).BorderWidth(0))
            .Focused(s => s.Background(Color.Transparent).BorderWidth(0));
        var results = scroll = ScrollView(Dynamic(() =>
        {
            _ = LanguageRevision;
            options.Clear();
            var items = Matches();
            var rows = Column().AlignItems(Align.Stretch).Padding(Design.Compact ? 16 : 8, 8);
            if (picker) rows.Role(SemanticRole.ListBox).AccessibleName(L("palette.projects_results"));
            else
            {
                rows.AccessibleName(L("palette.results"));
                foreach (var host in PaletteHosts())
                    if (pages.For(host)?.Warning is { Length: > 0 } problem)
                        rows.Add(Text(L("palette.messages_unreadable").Replace("%{reason}", problem))
                            .Wrap().Padding(8).Foreground(Design.Muted));
            }
            if (items.Count == 0) rows.Add(Text(L("palette.no_matches")).Padding(8).Foreground(Design.Muted));
            string? group = null;
            for (int i = 0; i < items.Count; i++)
            {
                var item = items[i];
                if (!picker && group != item.Group)
                {
                    rows.Add(Text(item.Group).FontSize(12).LineHeight(16).FontWeight(500).Foreground(Design.Muted).Padding(8, 4));
                    group = item.Group;
                }
                int index = i;
                if (picker)
                {
                    Node art = item.ProjectIcon == null ? Design.Icon(item.Icon, 16).Foreground(Design.Muted) : (item.Host ?? this).ProjectArtwork(item.ProjectIcon, 16);
                    var name = Text(item.Title).MaxLines(1).FontSize(Design.Compact ? 16 : 14).FontWeight(item.Current ? 500 : 400);
                    var line = Row(art, name).Gap(8).AlignItems(Align.Center);
                    if (item.HostName != null) line.Add(Text(item.HostName).MaxLines(1).FontSize(12).Color(Design.Muted));
                    line.Add(Spacer().Grow());
                    if (item.UpdatedAt.HasValue) line.Add(Text((item.Host ?? this).ThreadAge(item.UpdatedAt.Value)).FontSize(12).Color(Design.Muted));
                    line.Add(item.Current ? Design.Icon("check", 16).Foreground(Design.Blue) : Stack().Width(16));
                    rows.Add(Column(line.Height(Design.Compact ? 44 : 32).Padding(Design.Compact ? 12 : 10, 0).CornerRadius(8)
                        .Background(() => selected.Value == index ? window.Theme.Get(Design.Active) : Color.Transparent)
                        .Hover(st => st.Background(Design.Hover)).Role(SemanticRole.ListBoxOption)
                        .AccessibleName(item.HostName == null ? item.Title : item.Title + " · " + item.HostName)
                        .Semantics(st => st.Selected(selected.Value == index)).Clickable(() => Choose(item))).AlignItems(Align.Stretch).Padding(0, 0, 0, 4));
                    options.Add(rows.Children[^1]);
                    continue;
                }
                var text = Column(Text(item.Title).MaxLines(1)).MinWidth(0).Grow();
                if (item.Detail is { Length: > 0 })
                    text.Add(Text(item.Detail).MaxLines(1).FontSize(12).Foreground(Design.Muted));
                Node icon = item.ProjectIcon != null ? (item.Host ?? this).ProjectArtwork(item.ProjectIcon, 16) : Design.Icon(item.Icon, 16).Foreground(Design.Muted);
                var main = Row(icon, text);
                if (item.UpdatedAt is { } at)
                    main.Add(Text((item.Host ?? this).ThreadAge(at)).FontSize(12).Color(Design.Muted));
                rows.Add(Column(main
                    .AlignItems(Align.Center).Height(Design.Compact ? 56 : 48).Padding(Design.Compact ? 12 : 10, 0).Gap(Design.Compact ? 8 : 6).CornerRadius(10)
                    .Background(() => selected.Value == index ? Design.Active : Design.Sidebar)
                    .Hover(s => s.Background(Design.Hover)).Role(SemanticRole.Button).AccessibleName(item.Title)
                    .TestId(item.KeepOpen ? "palette-more" : "palette-option")
                    .Clickable(() =>
                    {
                        if (item.KeepOpen) { selected.Value = index; input.Focus(); }
                        Choose(item);
                    })).AlignItems(Align.Stretch).Padding(0, 0, 0, 4));
                options.Add(rows.Children[^1]);
            }
            return rows;
        })).Grow();
        var card = Column(Row(Design.Icon("search", 16).Foreground(Design.Muted), input)
                .Height(Design.Compact ? 44 : 40).Padding(8, 0).Gap(Design.Compact ? 4 : 3).AlignItems(Align.Center),
            results).AlignItems(Align.Stretch).Padding(Design.Compact ? 0 : 1).CornerRadius(14).Background(Design.Popover).Border(1, Design.Border)
            .Elevation(Design.OverlayShadow).Clip().FocusScope(contain: true).TestId("command-palette");
        if (!Design.Compact)
        {
            var footer = Row(Text(() => Label("navigate")), Text(() => Label("select")), Text(() => Label("close")))
                .FontSize(12).Foreground(Design.Muted).Gap(12).Padding(8, 0).Height(28).AlignItems(Align.Center);
            if (picker) { footer.Add(Spacer().Grow()); footer.Add(Text(() => Label("recent_first"))); }
            card.Add(footer);
        }
        card.Width(() => Design.Compact ? window.Size.Width : Math.Min(640, Math.Max(120, window.Size.Width - 32)))
            .Height(() => Math.Min(456, Math.Max(100, window.Size.Height - (Design.Compact ? 52 : 112))));
        input.OnKeyDown(e =>
        {
            if (e.Key != Key.ArrowDown && e.Key != Key.ArrowUp && e.Key != Key.Enter) return;
            var matches = Matches();
            if (matches.Count == 0) return;
            if (e.Key == Key.Enter) Choose(matches[Math.Min(selected.Value, matches.Count - 1)]);
            else
            {
                int step = e.Key == Key.ArrowDown ? 1 : -1;
                selected.Value = (selected.Value + step + matches.Count) % matches.Count;
                Reveal();
            }
            e.Handled = true;
        });
        window.Post(() => { if (input.IsMounted) { input.Focus(); Reveal(); } });
        return Stack(Stack().Background(Design.Scrim).Clickable(DismissPalette),
            Column(card).AlignItems(Align.Center).Justify(Design.Compact ? Justify.End : Justify.Start)
                .Padding(top: Design.Compact ? 0 : 96)).AlignItems(Align.Stretch).Grow();
    }
}
