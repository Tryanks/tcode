using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Input;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private static readonly FontFamily CodeFont = new("Lilex", "Cascadia Mono", "Menlo", "DejaVu Sans Mono", "monospace");
    private readonly Dictionary<ulong, TerminalScreen> terminalFrames = [];
    [State] public partial bool SelectingTerminalText { get; set; }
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
        Button(L("terminal.new"), () => Command("new_terminal", ToolSession(SessionId)))
            .Enabled(() => { _ = Revision; return !ViewOnly && ToolAllowed("terminals") && SessionId.Length > 0 && !ToolBool(SessionStatus, "terminal_limit_reached"); }),
        Dynamic(() =>
        {
            _ = TerminalTabsVersion;
            var tabs = Wrap().Gap(4);
            foreach (var item in ToolItems(SessionStatus?["terminals"]))
            {
                var id = item["id"]!.GetValue<ulong>();
                tabs.Add(Button(ToolString(item, "title"), () =>
                    Command("activate_terminal", new() { ["session_id"] = SessionId, ["terminal_id"] = id })));
            }
            return tabs;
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
            return contexts;
        })).AlignItems(Align.Stretch).Gap(4).Grow();

    private Node TerminalPane(ulong id)
    {
        var screen = terminalFrames[id];
        var output = TextArea(screen.Document).Wrap(false).ReadOnly(true).Font(CodeFont)
            .Header(L("terminal.content")).Grow();
        void Send(string keys) => WriteTerminal(id, keys);
        var input = TextField().Header(L("terminal.title")).Enabled(!ViewOnly);
        input.OnTextChanged(value =>
        {
            if (value.Length == 0)
                return;
            Send(value);
            input.Text = "";
        });
        input.OnKeyDown(e => TerminalKeys(e, screen, Send));
        var actions = Wrap(
            Button(L("terminal.key_ctrl_c"), () => Send("\u0003")),
            Button(L("terminal.key_escape"), () => Send("\u001b")),
            Button(L("terminal.key_tab"), () => Send("\t")),
            Button(L("terminal.clear"), () => Command("clear_terminal", new() { ["terminal_id"] = id })),
            Button(L("terminal.add_context"), () => CaptureTerminal(id, output, screen)),
            Button(L("terminal.split_horizontal"), () => SplitTerminal(id, "horizontal")),
            Button(L("terminal.split_vertical"), () => SplitTerminal(id, "vertical")),
            Button(L("terminal.restart"), () =>
            {
                Command("activate_terminal", new() { ["session_id"] = SessionId, ["terminal_id"] = id });
                Command("restart_terminal", ToolSession(SessionId));
            }),
            Button(L("terminal.close_tab"), () => Command("close_terminal", new() { ["session_id"] = SessionId, ["terminal_id"] = id }))).Gap(4).Enabled(!ViewOnly);
        return Column(
            Dynamic(() => Button(L(SelectingTerminalText ? "terminal.content" : "terminal.select_all"), () =>
            {
                SelectingTerminalText = !SelectingTerminalText;
                if (SelectingTerminalText)
                    output.SelectAll();
            })),
            Show(() => SelectingTerminalText, () => output,
                () => new TerminalViewport(this, id, screen, input).Grow()).Grow(),
            input, actions).AlignItems(Align.Stretch).Gap(4).Grow();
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
