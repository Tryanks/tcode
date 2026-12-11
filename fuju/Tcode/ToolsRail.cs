using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private static readonly ElevationToken RailElevation = ElevationToken.Define(Elevation.ForDepth(3, false), Elevation.ForDepth(3, true), default);

    private Node ConversationWithToolRail() => new ChatAndRail(Conversation(), Dynamic(ToolRailCards)).Grow();

    private sealed class ChatAndRail : Layout
    {
        internal ChatAndRail(Node chat, Node rail)
        {
            AddChild(Column(chat.Grow()).AlignItems(Align.Stretch));
            AddChild(Column(rail).AlignItems(Align.Stretch).Gap(8));
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            float width = constraints.MaxWidth, height = constraints.MaxHeight;
            float rail = Math.Clamp((width - 680) / 2 - 32, 220, 300);
            bool room = !Design.Compact && width >= 944;
            var cards = children[1].Measure(new Constraints(room ? rail : 0, room ? rail : 0, 0, height));
            float reach = room && cards.Height > 0
                ? Math.Min(Math.Clamp(680 + 2 * (rail + 32) - width, 0, rail + 8), Math.Max(0, width - 717))
                : 0;
            children[0].Measure(Constraints.Tight(new Size(width - reach, height)));
            children[0].Place(0, 0);
            children[1].Place(room ? width - rail - 16 : width, 0);
            return new Size(width, height);
        }
    }

    private Node? ToolRailCards()
    {
        _ = Revision;
        _ = IndexRevision;
        if (SessionId.Length == 0) return null;
        var rows = Column().AlignItems(Align.Stretch).Gap(8);
        int count = 0;
        void Card(string icon, string title, string? mode, List<Node> items, string? summary = null)
        {
            if (items.Count == 0 || mode != null && IsToolOpen(mode)) return;
            var head = Row(Design.Icon(icon, 14), Text(L(title)).FontSize(14).FontWeight(500).MaxLines(1))
                .AlignItems(Align.Center).Gap(5).Height(24);
            if (mode != null) head.Clickable(() => OpenTool(mode));
            if (summary != null) head.Add(Text(summary).FontSize(12).Color(Design.Muted).MaxLines(1).Grow());
            var body = Column(head).AlignItems(Align.Stretch).Padding(12, 2, 12, 8).Gap(3);
            if (items.Count > 5)
            {
                var list = Column().AlignItems(Align.Stretch).Gap(3);
                foreach (var item in items) list.Add(item);
                body.Add(ScrollView(list).MaxHeight(160));
            }
            else foreach (var item in items) body.Add(item);
            rows.Add(body.Background(Design.Popover).CornerRadius(10).Border(1, Design.Border)
                .Elevation(RailElevation).Clip());
            count++;
        }

        if (SessionStatus?["goal"] is { } goal)
        {
            var objective = new List<Node> { Text(ToolString(goal, "objective")).Wrap().MaxLines(4).FontSize(14) };
            string status = ToolString(goal, "status");
            if (status != "complete" && (string?)goal["last_check"] is { Length: > 0 } check)
                objective.Add(Text(L("composer.goal_last_check").Replace("%{reason}", check)).Wrap().MaxLines(3).FontSize(12).Color(Design.Muted));
            var labels = new List<string> { L("composer.goal_" + status) };
            if (goal["tokens_used"] is { } used)
                labels.Add(L(goal["token_budget"] == null ? "composer.goal_tokens" : "composer.goal_tokens_of_budget")
                    .Replace("%{used}", used.ToString()).Replace("%{budget}", goal["token_budget"]?.ToString()));
            if (goal["checks"] is { } checks) labels.Add(L("composer.goal_checks").Replace("%{count}", checks.ToString()));
            Card("circle-dot", "chat.rail_goal", null, objective, string.Join(" · ", labels));
        }

        var steps = ToolItems(Plan?["steps"]).Select(step => (Node)Row(
            Design.Icon(ToolString(step, "status") == "completed" ? "circle-check" : "circle", 13),
            Text(ToolString(step, "step")).FontSize(13).MaxLines(2).Grow()).AlignItems(Align.Center).Gap(6)
            .Clickable(() => OpenTool("tasks"))).ToList();
        Card("map", "tasks.tab", "tasks", steps);

        var agents = new List<Node>();
        int awaiting = 0;
        foreach (var agent in ChildToolSessions())
        {
            string id = ToolString(agent, "id"), name = ToolString(agent, "title");
            var activity = Common.Activity?[id]?["agent"];
            bool pending = ToolString(activity, "delivery") == "awaiting_settle";
            if (pending) awaiting++;
            string state = pending ? L("agents.delivery_awaiting") : L("agents.state_" + (ToolString(activity, "execution") is { Length: > 0 } e ? e : "finished"));
            string model = ToolString(agent, "model");
            agents.Add(Column(Text(name).FontSize(14).Color(Design.Ink).MaxLines(1), Row(
                Text(state).FontSize(12).Color(pending ? Design.Warning : Design.Muted),
                Text(model.Length > 0 ? "· " + model : "").FontSize(12).Color(Design.Muted)).Gap(4))
                .AlignItems(Align.Stretch).Gap(1).Padding(3, 3).Clickable(() => SelectSession(id)).AccessibleName(name));
        }
        foreach (var agent in ToolItems(SessionStatus?["native_subagents"]))
            agents.Add(Text((string?)agent["description"] ?? ToolString(agent, "agent_type")).FontSize(14).MaxLines(1).Clickable(() => OpenTool("agents")));
        Card("bot", "agents.title", "agents", agents, awaiting > 0
            ? L(awaiting == 1 ? "agents.summary_unsettled_one" : "agents.summary_unsettled").Replace("%{count}", awaiting.ToString()) : null);

        var entries = conversationLog.Read(HostId, SessionId, Records);
        var commands = RailCommands(entries, out var commandSummary);
        Card("square-terminal", "chat.rail_commands", null, commands, commandSummary);
        Card("monitor", "chat.rail_screen", null, RailScreens(entries));

        var files = ToolTurns().LastOrDefault();
        if (files != null)
            Card("file", "diff.title", "diff", files.Files.OfType<JsonObject>().Select(file =>
                (Node)Text(ToolString(file, "path").Replace('\\', '/').Split('/').Last()).MaxLines(1).FontSize(13)
                .Clickable(() => OpenTool("diff"))).ToList());

        var prs = new List<Node>();
        foreach (var link in ToolItems(SessionMeta?["pull_requests"]))
        {
            if (ToolString(link, "source") == "dismissed" || link["key"] is not { } key) continue;
            var snapshot = link["snapshot"];
            string name = $"#{key["number"]} {ToolString(snapshot, "title")}";
            var row = Row(Text(name).FontSize(14).MaxLines(1).Grow(), Design.Icon("git-pull-request", 13))
                .AlignItems(Align.Center).Gap(5).Padding(3, 4);
            if (snapshot?["review_decision"]?.ToString() == "approved") row.Add(Design.Icon("circle-check", 13));
            if (snapshot?["checks_state"]?.ToString() == "passing") row.Add(Design.Icon("badge-check", 13));
            prs.Add(row.Clickable(() => { OpenTool("pull_requests"); _ = ReadPullRequest(key); }).AccessibleName(name));
        }
        Card("git-pull-request", "pull_requests.title", "pull_requests", prs);
        Card("info", "chat.rail_thread", null, RailThread());
        return count == 0 ? null : rows;
    }
}
