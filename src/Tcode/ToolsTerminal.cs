using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private static FontFamily CodeFont => Design.Mono;
    private readonly Dictionary<ulong, TerminalScreen> terminalFrames = [];
    [State] private partial long TerminalTabsVersion { get; set; }
    [State] private partial long TerminalPanesVersion { get; set; }
    private string terminalLayout = "", terminalPanes = "";
    private ulong? viewedTerminal;

    private ulong? ActiveTerminal => ViewOnly && viewedTerminal is { } id && terminalFrames.ContainsKey(id)
        ? id : (ulong?)SessionStatus?["active_terminal_id"];

    private bool TerminalWritable => !ViewOnly && ToolAllowed("terminals") && SessionId.Length > 0 && SessionId == subscribedThread;

    private void UpdateTerminalSubscriptions(JsonNode? status)
    {
        if (ToolString(status, "session_id") != subscribedThread) return;
        bool allowed = ToolAllowed("terminals");
        var ids = ToolItems(allowed ? status?["terminals"] : null).Select(t => (ulong)t["id"]!).ToHashSet();
        bool hadShell = terminalFrames.Count != 0;
        foreach (var id in terminalFrames.Keys.Where(id => !ids.Contains(id)).ToArray())
        {
            Unsubscribe("terminal", new() { ["terminal_id"] = id });
            terminalFrames.Remove(id);
        }
        foreach (var id in ids)
            if (terminalFrames.TryAdd(id, new TerminalScreen())) Subscribe("terminal", new() { ["terminal_id"] = id });
        var layout = string.Concat(status?["terminals"], status?["terminal_splits"], status?["active_terminal_id"],
            status?["terminal_split_available"], status?["terminal_limit_reached"], status?["terminal_open"],
            status?["terminal_contexts"], allowed, ViewOnly);
        if (layout == terminalLayout) return;
        terminalLayout = layout;
        TerminalTabsVersion++;
        RefreshTerminalPanes();
        if (TerminalDockOpen && hadShell && ids.Count == 0 && !ToolBool(status, "terminal_open"))
        {
            string thread = subscribedThread;
            window.Post(() =>
            {
                if (!IsMounted || SessionId != thread || terminalFrames.Count != 0 || !TerminalDockOpen) return;
                TerminalDockOpen = false;
                if (SideDockOpen) SelectedTool = SideTool;
                else SetToolScreen("chat");
            });
        }
    }

    private JsonNode? TerminalSplit(ulong? id) => ToolItems(SessionStatus?["terminal_splits"])
        .FirstOrDefault(pair => (ulong?)pair["first"] == id || (ulong?)pair["second"] == id);

    private void RefreshTerminalPanes()
    {
        var active = ActiveTerminal;
        if (active is { } id && terminalFrames.TryGetValue(id, out var screen)) screen.Bell = false;
        var split = TerminalSplit(active);
        string layout = $"{ViewOnly}/{ToolAllowed("terminals")}/{split?.ToString() ?? active?.ToString()}";
        if (layout == terminalPanes) return;
        terminalPanes = layout;
        TerminalPanesVersion++;
    }

    private void UpdateTerminal(JsonNode item)
    {
        if (!ToolAllowed("terminals") || (ulong?)item["terminal_id"] is not { } id ||
            !terminalFrames.TryGetValue(id, out var screen)) return;
        if (item["frame"] is JsonNode frame)
        {
            screen.Set(frame);
            TerminalTabsVersion++;
        }
        else if (item["delta"] is JsonNode delta)
        {
            screen.Apply(delta);
            if (ToolBool(delta, "bell"))
            {
                screen.Bell = id != ActiveTerminal;
                TerminalPlatform.Bell();
            }
            if (delta["clipboard"] is { } clip && !ToolBool(clip, "selection") && TerminalWritable && IsLocalHost &&
                (string?)clip["text"] is string text) CopyTerminalText(text);
            if (ToolBool(delta, "bell") || delta["title"] != null || delta["exit"] != null || delta["working_directory"] != null)
                TerminalTabsVersion++;
        }
    }

    private void CopyTerminalText(string text)
    {
        if (conversationScope is not { IsDisposed: false } scope || window.Clipboard is not { } clipboard) return;
        _ = scope.Run(Copy);
        async Task Copy()
        {
            try { await clipboard.SetTextAsync(text); }
            catch (Exception error) { if (IsMounted) Error = error.Message; }
        }
    }

    private void TerminalCommand(string name, ulong id, string? direction = null)
    {
        if (!terminalFrames.ContainsKey(id)) return;
        if (ViewOnly && name == "activate_terminal")
        {
            viewedTerminal = id;
            TerminalTabsVersion++;
            RefreshTerminalPanes();
            return;
        }
        if (!TerminalWritable) return;
        var args = new JsonObject { ["session_id"] = SessionId, ["terminal_id"] = id };
        if (direction != null) args["direction"] = direction;
        Command(name, args);
    }

    private void ActivateTerminal(ulong id)
    {
        if (id != ActiveTerminal) TerminalCommand("activate_terminal", id);
    }

    private Node TerminalView() => Column(Dynamic(TerminalTabs), Dynamic(TerminalBody).Grow(),
        Dynamic(TerminalContexts)).AlignItems(Align.Stretch).Background(Design.Popover).Grow().TestId("tool-terminal");

    private Node TerminalTabs()
    {
        _ = TerminalTabsVersion;
        bool compact = Design.Compact;
        int height = compact ? 44 : 40;
        var bar = Row().AlignItems(Align.Center).Padding(compact ? 12 : 8, 0).Gap(4).Height(height);
        var tabs = Row().AlignItems(Align.Center).Gap(4).AccessibleName(L("terminal.tabs"));
        var active = ActiveTerminal;
        bool activeExited = false;
        foreach (var item in ToolItems(SessionStatus?["terminals"]))
        {
            ulong id = (ulong)item["id"]!;
            if (!terminalFrames.TryGetValue(id, out var screen)) continue;
            bool exited = ToolBool(item, "exited");
            if (id == active) activeExited = exited;
            string title = ToolString(item, "title");
            if (title.Length == 0) title = L("terminal.title");
            if (exited) title += " · " + (screen.ExitCode is int code
                ? L("terminal.exited_code").Replace("%{code}", code.ToString()) : L("terminal.exited"));
            var tab = Row().AlignItems(Align.Center).Gap(5).Height(height).Padding(8, 0);
            if (screen.Bell) tab.Add(Row().Width(7).Height(7).CornerRadius(4).Background(Design.Blue).TestId($"terminal-bell-{id}"));
            tab.Add(Text(title).MaxLines(1).MaxWidth(compact ? 108 : 180).FontSize(14).Color(id == active ? Design.Ink : Design.Muted));
            if (TerminalWritable) tab.Add(Design.IconButton("close", L("terminal.close_tab"),
                () => TerminalCommand("close_terminal", id), 12, compact ? 32 : 22).TestId($"terminal-close-{id}"));
            if (id == active) tab.Border(new Insets(0, 0, 0, 2), Design.Ink);
            void Select()
            {
                if (ViewOnly || screen.View is not { IsFocused: false } view || !view.Focus()) ActivateTerminal(id);
            }
            tabs.Add(tab.ContextMenu(TerminalTabMenu(id)).Clickable(Select)
                .ToolTip(screen.Directory.Length == 0 ? title : $"{title}\n{screen.Directory}").TestId($"terminal-tab-{id}"));
        }
        bar.Add(ScrollView(tabs, ScrollAxes.Horizontal).Height(height).Grow());
        bool canSplit = TerminalWritable && ToolBool(SessionStatus, "terminal_split_available");
        bool canRestart = TerminalWritable && activeExited;
        void Restart() { if (active is ulong id) TerminalCommand("restart_terminal", id); }
        if (!compact && activeExited) bar.Add(Button(L("terminal.restart"), Restart).Enabled(canRestart));
        if (active is ulong current && !compact)
            foreach (var (label, direction) in new[] { ("↔", "horizontal"), ("↕", "vertical") })
                bar.Add(Row(Text(label).FontSize(13)).AlignItems(Align.Center).Justify(Justify.Center).Width(28).Height(28)
                    .ToolTip(L("terminal.split_" + direction)).AccessibleName(L("terminal.split_" + direction))
                    .Clickable(() => TerminalCommand("split_terminal", current, direction)).Enabled(canSplit)
                    .TestId("terminal-split-" + direction));
        bar.Add(Design.IconButton("plus", L("terminal.new"), () => Command("new_terminal", ToolSession(SessionId)), 16, compact ? 44 : 26)
            .Enabled(() => TerminalWritable && !ToolBool(SessionStatus, "terminal_limit_reached")).TestId("terminal-new"));
        if (compact)
            bar.Add(Design.IconButton("ellipsis", L("mobile.more_actions"), () => { }, 18, 44).MenuFlyout(
                MenuFlyoutItem(L("terminal.split_horizontal"), () => { if (active is ulong id) TerminalCommand("split_terminal", id, "horizontal"); }, isEnabled: () => canSplit),
                MenuFlyoutItem(L("terminal.split_vertical"), () => { if (active is ulong id) TerminalCommand("split_terminal", id, "vertical"); }, isEnabled: () => canSplit),
                MenuFlyoutItem(L("terminal.restart"), Restart, isEnabled: () => canRestart),
                MenuFlyoutSeparator(), MenuFlyoutItem(L("terminal.close"), () => CloseTool(true))));
        else bar.Add(Design.IconButton("close", L("terminal.close"), () => CloseTool(true), 14, 26));
        if (HasCaption && mountedDock?.CoversChat == true) bar.Add(Design.Caption(height));
        return bar.Background(Design.Canvas).Border(new Insets(0, 0, 0, 1), Design.Border);
    }

    private Node TerminalBody()
    {
        _ = TerminalPanesVersion;
        var active = ActiveTerminal;
        if (active == null || !terminalFrames.ContainsKey(active.Value))
            return Row(Text(L(ToolBool(SessionStatus, "terminal_open") ? "terminal.starting" : "terminal.title")).Color(Design.Muted))
                .AlignItems(Align.Center).Justify(Justify.Center).Grow();
        Node Pane(ulong id) => new TerminalViewport(this, id, terminalFrames[id])
            .AlignSelf(Align.Stretch).Grow().TestId($"terminal-{id}");
        var split = TerminalSplit(active);
        if (split == null) return Pane(active.Value);
        var first = (ulong)split["first"]!;
        var second = (ulong)split["second"]!;
        if (!terminalFrames.ContainsKey(first) || !terminalFrames.ContainsKey(second)) return Pane(active.Value);
        return ToolString(split, "direction") == "horizontal"
            ? Row(Pane(first), Pane(second)).Gap(4).AlignItems(Align.Stretch).Grow()
            : Column(Pane(first), Pane(second)).Gap(4).AlignItems(Align.Stretch).Grow();
    }

    private Node? TerminalContexts()
    {
        _ = TerminalTabsVersion;
        var contexts = Wrap().Gap(4);
        foreach (var context in ToolItems(SessionStatus?["terminal_contexts"]))
            contexts.Add(Button($"{ToolString(context, "terminal_label")} · {context["line_start"]}–{context["line_end"]} ×",
                () => Command("remove_terminal_context", new() { ["session_id"] = SessionId, ["context_id"] = (ulong?)context["id"] }))
                .Enabled(() => TerminalWritable));
        return contexts.Children.IsEmpty ? null : contexts;
    }

    private MenuEntry[] TerminalTabMenu(ulong id)
    {
        bool Writable() => TerminalWritable;
        bool CanSplit() => Writable() && !ToolBool(SessionStatus, "terminal_limit_reached") && TerminalSplit(id) == null;
        return [
            MenuFlyoutItem(L("terminal.restart"), () => TerminalCommand("restart_terminal", id), isEnabled: Writable),
            MenuFlyoutItem(L("terminal.split_horizontal"), () => TerminalCommand("split_terminal", id, "horizontal"), isEnabled: CanSplit),
            MenuFlyoutItem(L("terminal.split_vertical"), () => TerminalCommand("split_terminal", id, "vertical"), isEnabled: CanSplit),
            MenuFlyoutSeparator(),
            MenuFlyoutItem(L("terminal.close_tab"), () => TerminalCommand("close_terminal", id), isEnabled: Writable),
        ];
    }
}
