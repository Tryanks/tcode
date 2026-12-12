using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Graphics;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node SideToolPanel() => SideToolPanel(covering: false, webCover: false);

    // GPUI lifts the right drawer to an opaque popover when it covers the chat.
    private Node CoveringSidePanel() => SideToolPanel(covering: true, webCover: OperatingSystem.IsBrowser());

    // GPUI measures the labelled tabs against the space left by the window and drawer buttons.
    // Measure the full row even when collapsed so a resize, translation or new count can restore it.
    private sealed class FittedToolTabs : Node
    {
        private readonly ToolTab[] tabs;

        internal FittedToolTabs(params ToolTab[] tabs)
        {
            this.tabs = tabs;
            foreach (var tab in tabs) AddChild(tab);
        }

        protected override Size MeasureContent(LayoutPass pass, in Constraints constraints, in Edges padding)
        {
            float full = -4;
            foreach (var tab in tabs)
                if (tab.IsVisible) full += 4 + tab.LabelWidth(pass);
            bool iconsOnly = full > constraints.MaxWidth;
            float x = 0;
            foreach (var tab in tabs)
            {
                if (!tab.IsVisible) continue;
                tab.UseIcons(iconsOnly);
                var size = tab.Measure(pass, Constraints.Unbounded);
                float left = pass.IsRightToLeft ? constraints.Constrain(new Size(full, 40)).Width - x - size.Width : x;
                tab.SetPosition(new Point(padding.Left + left, padding.Top));
                x += size.Width + 4;
            }
            return constraints.Constrain(new Size(Math.Max(0, x - 4), 40));
        }
    }

    // Keep the keyboard target, pointer handler and accessibility identity on the tab
    // while a resize switches between its labelled and icon-only presentations.
    private sealed class ToolTab : Node
    {
        private readonly Node label, icon;
        private Size labelSize;

        internal ToolTab(Node label, Node icon)
        {
            this.label = label;
            this.icon = icon;
            icon.IsVisible = false;
            AddChild(label);
            AddChild(icon);
        }

        internal float LabelWidth(LayoutPass pass)
        {
            labelSize = label.Measure(pass, Constraints.Unbounded);
            return labelSize.Width;
        }

        internal void UseIcons(bool value)
        {
            icon.IsVisible = value;
            label.IsVisible = !value;
        }

        protected override Size MeasureContent(LayoutPass pass, in Constraints constraints, in Edges padding)
        {
            var face = icon.IsVisible ? icon : label;
            var size = icon.IsVisible ? icon.Measure(pass, constraints) : labelSize;
            face.SetPosition(new Point(padding.Left, padding.Top));
            return size;
        }
    }

    private sealed class ToolTabFace : Node
    {
        private readonly bool selected;

        internal ToolTabFace(Node content, bool selected)
        {
            this.selected = selected;
            AddChild(content);
        }

        protected override void PaintContent(PaintContext context)
        {
            if (selected && WindowHost is { } host)
                context.FillQuad(new Rect(0, Bounds.Height - 2, Bounds.Width, 2), host.Theme.Get(Design.Ink), default, default, new CornerRadii(1));
        }
    }

    private Node SideToolPanel(bool covering, bool webCover) => Column(
        Dynamic(() =>
        {
            _ = LanguageRevision;
            var page = (ToolPage)SideTool;
            if (page == ToolPage.Preview) return null;
            ToolTab Tab(string key, string icon, ToolPage tab, Func<int>? count = null)
            {
                string label = L(key);
                var foreground = tab == page ? Design.Ink : Design.Muted;
                Node Face(bool iconsOnly)
                {
                    var item = Row(Design.Icon(icon, 16)).Foreground(foreground).AlignItems(Align.Center).Gap(6);
                    if (!iconsOnly)
                    {
                        item.Add(Text(label).FontSize(14).FontWeight(500).MaxLines(1));
                        if (count != null) item.Add(Text(() => count().ToString()).FontSize(14).FontWeight(500).Color(Design.Muted));
                    }
                    var cell = new ToolTabFace(item.Height(40), tab == page).Height(40);
                    if (iconsOnly) cell.Width(16);
                    return Row(cell).Padding(iconsOnly ? 6 : 10, 0).AlignItems(Align.Center).Height(40);
                }
                return new ToolTab(Face(false), Face(true)).Role(SemanticRole.Tab)
                    .Clickable(() => SelectTool(tab)).AccessibleName(label).ToolTip(label).TestId("tool-" + tab.ToString().ToLowerInvariant());
            }
            int Agents()
            {
                _ = Revision;
                return ToolItems(SessionStatus?["native_subagents"]).Count() + ChildToolSessions().Count();
            }
            int PullRequests()
            {
                _ = Revision;
                return ToolItems(SessionMeta?["pull_requests"]).Count(p => ToolString(p, "source") != "dismissed");
            }
            var tabs = new FittedToolTabs(Tab("diff.title", "file", ToolPage.Changes),
                    Tab("tasks.tab", "map", ToolPage.Tasks),
                    Tab("agents.title", "bot", ToolPage.Agents, Agents).Visible(() => page == ToolPage.Agents || Agents() > 0),
                    Tab("pull_requests.title", "git-pull-request", ToolPage.PullRequests, PullRequests))
                .Grow().MinWidth(0).Clip().Role(SemanticRole.TabList);
            var strip = Row(tabs, Spacer().Width(8),
                Design.IconButton(DockExpanded ? "minimize" : "maximize",
                    L(DockExpanded ? "diff.restore_width" : "diff.expand_width"), () => DockExpanded = !DockExpanded, 14, 24),
                Design.IconButton("close", L("diff.close"), () => CloseTool(), 14, 24).TestId("close-side-tool"))
                .AlignItems(Align.Center).Gap(4).Height(40).Padding(8, 0);
            if (OperatingSystem.IsWindows()) strip.Add(Design.Caption());
            return Stack(Spacer().Height(1).Background(Design.Border).AlignSelf(Align.Stretch, Align.End),
                strip.AlignSelf(Align.Stretch, Align.Stretch)).Height(40);
        }),
        Dynamic(() => (ToolPage)SideTool switch
        {
            ToolPage.PullRequests => PullRequestsView(webCover),
            ToolPage.Preview => PreviewView(),
            ToolPage.Tasks => ToolPlan(webCover),
            ToolPage.Agents => OriginalAgentsPanel(),
            _ => GitView(webCover),
        }).Grow()
    ).AlignItems(Align.Stretch).Background(covering ? Design.Popover : Design.DockedPaper)
        .Border(new Insets(covering ? 1 : 0, 0, 0, 0), Design.Border).Grow().TestId("side-tool-panel");

    private IEnumerable<JsonNode> ChildToolSessions() => Common.Sessions.Values.Where(s => ToolString(s, "parent_session_id") == SessionId);

    private Node ToolPlan(bool webCover = false) => Dynamic(() =>
    {
        _ = Revision;
        var steps = ToolItems(Plan?["steps"]).ToList();
        if (steps.Count == 0) return Column(ToolEmpty("list-ordered", "tasks.empty_title", "tasks.empty_desc", webCover: webCover)).AlignItems(Align.Stretch);
        var list = Column().AlignItems(Align.Stretch).Gap(6).Padding(12);
        if (ToolString(Plan, "explanation") is { Length: > 0 } note) list.Add(Text(note).Wrap().Color(Design.Muted));
        foreach (var step in steps)
        {
            string icon = ToolString(step, "status") switch { "completed" => "circle-check", "inProgress" => "circle-dot", _ => "circle-dashed" };
            list.Add(Row(Design.Icon(icon, 15), Text(ToolString(step, "step")).Wrap().Grow()).AlignItems(Align.Center).Gap(8));
        }
        return ScrollView(list).Grow();
    });

    private Node ToolEmpty(string icon, string title, string? caption = null, Node? action = null, bool webCover = false)
    {
        var glyph = Design.Icon(icon, 24);
        var label = Text(L(title)).FontSize(webCover ? 18 : 17).FontWeight(600).Color(Design.Ink).MaxWidth(280).TextAlign(TextAlignment.Center);
        if (webCover)
        {
            glyph.Foreground(Design.Muted);
            label.LineHeight(28);
        }
        var content = Column(glyph, label).AlignItems(Align.Center).Justify(Justify.Center).Gap(8).Padding(24).Grow();
        if (caption != null)
        {
            var body = Text(L(caption)).FontSize(14).Color(Design.Muted).MaxWidth(280).TextAlign(TextAlignment.Center).Wrap();
            if (webCover) body.LineHeight(20);
            content.Add(body);
        }
        if (action != null) content.Add(webCover ? Column(action).Padding(0, 4, 0, 0) : action);
        return content;
    }
}
