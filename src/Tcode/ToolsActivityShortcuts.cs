using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node? ToolActivityShortcuts()
    {
        _ = Revision;
        _ = IndexRevision;
        if (SessionId.Length == 0) return null;
        var items = new List<Node>();
        var tasks = Elements(SessionStatus?["background_tasks"]).ToArray();
        if (tasks.Length > 0)
        {
            string label = L("background.pill").Replace("%{count}", tasks.Length.ToString());
            var content = Row(Spacer().Width(6).Height(6).CornerRadius(3).Background(Design.Muted),
                Text(label).FontSize(14).LineHeight(20)).AlignItems(Align.Center).Gap(6);
            var button = ActivityShortcut(content, label, "activity-background").Focusable();
            Node Body() => Dynamic(() =>
            {
                _ = Revision;
                var rows = BackgroundActivityRows(SessionId, Elements(SessionStatus?["background_tasks"]), []);
                return Design.Compact ? rows : Column(Text(L("background.title")).FontSize(14).FontWeight(500), rows)
                    .Width(340).AlignItems(Align.Stretch).Gap(4);
            });
            items.Add(Design.Compact
                ? button.Clickable(() => OpenConversationPopover(button, L("background.title"), "activity-background-sheet", _ => Body()))
                : button.Flyout(Body));
        }
        if ((Design.Compact || !IsToolOpen("agents")) && AgentActivityShortcut() is { } agents) items.Add(agents);
        if ((Design.Compact || !IsToolOpen("pull_requests")) && PullRequestActivityShortcut() is { } links) items.Add(links);
        if (SessionMeta?["fork_origin"] is { } origin)
        {
            string id = ToolString(origin, "thread_id");
            var source = ThreadMeta(id);
            string title = L("fork.forked_from").Replace("%{title}", (string?)source?["title"] ?? ToolString(origin, "title"));
            items.Add(ActivityShortcut(Row(Design.Icon("git-branch", 16), Text(title).FontSize(14).LineHeight(20).MaxLines(1))
                .AlignItems(Align.Center).Gap(6), title, "activity-fork").MaxWidth(240).Enabled(source != null).Clickable(() => SelectSession(id)));
        }
        if (items.Count == 0) return null;
        return ScrollView(Row(items.ToArray()).Gap(4).AlignItems(Align.Center).Height(38), ScrollAxes.Horizontal)
            .Height(38).TestId("tool-activity-shortcuts");
    }

    private Node? AgentActivityShortcut()
    {
        var children = ChildToolSessions().ToList();
        var mirrors = children.Where(child => child["native_subagent"] != null)
            .ToLookup(child => ToolString(child, "native_subagent"));
        var native = ToolItems(SessionStatus?["native_subagents"])
            .Where(agent => !mirrors[ToolString(agent, "item_id")].Any(IsRowSettled)).ToList();
        var dispatched = children.Where(child => child["native_subagent"] == null).ToList();
        var deliveries = dispatched.Select(child =>
        {
            var activity = BrowserActivity(child)?["agent"]?["delivery"];
            if (activity != null) return activity.ToString();
            if (IsRowSettled(child)) return "settled";
            if (child["cancelled_at"] != null || child["archived_at"] != null) return "not_delivered";
            return ToolString(child["expectation"], "state") is "reported" or "unreported" or "failed"
                ? "awaiting_settle" : "running";
        }).ToList();
        foreach (var remote in ToolItems(SessionMeta?["remote_children"]).Where(row => ToolBool(row, "subagent")))
            deliveries.Add(ToolString(remote, "state") switch
            {
                "running" => "running",
                "reported" or "failed" => ToolString(remote, "pending") == "settle" ? "settled" : "awaiting_settle",
                "settled" => "settled",
                _ => "not_delivered",
            });
        if (native.Count == 0 && deliveries.Count == 0 && mirrors.Count == 0) return null;
        int count = deliveries.Count(value => value != "settled") + native.Count;
        string label = L(count switch { 0 => "agents.title", 1 => "agents.pill_one", _ => "agents.pill" })
            .Replace("%{count}", count.ToString());
        var content = Row(Design.Icon("bot", 16), Text(label).FontSize(14).LineHeight(20).Color(Design.Ink).MaxLines(1))
            .Gap(6).AlignItems(Align.Center);
        bool running = deliveries.Contains("running") || native.Any(agent => ToolString(agent, "status") == "in_progress");
        if (running || deliveries.Contains("awaiting_settle"))
            content.Add(Spacer().Width(6).Height(6).CornerRadius(3).Background(running ? Design.Blue : Design.Warning));
        return ActivityToolButton(content, label, "agents", "agents.title", OriginalAgentsPanel);
    }

    private Node? PullRequestActivityShortcut()
    {
        var links = ToolItems(SessionMeta?["pull_requests"])
            .Where(link => ToolString(link, "source") != "dismissed" && link["key"]?["number"] != null).ToArray();
        if (links.Length == 0) return null;
        var parts = Row().Gap(4).AlignItems(Align.Center);
        string summary = L("pull_requests.linked_count").Replace("%{count}", links.Length.ToString());
        if (links.Length > 2)
            parts.Add(Row(Design.Icon("git-pull-request", 12), Text(summary).FontSize(12).LineHeight(16).Color(Design.Ink))
                .Gap(2).AlignItems(Align.Center));
        else foreach (var link in links)
        {
            var snapshot = link["snapshot"];
            string number = link["key"]!["number"]!.ToString();
            var (glyph, tone, state) = ToolString(snapshot, "state") switch
            {
                "open" when ToolBool(snapshot, "is_draft") => ("git-pull-request-draft", Design.Muted, "draft_lower"),
                "open" => ("git-pull-request", Design.Positive, "open_lower"),
                "merged" => ("git-merge", Design.Merged, "merged_lower"),
                "closed" => ("git-pull-request-closed", Design.Danger, "closed_lower"),
                _ => ("git-pull-request", Design.Muted, "unknown"),
            };
            parts.Add(Row(Design.Icon(glyph, 12).Foreground(tone), Text("#" + number).FontSize(12).LineHeight(16).Color(tone))
                .Gap(2).AlignItems(Align.Center));
            if (links.Length == 1) summary = L("pull_requests.badge_single").Replace("%{number}", number)
                .Replace("%{state}", L("pull_requests.state_" + state));
        }
        if (ToolItems(Common.Activity?[SessionId]?["wakes"]?["pull_requests"])
            .Any(key => links.Any(link => JsonNode.DeepEquals(key, link["key"]))))
            parts.Add(Design.Icon("eye", 12).Foreground(Design.Muted));
        return ActivityToolButton(parts, summary, "pull_requests", "pull_requests.title", () => PullRequestsView());
    }

    private Node ActivityToolButton(Node content, string label, string mode, string titleKey, Func<Node> panel)
    {
        string id = "activity-" + mode.Replace('_', '-');
        var button = ActivityShortcut(content, label, id).Focusable();
        return button.Clickable(() =>
        {
            if (Design.Compact)
                OpenConversationPopover(button, L(titleKey), id + "-sheet", _ => panel());
            else
                OpenTool(mode);
        });
    }

    private static Node ActivityShortcut(Node content, string label, string id) =>
        Row(content).Height(28).AlignItems(Align.Center).Padding(9, 0).CornerRadius(6)
            .Background(Design.Popover).Border(1, Design.Border).Elevation(RailElevation)
            .Hover(style => style.Background(Design.Hover)).Role(SemanticRole.Button).AccessibleName(label).TestId(id);
}
