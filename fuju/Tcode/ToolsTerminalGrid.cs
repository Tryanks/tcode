using System.Text.Json.Nodes;
using Fuju;
using Fuju.Graphics;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed partial class TerminalScreen
    {
        private readonly List<(JsonNode Row, JsonNode? Styles)?> grid = [];
        private JsonNode? cursor;
        private static readonly uint[] Ansi = [
            0x1f2329, 0xe45649, 0x50a14f, 0xc18401, 0x4078f2, 0xa626a4, 0x0184bc, 0xabb2bf,
            0x5c6370, 0xff616e, 0x7bc275, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xffffff,
        ];

        private void SetGrid(JsonNode frame)
        {
            grid.Clear();
            foreach (var row in ToolItems(frame["visible"]))
                grid.Add((row, frame["styles"]));
            cursor = frame["cursor"];
        }

        private void ApplyGrid(JsonNode delta)
        {
            var scroll = (int?)delta["scrolled"] ?? 0;
            grid.RemoveRange(0, Math.Min(grid.Count, scroll));
            int size = (int?)delta["rows"] ?? grid.Count;
            if (grid.Count > size)
                grid.RemoveRange(size, grid.Count - size);
            while (grid.Count < size)
                grid.Add(null);
            foreach (var update in ToolItems(delta["rows_replaced"]))
                if ((int?)update["index"] is int i && (uint)i < grid.Count && update["row"] is JsonNode row)
                    grid[i] = (row, delta["styles"]);
            cursor = delta["cursor"];
        }

        private static Color CellColor(JsonNode? spec, Color foreground, Color background)
        {
            var rgb = spec?["content"];
            switch (ToolString(spec, "type"))
            {
                case "background": return background;
                case "rgb": return Color.Rgb((byte)rgb!["r"]!, (byte)rgb["g"]!, (byte)rgb["b"]!);
                case "indexed":
                    int index = (int)rgb!;
                    if (index < 16) return Color.Hex(Ansi[index]);
                    if (index < 232)
                    {
                        int cube = index - 16;
                        static byte Level(int n) => n == 0 ? (byte)0 : (byte)(55 + 40 * n);
                        return Color.Rgb(Level(cube / 36), Level(cube % 36 / 6), Level(cube % 6));
                    }
                    byte grey = (byte)(8 + 10 * (index - 232));
                    return Color.Rgb(grey, grey, grey);
                default: return foreground;
            }
        }

        public void Paint(CanvasContext ctx, Size cellSize)
        {
            Color fg = ctx.Foreground, bg = ctx.Resolve(Design.Popover);
            ctx.FillRect(new Rect(0, 0, ctx.Size.Width, ctx.Size.Height), bg);
            int cursorRow = (int?)cursor?["row"] ?? -1, cursorCol = (int?)cursor?["col"] ?? -1;
            string shape = ToolString(cursor, "shape");
            for (int y = 0; y < grid.Count && y * cellSize.Height < ctx.Size.Height; y++)
            {
                if (grid[y] is not { } row || row.Row["cells"] is not JsonArray cells)
                    continue;
                for (int x = 0; x < cells.Count && x * cellSize.Width < ctx.Size.Width; x++)
                {
                    var cell = cells[x];
                    if (cell is null || ToolString(cell, "width") == "spacer")
                        continue;
                    int styleIndex = (int?)cell["style"] ?? 0;
                    var style = row.Styles is JsonArray styles && (uint)styleIndex < styles.Count ? styles[styleIndex] : null;
                    int flags = (int?)style?["flags"] ?? 0;
                    var ink = CellColor(style?["fg"], fg, bg);
                    var paper = style?["bg"] is JsonNode cbg ? CellColor(cbg, fg, bg) : bg;
                    bool block = cursorRow == y && cursorCol == x && ((Modes & 1) != 0) && shape is "" or "block";
                    if ((flags & 1) != 0) (ink, paper) = (paper, ink);
                    var cursorInk = ink.WithAlpha(.72f);
                    var rect = new Rect(x * cellSize.Width, y * cellSize.Height, ToolString(cell, "width") == "wide" ? 2 * cellSize.Width : cellSize.Width, cellSize.Height);
                    if (paper != bg)
                        ctx.FillRect(rect, paper);
                    if (block)
                    {
                        ctx.FillRect(rect, cursorInk);
                        ink = paper;
                    }
                    string text = ToolString(cell, "text");
                    if ((flags & 16) == 0 && text.Length > 0)
                        ctx.DrawText(text, new Point(rect.X, rect.Y), (flags & 8) != 0 ? ink.WithAlpha(.65f) : ink,
                            fontSize: 13, weight: (flags & 2) != 0 ? 700 : 400);
                    if ((flags & 32) != 0)
                        ctx.FillRect(new Rect(rect.X, rect.Y + MathF.Round(cellSize.Height * .55f), rect.Width, 1), ink);
                    if ((flags & 0x7c0) != 0)
                        ctx.FillRect(new Rect(rect.X, rect.Y + cellSize.Height - 2, rect.Width, 1), ink);
                }
            }
            if ((Modes & 1) == 0 || cursorRow < 0 || cursorCol < 0 || shape == "hidden")
                return;
            var cursorRect = new Rect(cursorCol * cellSize.Width, cursorRow * cellSize.Height, cellSize.Width, cellSize.Height);
            if (shape == "beam")
                ctx.FillRect(new Rect(cursorRect.X, cursorRect.Y, 2, cellSize.Height), fg.WithAlpha(.72f));
            else if (shape == "underline")
                ctx.FillRect(new Rect(cursorRect.X, cursorRect.Y + cellSize.Height - 2, cellSize.Width, 2), fg.WithAlpha(.72f));
            else if (cursorRow >= grid.Count || grid[cursorRow]?.Row["cells"] is not JsonArray cells || cursorCol >= cells.Count)
                ctx.FillRect(cursorRect, fg.WithAlpha(.72f));
        }
    }

    private sealed class TerminalViewport(Workspace owner, ulong id, TerminalScreen screen, TextEditorNode input) : Component
    {
        private (int Cols, int Rows, int Width, int Height) sent;
        protected override Node Build() =>
            Canvas(Paint)
                .Font(Design.TerminalFont).AccessibleName(owner.L("terminal.content"))
                .Clickable(() => input.Focus()).Grow();

        private void Paint(CanvasContext context)
        {
            _ = owner.ToolRevision;
            // Measure with the same window, face, and shaper that draw the terminal glyphs.
            const string sample = "MMMMMMMMMM";
            Size text = context.MeasureText(sample, fontSize: 13, weight: 400);
            var cell = new Size(Math.Max(1, text.Width / sample.Length), Math.Max(15, MathF.Ceiling(text.Height)));
            screen.Paint(context, cell);
            Size size = context.Size;
            if (size.Width < cell.Width || size.Height < cell.Height || WindowHost is not { } host) return;
            var dims = (Cols: Math.Clamp((int)(size.Width / cell.Width), 1, 1000),
                Rows: Math.Clamp((int)(size.Height / cell.Height), 1, 1000),
                Width: Math.Max(1, (int)MathF.Round(cell.Width * host.Scale)),
                Height: Math.Max(1, (int)MathF.Round(cell.Height * host.Scale)));
            if (sent != dims && !owner.ViewOnly)
            {
                sent = dims;
                host.AppWindow.Post(() =>
                {
                    if (IsMounted && sent == dims)
                        owner.Command("resize_terminal", new()
                        {
                            ["terminal_id"] = id, ["cols"] = dims.Cols, ["rows"] = dims.Rows,
                            ["cell_width"] = dims.Width, ["cell_height"] = dims.Height,
                        });
                });
            }
        }
    }
}
