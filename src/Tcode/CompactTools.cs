using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private void OpenCompactPanels()
    {
        var mode = Navigation("panel")?.ToString() ?? "diff";
        if (mode is not ("terminal" or "diff" or "plan" or "agents" or "pull_requests" or "preview") ||
            mode == "preview" && (!PreviewEnabled || !ToolAllowed("preview")) ||
            mode == "terminal" && !ToolAllowed("terminals")) mode = "diff";
        OpenTool(mode);
    }

    private Node CompactToolHeader(string title, string backTitle, Action back, params Node[] actions)
    {
        var previous = Row(Design.Icon("chevron-left", 16), Text(backTitle).FontSize(14).MaxLines(1)).Gap(3)
            .AlignItems(Align.Center).Clickable(back).AccessibleName(backTitle);
        return Column(Row(Row(previous).Grow().MinWidth(64), Text(title).FontSize(16).FontWeight(500).MaxLines(1),
            Row(actions).Grow().MinWidth(64).Gap(4).Justify(Justify.End).AlignItems(Align.Center))
            .Height(52).AlignItems(Align.Center).Padding(8, 0), Stack().Height(1).Background(Design.Border))
            .AlignItems(Align.Stretch);
    }

    private Node CompactPanelTabs(ToolPage selected, bool agents)
    {
        var track = Row().AlignItems(Align.Center).Gap(0).Padding(2).CornerRadius(9).Background(Design.Secondary);
        Node? active = null;
        void Tab(ToolPage page, string mode, string label)
        {
            var segment = Row(Text(L(label)).FontSize(14).MaxLines(1))
                .Justify(Justify.Center).AlignItems(Align.Center).Padding(9, 0).MinWidth(44).Height(44)
                .CornerRadius(7).Clickable(() => { if (selected != page) OpenTool(mode); }).AccessibleName(L(label))
                .TestId("compact-panel-" + mode);
            if (selected == page) active = segment.Background(Design.Paper);
            track.Add(segment);
        }
        if (ToolAllowed("terminals")) Tab(ToolPage.Terminal, "terminal", "terminal.title");
        Tab(ToolPage.Changes, "diff", "diff.title");
        Tab(ToolPage.Tasks, "tasks", "tasks.tab");
        if (agents) Tab(ToolPage.Agents, "agents", "agents.title");
        Tab(ToolPage.PullRequests, "pull_requests", "pull_requests.title");
        if (PreviewEnabled && ToolAllowed("preview")) Tab(ToolPage.Preview, "preview", "preview.title");

        var tabs = ScrollView(track, ScrollAxes.Horizontal).Height(48);
        if (active != null) tabs.ScrollIntoView(active);
        return tabs;
    }

    private Node CompactPanels() => Dynamic(() =>
    {
        var selected = SelectedTool;
        if (selected == ToolPage.PullRequests)
        {
            _ = PullRequestVersion;
            if (selectedPrKey is { } key) return PrDetails(key).Background(DesignWindow.CompactPageSurface).Grow();
        }
        var tabs = Show(() => selected == ToolPage.Agents || AgentRoster().Count > 0,
            () => CompactPanelTabs(selected, true), () => CompactPanelTabs(selected, false));
        var checkout = Dynamic(() =>
        {
            _ = Revision;
            return !ViewOnly && SessionStatus?["git_branch"] != null
                ? Column(CheckoutFooter(panelsHead: true)).Padding(8, 0, 8, 8)
                : null;
        });
        var page = Column(CompactToolHeader(L("chat.panels"), L("mobile.thread"), () => SetToolScreen("chat")),
            Column(tabs).Padding(16, 8).AlignItems(Align.Stretch), checkout).AlignItems(Align.Stretch).Grow();

        Node body = selected switch
        {
            ToolPage.Terminal => TerminalView(),
            ToolPage.Changes => GitView(),
            ToolPage.Tasks => ToolPlan(),
            ToolPage.Agents => OriginalAgentsPanel(),
            ToolPage.PullRequests => PullRequestsView(),
            _ => PreviewView(),
        };
        page.Add(body.Grow());
        return page.Background(DesignWindow.CompactPageSurface).Grow();
    }).Grow();
}
