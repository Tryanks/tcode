using System.Text.Json.Nodes;
using Fuju;

namespace Tcode;

public sealed partial class Workspace
{
    internal sealed partial class TerminalScreen
    {
        private readonly record struct Ink(Color? Foreground, Color? Background, int Flags);
        private readonly record struct Glyph(string? Text, string? Link, int Width, int Style);
        private sealed record Line(Glyph[] Cells, Ink[] Styles, bool Wrapped)
        {
            public static readonly Line Empty = new([], [], false);
            public Glyph At(int column) => (uint)column < Cells.Length ? Cells[column] : new(null, null, 1, 0);
        }

        private static readonly uint[] Ansi =
        [
            0x1f2329, 0xe45649, 0x50a14f, 0xc18401, 0x4078f2, 0xa626a4, 0x0184bc, 0xabb2bf,
            0x5c6370, 0xff616e, 0x7bc275, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xffffff
        ];

        private readonly List<Line> history = [];
        private readonly List<Line> visible = [];
        public Node? View { get; set; }
        public int Rows => visible.Count;
        public long Generation { get; private set; }
        public int Columns { get; private set; }
        public int Offset { get; private set; }
        public int History => history.Count;
        public long Evicted { get; private set; }
        public TerminalInput Input { get; private set; }
        public string CursorShape { get; private set; } = "hidden";
        public int CursorRow { get; private set; }
        public int CursorColumn { get; private set; }
        public bool Blinks { get; private set; }
        public bool Exited { get; private set; }
        public int? ExitCode { get; private set; }
        public bool Bell { get; set; }
        public string Title { get; private set; } = "";
        public string Directory { get; private set; } = "";

        private static Color? CellColor(JsonNode? spec)
        {
            var rgb = spec?["content"];
            switch (ToolString(spec, "type"))
            {
                case "rgb":
                    return Color.Rgb((byte)rgb!["r"]!, (byte)rgb["g"]!, (byte)rgb["b"]!);
                case "indexed":
                    int index = (int)rgb!;
                    if ((uint)index >= 256) return null;
                    if (index < 16) return Color.Hex(Ansi[index]);
                    if (index < 232)
                    {
                        int cube = index - 16;
                        static byte Level(int n) => n == 0 ? (byte)0 : (byte)(55 + 40 * n);
                        return Color.Rgb(Level(cube / 36), Level(cube % 36 / 6), Level(cube % 6));
                    }
                    byte grey = (byte)(8 + 10 * (index - 232));
                    return Color.Rgb(grey, grey, grey);
                default: return null;
            }
        }

        private static Line ReadLine(JsonNode? row, Ink[] styles)
        {
            if (row == null) return Line.Empty;
            var cells = row["cells"] as JsonArray;
            var glyphs = new Glyph[cells?.Count ?? 0];
            for (int i = 0; i < glyphs.Length; i++)
            {
                var cell = cells![i];
                glyphs[i] = new((string?)cell?["text"], (string?)cell?["link"]?["uri"],
                    ToolString(cell, "width") switch { "spacer" => 0, "wide" => 2, _ => 1 },
                    (int?)cell?["style"] ?? 0);
            }
            return new(glyphs, styles, ToolBool(row, "wrapped"));
        }

        private Ink[] Header(JsonNode data)
        {
            Evicted = (long?)data["lines_evicted"] ?? 0;
            Columns = Math.Clamp((int?)data["cols"] ?? 0, 0, 1000);
            var mode = data["modes"];
            Input = new((int?)mode?["mode"] ?? 0, (int?)mode?["keyboard"] ?? 0, (int?)mode?["modify_other_keys"]);
            var cursor = data["cursor"];
            CursorShape = cursor == null ? "hidden" : ToolString(cursor, "shape");
            CursorRow = (int?)cursor?["row"] ?? -1;
            CursorColumn = (int?)cursor?["col"] ?? -1;
            Blinks = ToolBool(cursor, "blinking");
            return ToolItems(data["styles"]).Select(s => new Ink(CellColor(s["fg"]), CellColor(s["bg"]),
                (int?)s["flags"] ?? 0)).ToArray();
        }

        public void Set(JsonNode frame)
        {
            Generation++;
            var styles = Header(frame);
            visible.Clear();
            history.Clear();
            visible.AddRange(ToolItems(frame["visible"]).Select(row => ReadLine(row, styles)));
            history.AddRange(ToolItems(frame["history"]).Select(row => ReadLine(row, styles)));
            Title = ToolString(frame, "title");
            Directory = ToolString(frame, "working_directory");
            Exited = ToolBool(frame, "exited");
            ExitCode = (int?)frame["exit_code"];
            Bell = false;
            ResetView();
        }

        public void Apply(JsonNode delta)
        {
            int oldColumns = Columns, oldRows = Rows;
            long oldStart = Evicted;
            var styles = Header(delta);
            int scroll = Math.Clamp((int?)delta["scrolled"] ?? 0, 0, Rows);
            visible.RemoveRange(0, scroll);
            int size = Math.Clamp((int?)delta["rows"] ?? oldRows, 0, 1000);
            if (Rows > size) visible.RemoveRange(size, Rows - size);
            while (Rows < size) visible.Add(Line.Empty);
            foreach (var update in ToolItems(delta["rows_replaced"]))
                if ((int?)update["index"] is int index && (uint)index < Rows) visible[index] = ReadLine(update["row"], styles);
            if (delta["history"] is JsonNode changed)
            {
                var appended = ToolItems(changed["content"]).Select(row => ReadLine(row, styles)).ToArray();
                if (ToolString(changed, "type") == "replaced") history.Clear();
                else
                {
                    int dropped = (int)Math.Clamp(Evicted - oldStart, 0, history.Count);
                    if (dropped > 0) history.RemoveRange(0, dropped);
                    if (Offset > 0) Offset += appended.Length;
                }
                history.AddRange(appended);
                if (history.Count > 1000) history.RemoveRange(0, history.Count - 1000);
                Offset = Math.Min(Offset, history.Count);
            }
            if (delta["title"] != null) Title = ToolString(delta, "title");
            if (delta.AsObject().ContainsKey("working_directory")) Directory = ToolString(delta, "working_directory");
            if (delta["exit"] is { } exit)
            {
                Exited = ToolBool(exit, "exited");
                ExitCode = (int?)exit["code"];
            }
            if (oldColumns != Columns || oldRows != Rows) ResetView();
            else if (selection is { } marked && Math.Max(marked.Start.Line, marked.End.Line) < Evicted) ClearSelection();
        }

        private long Top => Evicted + history.Count - Offset;
        private long Last => Evicted + history.Count + Rows - 1;
        private Line At(long absolute)
        {
            if (absolute < Evicted || absolute > Last) return Line.Empty;
            var index = (int)(absolute - Evicted);
            return index < history.Count ? history[index] : visible[index - history.Count];
        }

        public void ResetView()
        {
            Offset = 0;
            ClearSelection();
        }

        public void Scroll(int lines) => Offset = (int)Math.Clamp((long)Offset + lines, 0, history.Count);
    }
}
