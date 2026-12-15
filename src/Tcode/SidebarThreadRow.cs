using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private const int CompactThreadHeight = 84;

    private string ThreadAge(long timestamp)
    {
        var seconds = Math.Max(0, DateTimeOffset.UtcNow.ToUnixTimeSeconds() - timestamp);
        if (seconds < 60) return L("time.just_now");
        var (unit, count) = seconds switch
        {
            < 3600 => ("minutes", seconds / 60),
            < 86400 => ("hours", seconds / 3600),
            _ => ("days", seconds / 86400)
        };
        return L("time." + unit + "_ago").Replace("%{count}", count.ToString());
    }

    private readonly Dictionary<string, (bool Approval, string Name)> waitingAgents = new(StringComparer.Ordinal);
    private int waitingRevision = -1;

    private (bool Approval, string Name)? WaitingAgent(string id)
    {
        if (waitingRevision != IndexRevision)
        {
            waitingRevision = IndexRevision;
            waitingAgents.Clear();
            foreach (var (child, meta) in Common.Sessions)
            {
                if (meta["native_subagent"] != null || (string?)meta["parent_session_id"] is not { } parent) continue;
                var activity = Common.Activity?[child];
                bool approval = Flag(activity, "waiting_for_approval");
                if (!approval && !Flag(activity, "waiting_for_input")) continue;
                parent = ThreadLead(parent);
                if (waitingAgents.TryGetValue(parent, out var previous) && (previous.Approval || !approval)) continue;
                waitingAgents[parent] = (approval, Field(meta, "title"));
            }
        }
        return waitingAgents.TryGetValue(id, out var agent) ? agent : null;
    }

    private (string? Verb, string? Name, ColorToken Color) ThreadStatus(string id, JsonNode meta, JsonNode? status)
    {
        if (meta["draft_text"] != null) return ("draft", null, Design.Muted);
        var asking = Elements(status?["asking"]);
        var request = asking.FirstOrDefault(a => Field(a, "kind") == "approval") ??
            asking.FirstOrDefault(a => Field(a, "kind") == "question");
        if (request != null) return (Field(request, "kind") == "approval" ? "waiting_approval" : "waiting_input",
            Field(request, "agent_type") is { Length: > 0 } name ? name : null, Design.Warning);
        if (Flag(status, "waiting_for_approval")) return ("waiting_approval", null, Design.Warning);
        if (Flag(status, "waiting_for_input")) return ("waiting_input", null, Design.Warning);
        if (WaitingAgent(id) is { } child) return (child.Approval ? "waiting_approval" : "waiting_input", child.Name, Design.Warning);
        if (Flag(status, "failed")) return ("failed", null, Design.Negative);
        if (Flag(status, "turn_running") || Flag(status, "working")) return ("working", null, Design.Info);
        if ((int?)status?["background"]?["tasks"] > 0 || (int?)status?["background"]?["agents"] > 0)
            return ("background", null, Design.Muted);
        return status?["wakes"] is JsonObject { Count: > 0 } ? ("waiting", null, Design.Muted) : (null, null, Design.Muted);
    }

    private string ThreadActivityText(JsonNode? status, string? label, bool unread)
    {
        var parts = new List<string>();
        if (unread) parts.Add(L("sidebar.unread"));
        if (label != null) parts.Add(label);
        void Count(JsonNode? value, string key)
        {
            if ((int?)value is > 0 and var count)
                parts.Add(L("sidebar." + key + (count == 1 ? "_one" : "")).Replace("%{count}", count.ToString()));
        }
        Count(status?["background"]?["tasks"], "keeps_background");
        Count(status?["background"]?["agents"], "keeps_agents");
        var wakes = status?["wakes"];
        Count(wakes?["notify"], "keeps_notify");
        if ((long?)wakes?["scheduled_at"] is { } at && HereSeconds(at) is >= 0 and <= 253402300799 and var local)
            parts.Add(L("sidebar.keeps_scheduled").Replace("%{time}", DateTimeOffset.FromUnixTimeSeconds(local).ToLocalTime().ToString("g")));
        foreach (var watch in Elements(wakes?["pull_requests"]))
            if (watch["number"] is { } number) parts.Add(L("background.keeps_watch").Replace("%{number}", number.ToString()));
        return string.Join(" · ", parts);
    }

    private bool IsActiveThread(string id) => HostIsVisible && ActivePane.Thread.SessionId == id;

    private Node ThreadSurface(string id, string title, JsonNode meta, string? host, TextEditorNode? editor = null, Action<string>? describe = null)
    {
        _ = Revision;
        bool compact = Design.Compact;
        bool singleLine = GroupedSidebar && !compact && host == null;
        bool selected = IsActiveThread(id);
        bool settled = IsRowSettled(meta);
        bool pinned = !settled && meta["pinned_at"] != null;
        var status = BrowserActivity(meta);
        bool unread = ViewOnly || (string?)Scope?["type"] == "space"
            ? !settled && meta["draft_text"] == null && (long?)meta["updated_at"] > LastRead(id)
            : (bool?)status?["unread"] == true;
        var (verb, agent, color) = ThreadStatus(id, meta, status);
        string? action = verb == null ? null : L("sidebar." + verb);
        string? label = string.IsNullOrWhiteSpace(agent) ? action : $"{action} · {agent}";
        describe?.Invoke(ThreadActivityText(status, label, unread));

        Node Lamp() => Spacer().Width(6).Height(6).CornerRadius(3)
            .Background(verb is "waiting_approval" or "waiting_input" ? Design.WarningFill : verb == null ? Design.Info : color);
        var titleText = Text(title).FontSize(compact ? 15 : singleLine ? 14 : 13).FontWeight(unread ? 600 : 500)
            .MaxLines(1).MinWidth(0).Foreground(settled ? Design.Muted : Design.SidebarInk);
        var time = Text(ThreadAge((long?)meta["updated_at"] ?? 0)).FontSize(compact || singleLine ? 12 : 11)
            .MaxLines(1).Foreground(Design.Muted);
        var row = Column().CornerRadius(compact ? 0 : singleLine ? 9 : 12).AlignItems(Align.Stretch)
            .Hover(s => s.Background(Design.Hover));
        if (selected) row.Background(Design.Active);
        if (singleLine)
        {
            if (editor != null)
            {
                row.Add(editor);
                return row.Height(32).Padding(30, 0, 10, 0);
            }
            var line = Row().AlignItems(Align.Center).Gap(5).Grow();
            if (unread || verb != null) line.Add(Lamp());
            if (pinned) line.Add(Design.Icon("pin", 12).Foreground(Design.Muted).TestId("thread-pin-" + id));
            if (meta["worktree"] != null) line.Add(Design.Icon("git-branch", 12).Foreground(Design.Muted));
            line.Add(SidebarChrome.ThreadLabel(title, settled ? Design.Muted : Design.SidebarInk,
                label, color, unread));
            if (verb == null || verb == "draft") line.Add(time);
            row.Add(line);
            return row.Height(32).Padding(30, 0, 10, 0);
        }

        string? projectId = (string?)meta["project_id"];
        var project = projectId == null ? null : replica.Projects.GetValueOrDefault(projectId);
        string name = (bool?)project?["quick_chat"] == true || project == null ? L("sidebar.quick_chats") : (string?)project["name"] ?? projectId!;
        var top = Row().AlignItems(Align.Center).Gap(4).Height(compact ? 22 : 20);
        if (compact && GroupedSidebar && host == null) top.Add(Spacer().Grow());
        else
        {
            top.Add(ProjectArtwork(project, compact ? 18 : 16));
            top.Add(Text(host == null ? name : name + " · " + host).FontSize(compact ? 12 : 11).MaxLines(1).MinWidth(0).Grow()
                .Foreground(Design.Muted));
        }
        if (pinned) top.Add(Design.Icon("pin", 12).Foreground(Design.Muted).TestId("thread-pin-" + id));
        if (meta["worktree"] != null) top.Add(Design.Icon("git-branch", 12).Foreground(Design.Muted));
        top.Add(time);
        var details = Row().AlignItems(Align.Center).Gap(4).MinWidth(0);
        if (verb != null || unread) details.Add(Lamp());
        if (action != null) details.Add(Text(action).FontSize(compact ? 12 : 11).MaxLines(1).Foreground(color));
        if (!string.IsNullOrWhiteSpace(agent)) details.Add(Text(agent).FontSize(compact ? 12 : 11)
            .MaxLines(1).MinWidth(0).Grow().Foreground(Design.Muted));
        var provider = ((string?)meta["provider"] ?? "").ToLowerInvariant();
        var (icon, providerName) = provider switch
        {
            "codex" => ("openai", "Codex"),
            "claude" or "claude_code" => ("claude", "Claude Code"),
            "cursor" => ("cursor", "Cursor"),
            "opencode" or "open_code" => ("opencode", "OpenCode"),
            "grok" => ("grok", "Grok"),
            "pi" => ("pi", "Pi"),
            "antigravity" => ("antigravity", "Antigravity"),
            _ => ("square-terminal", provider)
        };
        var harness = Design.Icon(icon, compact ? 14 : 12).Foreground(Design.Muted);
        if (compact)
        {
            uint providerColor = BuiltinHarnessColor(provider);
            if (providerColor != 0) harness.Foreground(Color.Hex(providerColor));
        }
        details.Add(harness);
        details.Add(Text((string?)meta["model"] ?? providerName).FontSize(compact ? 12 : 11)
            .MaxLines(1).MinWidth(0).Grow().Foreground(Design.Muted));
        row.Add(top);
        row.Add(editor is null ? titleText : editor);
        row.Add(details);
        row.Height(compact ? CompactThreadHeight : 74).Padding(compact ? 20 : 10, 4, compact ? 20 : 10, 4)
            .Gap(compact ? 4 : 3).Justify(Justify.Center);
        if (!compact) return row;
        return Stack(row.AlignSelf(Align.Stretch, Align.Stretch),
            Column(Spacer().Height(1).Background(Design.Border).Opacity(.45f)).Padding(20, 0).AlignItems(Align.Stretch).AlignSelf(Align.Stretch, Align.End))
            .Height(CompactThreadHeight);
    }
}
