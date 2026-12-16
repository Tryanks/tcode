using System.Text;
using System.Text.Json.Nodes;
using Terminal.Emulation;
using Emulator = Terminal.Emulation.Terminal;

namespace Tcode.Host;

internal sealed class TerminalFrame
{
    private readonly record struct Style(TerminalColor Foreground, TerminalColor Background, int Flags)
    {
        internal static int WireFlags(CellFlags f, bool reverse)
        {
            int flags = reverse != f.HasFlag(CellFlags.Inverse) ? 1 : 0;
            if (f.HasFlag(CellFlags.Bold)) flags |= 2;
            if (f.HasFlag(CellFlags.Italic)) flags |= 4;
            if (f.HasFlag(CellFlags.Faint)) flags |= 8;
            if (f.HasFlag(CellFlags.Invisible)) flags |= 16;
            if (f.HasFlag(CellFlags.Strikethrough)) flags |= 32;
            if (f.HasFlag(CellFlags.Underline)) flags |= 64;
            if (f.HasFlag(CellFlags.DoubleUnderline)) flags |= 128;
            if (f.HasFlag(CellFlags.CurlyUnderline)) flags |= 256;
            return flags;
        }

        private static JsonObject Color(TerminalColor value, string standard) => value.Kind switch
        {
            ColorKind.Rgb => Wire.Tag("rgb", new JsonObject { ["r"] = value.R, ["g"] = value.G, ["b"] = value.B }),
            ColorKind.Palette => Wire.Tag("indexed", value.Index),
            _ => Wire.Tag(standard)
        };

        public JsonObject ToJson()
        {
            var style = new JsonObject { ["fg"] = Color(Foreground, "foreground"), ["bg"] = Color(Background, "background") };
            if (Flags != 0) style["flags"] = Flags;
            return style;
        }
    }

    private sealed class Palette
    {
        private readonly Dictionary<Style, int> indexes = new() { [default] = 0 };
        public JsonArray Entries { get; } = [default(Style).ToJson()];

        public int Add(Style style)
        {
            if (indexes.TryGetValue(style, out var index)) return index;
            index = Entries.Count;
            if (index > ushort.MaxValue) return 0;
            indexes.Add(style, index);
            Entries.Add(style.ToJson());
            return index;
        }
    }

    private readonly record struct Glyph(char Char, string? Extended, string? Link, string? Width, Style Style)
    {
        public JsonObject ToJson(Palette palette)
        {
            var cell = new JsonObject();
            if (Extended is not null) cell["text"] = Extended;
            else if (Char is not ('\0' or ' ')) cell["text"] = Char.ToString();
            if (Width is not null) cell["width"] = Width;
            if (Link is not null) cell["link"] = new JsonObject { ["uri"] = Link };
            var index = palette.Add(Style);
            if (index != 0) cell["style"] = index;
            return cell;
        }
    }

    private sealed record Row(bool Wrapped, Glyph[] Cells)
    {
        public bool Same(Row other)
            => ReferenceEquals(this, other) || Wrapped == other.Wrapped && Cells.AsSpan().SequenceEqual(other.Cells);

        public static Row Read(Emulator screen, int row)
        {
            var source = screen.GetRow(row);
            var length = source.Length;
            var reverse = screen.Modes.ReverseVideo;
            if (!reverse)
                while (length > 0 && source.Cells[length - 1] is var last &&
                       last.IsBlank && last.Flags == 0 && last.Link == 0 && last.Background.IsDefault) length--;
            var cells = new Glyph[length];
            for (var i = 0; i < length; i++)
            {
                ref readonly var c = ref source.Cells[i];
                cells[i] = new(c.Char, c.Extended, c.Link == 0 ? null : screen.GetHyperlink(c.Link),
                    c.IsWideTrailing ? "spacer" : c.IsWideLeading ? "wide" : null,
                    new(c.Foreground, c.Background, Style.WireFlags(c.Flags, reverse)));
            }
            return new(source.Wrapped, cells);
        }

