using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node SideToolPanel() => Column(
        Dynamic(() =>
        {
            _ = LanguageRevision;
            var page = (ToolPage)SideTool;
            if (page == ToolPage.Preview) return null;
            var strip = Row().AlignItems(Align.Center).Gap(4).Height(39).Padding(8, 0);
            Node Tab(string key, string icon, ToolPage tab, Func<int>? count = null)
            {
                var label = L(key);
                var item = Row(Design.Icon(icon, 15), Text(label).FontSize(14).Color(tab == page ? Design.Ink : Design.Muted))
                    .Gap(5).Height(37).AlignItems(Align.Center);
                if (count != null) item.Add(Text(() => count().ToString()).FontSize(13).Color(Design.Muted));
                var underline = Stack().Height(2);
                if (tab == page) underline.Background(Design.Ink);
                return Column(item, underline)
                    .AlignItems(Align.Stretch).Padding(8, 0).Clickable(() => SelectTool(tab)).AccessibleName(label).ToolTip(label)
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
            ToolPage.PullRequests => PullRequestsView(),
            ToolPage.Preview => PreviewView(),
            ToolPage.Tasks => ToolPlan(),
            ToolPage.Agents => OriginalAgentsPanel(),
            _ => GitView(),
        }).Grow()
    ).AlignItems(Align.Stretch).Background(Design.Paper).Grow().TestId("side-tool-panel");

    private IEnumerable<JsonNode> ChildToolSessions() => Common.Sessions.Values.Where(s => ToolString(s, "parent_session_id") == SessionId);

    private Node ToolPlan() => Dynamic(() =>
    {
        _ = Revision;
        var steps = ToolItems(Plan?["steps"]).ToList();
        if (steps.Count == 0) return Column(ToolEmpty("list-ordered", "tasks.empty_title", "tasks.empty_desc")).AlignItems(Align.Stretch);
        var list = Column().AlignItems(Align.Stretch).Gap(6).Padding(12);
        if (ToolString(Plan, "explanation") is { Length: > 0 } note) list.Add(Text(note).Wrap().Color(Design.Muted));
        foreach (var step in steps)
        {
            string icon = ToolString(step, "status") switch { "completed" => "circle-check", "inProgress" => "circle-dot", _ => "circle-dashed" };
            list.Add(Row(Design.Icon(icon, 15), Text(ToolString(step, "step")).Wrap().Grow()).AlignItems(Align.Center).Gap(8));
        }
        return ScrollView(list).Grow();
    });

    private Node ToolEmpty(string icon, string title, string? caption = null, Node? action = null)
    {
        var content = Column(Design.Icon(icon, 24), Text(L(title)).FontSize(17).FontWeight(600).Color(Design.Ink).MaxWidth(280).TextAlign(TextAlignment.Center))
            .AlignItems(Align.Center).Justify(Justify.Center).Gap(8).Padding(24).Grow();
        if (caption != null) content.Add(Text(L(caption)).FontSize(14).Color(Design.Muted).MaxWidth(280).TextAlign(TextAlignment.Center).Wrap());
        if (action != null) content.Add(action);
        return content;
    }
}
