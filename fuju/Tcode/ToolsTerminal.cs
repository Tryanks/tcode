using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Input;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private static FontFamily CodeFont => Design.Mono;
    private readonly Dictionary<ulong, TerminalScreen> terminalFrames = [];
    [State] private partial ulong? SelectedTextTerminal { get; set; }
    [State] public partial long TerminalTabsVersion { get; set; }
    private string terminalLayout = "";

    private void UpdateTerminalSubscriptions(JsonNode? status)
    {
        if (!ToolAllowed("terminals") || ToolString(status, "session_id") != subscribedThread)
            return;
        var ids = ToolItems(status?["terminals"]).Select(t => t["id"]!.GetValue<ulong>()).ToHashSet();
        foreach (var id in terminalFrames.Keys.Where(id => !ids.Contains(id)).ToArray())
        {
            Unsubscribe("terminal", new() { ["terminal_id"] = id });
            terminalFrames.Remove(id);
        }
        foreach (var id in ids)
            if (terminalFrames.TryAdd(id, new TerminalScreen()))
                Subscribe("terminal", new() { ["terminal_id"] = id });
        var layout = string.Concat(status?["terminals"], status?["terminal_splits"], status?["active_terminal_id"],
            status?["terminal_split_available"], status?["terminal_limit_reached"], status?["terminal_contexts"]);
        if (layout == terminalLayout)
            return;
        terminalLayout = layout;
        TerminalTabsVersion++;
    }

    private void UpdateTerminal(JsonNode item)
    {
        var id = item["terminal_id"]?.GetValue<ulong>();
        if (id is null || !terminalFrames.TryGetValue(id.Value, out var screen))
            return;
        if (item["frame"] is JsonNode frame)
            screen.Set(frame);
        else if (item["delta"] is JsonNode delta)
            screen.Apply(delta);
    }

    private sealed partial class TerminalScreen
    {
        private readonly List<string> history = [];
        private readonly List<string> visible = [];
        public TextDocument Document { get; } = new("");
        public long Evicted { get; private set; }
        public uint Modes { get; private set; }

        private static string ReadLine(JsonNode row)
        {
            var text = new StringBuilder();
            foreach (var cell in ToolItems(row["cells"]))
            {
                if (ToolString(cell, "width") == "spacer")
                    continue;
                var value = ToolString(cell, "text");
                text.Append(value.Length == 0 ? " " : value);
            }
            return text.ToString().TrimEnd(' ');
        }

        public void Set(JsonNode frame)
        {
            SetGrid(frame);
            visible.Clear();
            history.Clear();
            visible.AddRange(ToolItems(frame["visible"]).Select(ReadLine));
            history.AddRange(ToolItems(frame["history"]).Select(ReadLine));
            Publish(frame);
        }

        public void Apply(JsonNode delta)
        {
            ApplyGrid(delta);
            var scroll = (int?)delta["scrolled"] ?? 0;
            visible.RemoveRange(0, Math.Min(visible.Count, scroll));
            var size = (int?)delta["rows"] ?? visible.Count;
            if (visible.Count > size)
                visible.RemoveRange(size, visible.Count - size);
            while (visible.Count < size)
                visible.Add("");
            foreach (var update in ToolItems(delta["rows_replaced"]))
                if ((int?)update["index"] is int index && (uint)index < visible.Count && update["row"] is JsonNode row)
                    visible[index] = ReadLine(row);
            if (delta["history"] is JsonNode changed)
            {
                if (ToolString(changed, "type") == "replaced")
                    history.Clear();
                history.AddRange(ToolItems(changed["content"]).Select(ReadLine));
                if (history.Count > 1000)
                    history.RemoveRange(0, history.Count - 1000);
            }
            Publish(delta);
        }

        private void Publish(JsonNode update)
        {
            Evicted = (long?)update["lines_evicted"] ?? 0;
            Modes = (uint?)update["modes"]?["mode"] ?? 0;
            var text = string.Join('\n', history.Concat(visible));
            if (text != Document.Text)
                Document.Text = text;
        }
    }

    private Node TerminalView() => Column(
        Dynamic(() =>
        {
            _ = TerminalTabsVersion;
            bool compact = Design.Compact;
            int barHeight = compact ? 44 : 40;
            var bar = Row().AlignItems(Align.Center).Padding(compact ? 16 : 8, 0).Gap(4).Height(barHeight);
            var active = (ulong?)SessionStatus?["active_terminal_id"];
            bool activeExited = false;
            foreach (var item in ToolItems(SessionStatus?["terminals"]))
            {
                ulong id = (ulong)item["id"]!;
                if (id == active) activeExited = ToolBool(item, "exited");
                string title = ToolString(item, "title");
                var tab = Row(Text(title).MaxLines(1).MaxWidth(160).FontSize(14).Color(Design.Ink))
                    .AlignItems(Align.Center).Gap(4).Height(barHeight);
                if (!ViewOnly) tab.Add(Design.IconButton("close", L("terminal.close_tab"), () =>
                    Command("close_terminal", new() { ["session_id"] = SessionId, ["terminal_id"] = id }), 12, 20));
                if (id == active) tab.Border(new Insets(0, 0, 0, 2), Design.Ink);
                bar.Add(Column(tab).AlignItems(Align.Stretch).Padding(10, 0).ContextMenu(TerminalTabMenu(id))
                    .Clickable(() => Command("activate_terminal", new() { ["session_id"] = SessionId, ["terminal_id"] = id })));
            }
            bar.Add(Spacer().Grow());
            bool canSplit = !ViewOnly && ToolAllowed("terminals") && ToolBool(SessionStatus, "terminal_split_available");
            bool canRestart = !ViewOnly && ToolAllowed("terminals") && activeExited;
            void RestartActive() => Command("restart_terminal", ToolSession(SessionId));
            if (!compact && activeExited)
                bar.Add(Button(L("terminal.restart"), RestartActive).Enabled(canRestart));
            if (active is ulong idToSplit && !compact)
                foreach (var (label, direction) in new[] { ("↔", "horizontal"), ("↕", "vertical") })
                    bar.Add(Row(Text(label).FontSize(13)).AlignItems(Align.Center).Justify(Justify.Center).Width(28).Height(28)
                        .ToolTip(L("terminal.split_" + direction)).AccessibleName(L("terminal.split_" + direction))
                        .Clickable(() => SplitTerminal(idToSplit, direction)).Enabled(canSplit));
            var add = compact
                ? Design.IconButton("plus", L("terminal.new"), () => Command("new_terminal", ToolSession(SessionId)), 18, 44)
                : Row(Text("+").Font(CodeFont).FontSize(13)).AlignItems(Align.Center).Justify(Justify.Center)
                    .Width(26).Height(26).Clickable(() => Command("new_terminal", ToolSession(SessionId)))
                    .AccessibleName(L("terminal.new")).ToolTip(L("terminal.new"));
            bar.Add(add.Enabled(() => !ViewOnly && ToolAllowed("terminals") && SessionId.Length > 0 && !ToolBool(SessionStatus, "terminal_limit_reached")));
            if (compact)
                bar.Add(Design.IconButton("ellipsis", L("mobile.more_actions"), () => { }, 18, 44).MenuFlyout(
                    MenuFlyoutItem(L("terminal.split_horizontal"), () => { if (active is ulong id) SplitTerminal(id, "horizontal"); }, isEnabled: () => active.HasValue && canSplit),
                    MenuFlyoutItem(L("terminal.split_vertical"), () => { if (active is ulong id) SplitTerminal(id, "vertical"); }, isEnabled: () => active.HasValue && canSplit),
                    MenuFlyoutItem(L("terminal.restart"), RestartActive, isEnabled: () => canRestart),
                    MenuFlyoutSeparator(),
                    MenuFlyoutItem(L("terminal.close"), () => CloseTool(true))));
            if (!compact) bar.Add(Design.IconButton("close", L("terminal.close"), () => CloseTool(true), 14, 26));
            return bar.Background(Design.Canvas).Border(new Insets(0, 0, 0, 1), Design.Border);
        }),
        Dynamic(() =>
        {
            _ = TerminalTabsVersion;
            var active = (ulong?)SessionStatus?["active_terminal_id"];
            if (active is null || !terminalFrames.ContainsKey(active.Value))
                return null;
            var split = ToolItems(SessionStatus?["terminal_splits"]).FirstOrDefault(pair =>
                (ulong?)pair["first"] == active || (ulong?)pair["second"] == active);
            if (split is null)
                return TerminalPane(active.Value);
            var first = (ulong)split["first"]!;
            var second = (ulong)split["second"]!;
            if (!terminalFrames.ContainsKey(first) || !terminalFrames.ContainsKey(second))
                return TerminalPane(active.Value);
            return ToolString(split, "direction") == "horizontal"
                ? Row(TerminalPane(first), TerminalPane(second)).Gap(4)
                : Column(TerminalPane(first), TerminalPane(second)).Gap(4);
        }).Grow(),
        Dynamic(() =>
        {
            _ = TerminalTabsVersion;
            var contexts = Wrap().Gap(4);
            foreach (var context in ToolItems(SessionStatus?["terminal_contexts"]))
                contexts.Add(Button($"{ToolString(context, "terminal_label")} · {context["line_start"]}–{context["line_end"]} ×",
                    () => Command("remove_terminal_context", new() { ["session_id"] = SessionId, ["context_id"] = (ulong?)context["id"] })));
            return contexts.Children.IsEmpty ? null : contexts;
        })).AlignItems(Align.Stretch).Background(Design.Popover).Grow().TestId("tool-terminal");

    private MenuEntry[] TerminalTabMenu(ulong id)
    {
        bool writable() => !ViewOnly && ToolAllowed("terminals");
        void Restart()
        {
            Command("activate_terminal", new() { ["session_id"] = SessionId, ["terminal_id"] = id });
            Command("restart_terminal", ToolSession(SessionId));
        }
        bool canSplit() => writable() && ToolBool(SessionStatus, "terminal_split_available");
        return [
            MenuFlyoutItem(L("terminal.restart"), Restart, isEnabled: writable),
            MenuFlyoutItem(L("terminal.split_horizontal"), () => SplitTerminal(id, "horizontal"), isEnabled: canSplit),
            MenuFlyoutItem(L("terminal.split_vertical"), () => SplitTerminal(id, "vertical"), isEnabled: canSplit),
            MenuFlyoutSeparator(),
            MenuFlyoutItem(L("terminal.close_tab"), () =>
                Command("close_terminal", new() { ["session_id"] = SessionId, ["terminal_id"] = id }), isEnabled: writable),
        ];
    }

    private MenuEntry[] TerminalContentMenu(ulong id)
    {
        bool writable() => !ViewOnly && ToolAllowed("terminals");
        return [
            MenuFlyoutItem(L(SelectedTextTerminal == id ? "terminal.content" : "terminal.select_all"), () =>
            {
                SelectedTextTerminal = SelectedTextTerminal == id ? null : id;
            }),
            MenuFlyoutItem(L("terminal.add_context"), () =>
            {
                if (SelectedTextTerminal == id && terminalSelection is { IsMounted: true } field && terminalFrames.TryGetValue(id, out var screen)) CaptureTerminal(id, field, screen);
            }, isEnabled: () => writable() && SelectedTextTerminal == id),
            MenuFlyoutItem(L("terminal.clear"), () => Command("clear_terminal", new() { ["terminal_id"] = id }), isEnabled: writable),
        ];
    }

    private TextEditorNode? terminalSelection;

    private Node TerminalPane(ulong id)
    {
        var screen = terminalFrames[id];
        var output = TextArea(screen.Document).Wrap(false).ReadOnly(true).Font(Design.TerminalFont)
            .Header(L("terminal.content")).Grow();
        void Send(string keys) => WriteTerminal(id, keys);
        var input = TextField().Enabled(!ViewOnly);
        input.OnTextChanged(value =>
        {
            if (value.Length == 0)
                return;
            Send(value);
            input.Text = "";
        });
        input.OnKeyDown(e => TerminalKeys(e, screen, Send));
        return Column(
            Show(() => SelectedTextTerminal == id, () =>
            {
                terminalSelection = output;
                AppWindow.Current.Post(() => { if (output.IsMounted) { output.Focus(); output.SelectAll(); } });
                return output;
            }, () => new TerminalViewport(this, id, screen, input).AlignSelf(Align.Stretch).Grow()).Grow(),
            Stack(input.AccessibleName(L("terminal.title")).Width(1).Height(1).Opacity(0)).Height(0),
            Show(() => Design.Compact, () => Row(
                Design.IconButton("ban", L("terminal.key_ctrl_c"), () => Send("\u0003")),
                SubtleButton("Esc", () => Send("\u001b")), SubtleButton("Tab", () => Send("\t")),
                Design.IconButton("arrow-left", L("terminal.key_left"), () => Send("\u001b[D")),
                Design.IconButton("arrow-up", L("terminal.key_up"), () => Send("\u001b[A")),
                Design.IconButton("arrow-down", L("terminal.key_down"), () => Send("\u001b[B")),
                Design.IconButton("arrow-right", L("terminal.key_right"), () => Send("\u001b[C"))).Gap(4)))
            .ContextMenu(TerminalContentMenu(id)).Padding(8).AlignItems(Align.Stretch).Background(Design.Popover).Grow();
    }

    private void SplitTerminal(ulong id, string direction)
    {
        Command("activate_terminal", new() { ["session_id"] = SessionId, ["terminal_id"] = id });
        Command("split_terminal", new() { ["session_id"] = SessionId, ["direction"] = direction });
    }

    private void CaptureTerminal(ulong id, TextEditorNode output, TerminalScreen screen)
    {
        var (anchor, caret) = output.Selection;
        int start = Math.Min(anchor, caret), end = Math.Max(anchor, caret);
        var text = screen.Document.Text;
        if (start >= end || end > text.Length)
            return;
        long first = screen.Evicted + text.AsSpan(0, start).Count('\n') + 1;
        Command("capture_terminal_selection", new()
        {
            ["session_id"] = SessionId, ["terminal_id"] = id,
            ["selection"] = new JsonObject
            {
                ["line_start"] = first, ["line_end"] = first + text.AsSpan(start, end - start).TrimEnd('\n').Count('\n'),
                ["text"] = text[start..end],
            },
        });
    }

    private static void TerminalKeys(KeyEventArgs e, TerminalScreen screen, Action<string> send)
    {
        var mods = e.Modifiers;
        bool ctrl = mods.HasFlag(KeyModifiers.Control);
        if (e.Key.IsCharacter && ctrl && !mods.HasFlag(KeyModifiers.Meta))
        {
            int c = e.Key.CodePoint;
            if (c is >= 'a' and <= 'z')
                c -= 32;
            if (c is >= '@' and <= '_' || c == ' ')
            {
                send(((char)(c & 31)).ToString());
                e.Handled = true;
            }
            return;
        }
        string prefix = (screen.Modes & 2) != 0 ? "\u001bO" : "\u001b[";
        string? keys = e.Key.Named switch
        {
            NamedKey.Enter => "\r", NamedKey.Escape => "\u001b", NamedKey.Tab => "\t",
            NamedKey.Backspace => "\u007f", NamedKey.Delete => "\u001b[3~", NamedKey.Insert => "\u001b[2~",
            NamedKey.Home => prefix + "H", NamedKey.End => prefix + "F", NamedKey.PageUp => "\u001b[5~", NamedKey.PageDown => "\u001b[6~",
            NamedKey.ArrowUp => prefix + "A", NamedKey.ArrowDown => prefix + "B", NamedKey.ArrowLeft => prefix + "D", NamedKey.ArrowRight => prefix + "C",
            NamedKey.F1 => "\u001bOP", NamedKey.F2 => "\u001bOQ", NamedKey.F3 => "\u001bOR", NamedKey.F4 => "\u001bOS",
            NamedKey.F5 => "\u001b[15~", NamedKey.F6 => "\u001b[17~", NamedKey.F7 => "\u001b[18~", NamedKey.F8 => "\u001b[19~",
            NamedKey.F9 => "\u001b[20~", NamedKey.F10 => "\u001b[21~", NamedKey.F11 => "\u001b[23~", NamedKey.F12 => "\u001b[24~",
            _ => null,
        };
        if (keys is null)
            return;
        send(keys);
        e.Handled = true;
    }

    private void WriteTerminal(ulong id, string value)
    {
        if (!ViewOnly)
            Command("terminal_input", new() { ["terminal_id"] = id, ["bytes"] = Convert.ToBase64String(Encoding.UTF8.GetBytes(value)) });
    }
}