        public JsonObject ToJson(Palette palette)
        {
            var row = new JsonObject();
            if (Wrapped) row["wrapped"] = true;
            if (Cells.Length > 0)
            {
                var cells = new JsonArray();
                foreach (var cell in Cells) cells.Add(cell.ToJson(palette));
                row["cells"] = cells;
            }
            return row;
        }
    }

    private readonly int columns;
    private readonly long evicted;
    private readonly Row[] visible;
    private readonly Row[] history;
    private readonly int modes;
    private readonly int keyboard;
    private readonly int? otherKeys;
    private readonly JsonObject? cursor;
    public string Title { get; }
    public string? Directory { get; }
    public bool Exited { get; }
    public int? ExitCode { get; }
    private long Scrolled => evicted + history.Length;

    public TerminalFrame(Emulator screen, TerminalFrame? previous, string title, string? directory,
        bool exited, int? exitCode, int keyboard, int? otherKeys, int extraFlags, long? dropped = null)
    {
        Title = title;
        Directory = directory;
        Exited = exited;
        ExitCode = exitCode;
        columns = screen.Columns;
        this.keyboard = keyboard;
        this.otherKeys = otherKeys;
        if (dropped is null)
        {
            modes = ModeBits(screen) | extraFlags | keyboard << 18;
            var shape = screen.Modes.CursorStyle;
            cursor = new JsonObject
            {
                ["row"] = screen.CursorRow,
                ["col"] = Math.Clamp(screen.CursorColumn, 0, columns - 1),
                ["shape"] = !screen.Modes.CursorVisible ? "hidden" : shape switch
                {
                    CursorStyle.BlinkingBar or CursorStyle.SteadyBar => "beam",
                    CursorStyle.BlinkingUnderline or CursorStyle.SteadyUnderline => "underline",
                    _ => "block"
                },
                ["blinking"] = shape is CursorStyle.BlinkingBlock or CursorStyle.BlinkingUnderline or CursorStyle.BlinkingBar
            };
        }
        var count = screen.ScrollbackCount;
        history = new Row[dropped is null ? count : 0];
        evicted = Math.Max(0, screen.ScrollbackLinesPushed - history.Length) + (dropped ?? 0);
        for (var i = 0; i < history.Length; i++)
        {
            var old = previous is null ? -1 : i + evicted - previous.evicted;
            history[i] = previous is not null && previous.columns == columns &&
                         previous.visible.Length == screen.Rows && previous.Scrolled <= Scrolled &&
                         old >= 0 && old < previous.history.Length
                ? previous.history[old]
                : Row.Read(screen, i);
        }
        visible = new Row[screen.Rows];
        for (var i = 0; i < visible.Length; i++) visible[i] = Row.Read(screen, count + i);
        if (dropped is not null)
        {
            var actual = visible.Length;
            while (actual > 0 && visible[actual - 1].Cells.Length == 0) actual--;
            if (actual != visible.Length) visible = visible[..actual];
        }
    }

    public static TerminalFrame Command(string output, int width)
    {
        const int limit = 512 * 1024;
        var bytes = Encoding.UTF8.GetBytes(output);
        var start = Math.Max(0, bytes.Length - limit);
        while (start < bytes.Length && (bytes[start] & 0xC0) == 0x80) start++;
        var dropped = bytes.AsSpan(0, start).Count((byte)'\n');
        var normalized = new byte[(bytes.Length - start) * 2];
        var length = 0;
        for (var i = start; i < bytes.Length; i++)
        {
            if (bytes[i] == '\n' && (i == start || bytes[i - 1] != '\r')) normalized[length++] = (byte)'\r';
            normalized[length++] = bytes[i];
        }
        var screen = new Emulator(Math.Clamp(width, 1, 400), 32, 1);
        screen.Write(normalized.AsSpan(0, length));
        return new(screen, null, "", null, false, null, 0, null, 0, dropped);
    }

