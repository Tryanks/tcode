using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node SideToolPanel() => SideToolPanel(covering: false, webCover: false);

    // GPUI lifts the right drawer to an opaque popover when it covers the chat.
    private Node CoveringSidePanel() => SideToolPanel(covering: true, webCover: OperatingSystem.IsBrowser());

    private Node SideToolPanel(bool covering, bool webCover) => Column(
        Dynamic(() =>
        {
            _ = LanguageRevision;
            var page = (ToolPage)SideTool;
            if (page == ToolPage.Preview) return null;
            var strip = Row().AlignItems(Align.Center).Gap(4).Height(39).Padding(8, 0);
            Node Tab(string key, string icon, ToolPage tab, Func<int>? count = null)
            {
                var label = L(key);
                var item = Row(Design.Icon(icon, webCover ? 16 : 15), Text(label).FontSize(14).Color(tab == page ? Design.Ink : Design.Muted))
                    .Gap(webCover ? 6 : 5).Height(39).AlignItems(Align.Center);
                if (count != null) item.Add(Text(() => count().ToString()).FontSize(13).Color(Design.Muted));
                if (tab == page) item.Border(new Insets(0, 0, 0, 2), Design.Ink);
                return Column(item)
                    .AlignItems(Align.Stretch).Padding(webCover ? 10 : 8, 0).Clickable(() => SelectTool(tab)).AccessibleName(label).ToolTip(label)
                    .TestId("tool-" + tab.ToString().ToLowerInvariant());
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
            strip.Add(Tab("diff.title", "file", ToolPage.Changes));
            strip.Add(Tab("tasks.tab", "map", ToolPage.Tasks));
            strip.Add(Show(() => page == ToolPage.Agents || Agents() > 0,
                () => Tab("agents.title", "bot", ToolPage.Agents, Agents)));
            strip.Add(Tab("pull_requests.title", "git-pull-request", ToolPage.PullRequests, PullRequests));
            strip.Add(Spacer().Grow());
            strip.Add(Design.IconButton(DockExpanded ? "minimize-2" : "maximize-2",
                L(DockExpanded ? "diff.restore_width" : "diff.expand_width"), () => DockExpanded = !DockExpanded, 14));
            strip.Add(Design.IconButton("close", L("diff.close"), () => CloseTool(), 14).TestId("close-side-tool"));
            strip.Add(Design.Caption());
            return Column(strip, Stack().Height(1).Background(Design.Border)).AlignItems(Align.Stretch);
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
