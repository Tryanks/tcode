using System.Runtime.CompilerServices;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private static readonly ElevationToken RailElevation = ElevationToken.Define(Elevation.ForDepth(3, false), Elevation.ForDepth(3, true), default);

    private Node ConversationWithToolRail()
    {
        var inlineTools = new Signal<bool>(false);
        var capacity = new Signal<int>(0);
        return new ChatAndRail(Conversation(inlineTools), Dynamic(() => capacity.Value > 0 ? ToolRailCards(capacity.Value) : null),
            count => window.Post(() =>
            {
                capacity.Value = count;
                inlineTools.Value = count == 0;
            })).Grow();
    }

    private sealed class ChatAndRail : Layout
    {
        private readonly Action<int> update;
        private int lastCapacity = -1;
        internal ChatAndRail(Node chat, Node rail, Action<int> update)
        {
            this.update = update;
            AddChild(Column(chat.Grow()).AlignItems(Align.Stretch));
            AddChild(Column(rail).AlignItems(Align.Stretch).Gap(8));
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            float width = constraints.MaxWidth, height = constraints.MaxHeight;
            float rail = Math.Clamp((width - 680) / 2 - 32, 220, 300);
            bool room = !Design.Compact && width >= 944;
            int capacity = room ? Math.Max(1, (int)((height - 40) / 27)) : 0;
            if (lastCapacity != capacity)
            {
                lastCapacity = capacity;
                update(capacity);
            }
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

    private sealed record RailFileTotals(bool Counted, int Added, int Removed);
    private readonly ConditionalWeakTable<JsonNode, RailFileTotals> railFileTotals = new();

    private static RailFileTotals ReadRailFileTotals(JsonNode file)
    {
        if ((string?)file["diff"] is not { } patch) return new(false, 0, 0);
        var lines = new UnifiedDiff(patch).Lines;
        return new(true, lines.Count(l => l.Old == null && l.New != null), lines.Count(l => l.Old != null && l.New == null));
    }

    private Node? ToolRailCards(int capacity)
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
            if (summary != null) head.Add(Text(summary).FontSize(12).LineHeight(16).Color(Design.Muted).MaxLines(1).Grow());
            var body = Column(head).AlignItems(Align.Stretch).Padding(12, 2, 12, 8).Gap(3);
            if (items.Count > 5)
            {
                var list = Column().AlignItems(Align.Stretch).Gap(3);
                foreach (var item in items) list.Add(item);
                body.Add(ScrollView(list).MaxHeight(160));
            }
            else foreach (var item in items) body.Add(item);
            rows.Add(body.Background(Design.Popover).CornerRadius(10).Border(1, Design.Border)
                .Elevation(RailElevation));
            count++;
        }

        if (SessionStatus?["goal"] is { } goal)
        {
            var objective = Column(Text(ToolString(goal, "objective")).Wrap().MaxLines(4).FontSize(14))
                .AlignItems(Align.Stretch).Gap(4).Padding(4, 0);
            string status = ToolString(goal, "status");
            if (status != "complete" && (string?)goal["last_check"] is { Length: > 0 } check)
                objective.Add(Text(L("composer.goal_last_check").Replace("%{reason}", check)).Wrap().MaxLines(3).FontSize(12).LineHeight(16).Color(Design.Muted));
            var labels = new List<string> { L("composer.goal_" + status) };
            if (goal["tokens_used"] is { } used)
                labels.Add(L(goal["token_budget"] == null ? "composer.goal_tokens" : "composer.goal_tokens_of_budget")
                    .Replace("%{used}", ContextTokens(ObservedTokenCount(used)))
                    .Replace("%{budget}", ContextTokens(ObservedTokenCount(goal["token_budget"]))));
            if (goal["checks"] is { } checks) labels.Add(L("composer.goal_checks").Replace("%{count}", checks.ToString()));
            Card("circle-dot", "chat.rail_goal", null, [objective], string.Join(" · ", labels));
        }

        var steps = ToolItems(Plan?["steps"]).ToList();
        var planRows = new List<Node>();
        string? progress = null;
        if (ToolString(Plan, "explanation") is { Length: > 0 } explanation)
            planRows.Add(Text(explanation).FontSize(12).LineHeight(16).MaxLines(3).Wrap().Color(Design.Muted));
        if (steps.Count > 0)
        {
            progress = L("tasks.progress").Replace("%{done}", steps.Count(step => ToolString(step, "status") == "completed").ToString())
                .Replace("%{total}", steps.Count.ToString());
            if (steps.FirstOrDefault(step => ToolString(step, "status") == "in_progress") is { } current)
                progress += " · " + ToolString(current, "step");
        }
        foreach (var step in steps)
        {
            bool done = ToolString(step, "status") == "completed";
            planRows.Add(Text(Span(ToolString(step, "step")).Strikethrough(done)).FontSize(14).LineHeight(20).MaxLines(2).Wrap()
                .Color(done ? Design.Muted : Design.Ink).Padding(2, 4).Clickable(() => OpenTool("tasks")));
        }
        Card("map", "chat.rail_plan", "tasks", planRows, progress);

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
                Text(state).FontSize(12).LineHeight(16).Color(pending ? Design.Warning : Design.Muted),
                Text(model.Length > 0 ? "· " + model : "").FontSize(12).LineHeight(16).Color(Design.Muted)).Gap(4))
                .AlignItems(Align.Stretch).Gap(1).Padding(3, 3).Clickable(() => _ = OpenThreadAnchor(new(id, null, null), beside: true)).AccessibleName(name));
        }
        foreach (var agent in ToolItems(SessionStatus?["native_subagents"]))
            agents.Add(Text((string?)agent["description"] ?? ToolString(agent, "agent_type")).FontSize(14).MaxLines(1).Clickable(() => OpenTool("agents")));
        Card("bot", "agents.title", "agents", agents, awaiting > 0
            ? L(awaiting == 1 ? "agents.summary_unsettled_one" : "agents.summary_unsettled").Replace("%{count}", awaiting.ToString()) : null);

        var entries = Transcript();
        var commands = RailCommands(entries, Math.Max(1, capacity - count * 2), out var commandSummary);
        Card("square-terminal", "chat.rail_commands", null, commands, commandSummary);
        Card("monitor", "chat.rail_screen", null, RailScreens(entries));

        if (ToolTurns().LastOrDefault(t => t.Ended.HasValue) is { } changes)
        {
            var fileRows = new List<Node>();
            int added = 0, removed = 0, uncounted = 0;
            foreach (var file in ToolItems(changes.Files))
            {
                string path = ToolString(file, "path").Replace('\\', '/');
                var row = Row(Text(path.Split('/').Last()).Font(Design.Mono).MaxLines(1).FontSize(12).LineHeight(16).Grow())
                    .Gap(4).Padding(4, 4).AlignItems(Align.Center).ToolTip(path).Clickable(() =>
                        OpenChange(changes.Id, path));
                var totals = railFileTotals.GetValue(file, ReadRailFileTotals);
                if (totals.Counted)
                {
                    added += totals.Added;
                    removed += totals.Removed;
                    row.Add(Text("+" + totals.Added).FontSize(12).LineHeight(16).Color(Design.Positive));
                    row.Add(Text("−" + totals.Removed).FontSize(12).LineHeight(16).Color(Design.Negative));
                }
                else uncounted++;
                fileRows.Add(row);
            }
            string files = L(fileRows.Count == 1 ? "diff.files_changed_one" : "diff.files_changed")
                .Replace("%{count}", fileRows.Count.ToString());
            if (changes.Partial) files += " " + L("chat.changed_files_partial");
            var summary = string.Join(" · ", ScopeLabel(changes), ThreadAge(changes.Ended!.Value / 1000), files, $"+{added} −{removed}");
            if (uncounted > 0) summary += " · " + L("chat.changed_files_uncounted").Replace("%{count}", uncounted.ToString());
            Card("file", "chat.rail_changes", "diff", fileRows, summary);
        }

        var prs = new List<Node>();
        foreach (var link in ToolItems(SessionMeta?["pull_requests"]))
        {
            if (ToolString(link, "source") == "dismissed" || link["key"] is not { } key) continue;
            var snapshot = link["snapshot"];
            string title = ToolString(snapshot, "title");
            if (title.Length == 0) title = ToolString(key, "repository");
            string name = $"#{key["number"]} {title}";
            var row = Row(Text("#" + key["number"]).FontSize(14).Color(Design.Muted),
                    Text(title).FontSize(14).MaxLines(1).MinWidth(0).Grow(),
                    Design.Icon("git-pull-request", 13).Foreground(ToolString(snapshot, "state") switch
                    {
                        "open" => Design.Positive, "merged" => Design.Merged, "closed" => Design.Negative, _ => Design.Muted
                    }))
                .AlignItems(Align.Center).Gap(4).Padding(4, 4);
            if (snapshot?["review_decision"]?.ToString() == "approved") row.Add(Design.Icon("circle-check", 13).Foreground(Design.Positive));
            if (snapshot?["checks_state"]?.ToString() == "passing") row.Add(Design.Icon("badge-check", 13).Foreground(Design.Positive));
            prs.Add(row.Clickable(() => { OpenTool("pull_requests"); _ = ReadPullRequest(key); }).AccessibleName(name));
        }
        Card("git-pull-request", "pull_requests.title", "pull_requests", prs);
        Card("info", "chat.rail_thread", null, RailThread());
        return count == 0 ? null : ScrollView(rows).TestId("activity-rail");
    }
}