    private static int ModeBits(Emulator screen)
    {
        var m = screen.Modes;
        return (m.CursorVisible ? 1 : 0) | (m.ApplicationCursorKeys ? 2 : 0) |
               (m.ApplicationKeypad ? 4 : 0) | (m.Mouse == MouseTracking.Click ? 8 : 0) |
               (m.BracketedPaste ? 16 : 0) | (m.MouseEncoding == MouseEncoding.Sgr ? 32 : 0) |
               (m.Mouse == MouseTracking.AnyEvent ? 64 : 0) | (m.AutoWrap ? 128 : 0) |
               (m.NewLineMode ? 256 : 0) | (m.OriginMode ? 512 : 0) | (m.InsertMode ? 1024 : 0) |
               (m.FocusReporting ? 2048 : 0) | (screen.UsingAlternate ? 4096 : 0) |
               (m.Mouse == MouseTracking.ButtonEvent ? 8192 : 0) | (m.AlternateScroll ? 32768 : 0);
    }

    private JsonObject Header(Palette palette)
    {
        var mode = new JsonObject { ["mode"] = modes, ["keyboard"] = keyboard };
        if (otherKeys is int other) mode["modify_other_keys"] = other;
        var header = new JsonObject { ["cols"] = columns, ["rows"] = visible.Length, ["modes"] = mode,
            ["styles"] = palette.Entries, ["lines_evicted"] = evicted };
        if (cursor is not null) header["cursor"] = cursor.DeepClone();
        return header;
    }

    private static JsonArray Rows(ReadOnlySpan<Row> rows, Palette palette)
    {
        var wire = new JsonArray();
        foreach (var row in rows) wire.Add(row.ToJson(palette));
        return wire;
    }

    public JsonObject Full()
    {
        var palette = new Palette();
        var frame = Header(palette);
        frame["title"] = Title;
        frame["visible"] = Rows(visible, palette);
        if (history.Length != 0) frame["history"] = Rows(history, palette);
        if (Directory is not null) frame["working_directory"] = Directory;
        if (Exited) frame["exited"] = true;
        if (ExitCode is not null) frame["exit_code"] = ExitCode;
        return frame;
    }

    public JsonObject? Delta(TerminalFrame old, bool bell = false, TerminalClipboard? clipboard = null)
    {
        var palette = new Palette();
        var delta = Header(palette);
        var headerSize = delta.Count;
        var resized = old.columns != columns || old.visible.Length != visible.Length;
        var appended = Scrolled - old.Scrolled;
        var scrolled = resized ? 0 : (int)Math.Clamp(appended, 0, old.visible.Length);
        if (scrolled > 0) delta["scrolled"] = scrolled;
        var changed = new JsonArray();
        for (var i = 0; i < visible.Length; i++)
        {
            var held = i + scrolled;
            if (held < old.visible.Length && visible[i].Same(old.visible[held])) continue;
            changed.Add(new JsonObject { ["index"] = i, ["row"] = visible[i].ToJson(palette) });
        }
        if (changed.Count != 0) delta["rows_replaced"] = changed;
        if (old.history.Length > 0 || history.Length > 0)
        {
            if (resized || appended < 0 || appended > history.Length ||
                old.history.Length + appended < history.Length || old.evicted > evicted ||
                evicted - old.evicted > appended)
                delta["history"] = Wire.Tag("replaced", Rows(history, palette));
            else if (appended > 0)
                delta["history"] = Wire.Tag("appended", Rows(history.AsSpan(history.Length - (int)appended), palette));
        }
        if (Title != old.Title) delta["title"] = Title;
        if (Directory != old.Directory) delta["working_directory"] = Directory;
        if (Exited != old.Exited || ExitCode != old.ExitCode)
            delta["exit"] = new JsonObject { ["exited"] = Exited, ["code"] = ExitCode };
        if (bell) delta["bell"] = true;
        if (clipboard is not null)
            delta["clipboard"] = new JsonObject { ["text"] = clipboard.Text, ["selection"] = clipboard.Selection };
        if (!resized && delta.Count == headerSize && old.evicted == evicted &&
            old.modes == modes && old.keyboard == keyboard && old.otherKeys == otherKeys &&
            JsonNode.DeepEquals(old.cursor, cursor)) return null;
        return delta;
    }
}
