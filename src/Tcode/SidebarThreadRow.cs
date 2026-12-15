using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private const int CompactThreadHeight = 84;
    private static readonly ColorToken WaitingDot = ColorToken.Define(Color.Hex(0xFF9500), Color.Hex(0xFF9F0A));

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

    private Node ThreadSurface(string id, string title, JsonNode meta, string? host, TextEditorNode? editor = null)
    {
        _ = Revision;
        bool compact = Design.Compact;
        bool singleLine = GroupedSidebar && !compact && host == null;
        bool selected = HostIsVisible && ActivePane.Thread.SessionId == id;
        bool settled = IsRowSettled(meta);
        bool pinned = !settled && meta["pinned_at"] != null;
        var status = replica.Activity?[id];
        bool unread = ViewOnly || (string?)Scope?["type"] == "space"
            ? !settled && meta["draft_text"] == null && (long?)meta["updated_at"] > LastRead(id)
            : (bool?)status?["unread"] == true;
        (string? verb, ColorToken color) =
            (bool?)status?["waiting_for_approval"] == true ? ("waiting_approval", WaitingDot) :
            (bool?)status?["waiting_for_input"] == true ? ("waiting_input", WaitingDot) :
            (bool?)status?["failed"] == true ? ("failed", Design.Negative) :
            (bool?)status?["working"] == true ? ("working", Design.Blue) :
            meta["draft_text"] != null ? ("draft", Design.Muted) : (null, Design.Muted);

        Node Lamp() => Spacer().Width(6).Height(6).CornerRadius(3).Background(unread || verb == null ? Design.Blue : color);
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
                verb == null ? null : L("sidebar." + verb), color));
            if ((bool?)status?["working"] != true) line.Add(time);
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
        if (verb != null) details.Add(Text(L("sidebar." + verb)).FontSize(compact ? 12 : 11).Foreground(color));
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
