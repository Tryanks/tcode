using System.Text;
using Fuju;
using Fuju.Graphics;
using Terminal.Emulation;

namespace Tcode;

internal static class TerminalPalette
{
    internal static readonly Color Ink = Color.Hex(0xE5E7EB);
    internal static readonly Color Paper = Color.Hex(0x17191D);
    static readonly uint[] Basic =
    [
        0x1B1D23, 0xF47174, 0xA6D67D, 0xEAC16F, 0x77A8F8, 0xCB91EC, 0x62CFCD, 0xD5D7E1,
        0x777E90, 0xFF938E, 0xB8E897, 0xFFDD88, 0x91BEFF, 0xDDA7FF, 0x79DFDF, 0xFFFFFF
    ];

    static Color Resolve(TerminalColor color, Color fallback)
    {
        if (color.IsDefault) return fallback;
        if (color.Kind == ColorKind.Rgb) return Color.Rgb(color.R, color.G, color.B);
        int i = color.Index;
        if (i < 16) return Color.Hex(Basic[i]);
        if (i >= 232)
        {
            byte gray = (byte)(8 + (i - 232) * 10);
            return Color.Rgb(gray, gray, gray);
        }
        static byte Level(int value) => value == 0 ? (byte)0 : (byte)(55 + value * 40);
        i -= 16;
        return Color.Rgb(Level(i / 36), Level(i / 6 % 6), Level(i % 6));
    }

    public static void PaintLine(CanvasContext canvas, TerminalLine line, float x, float y, float width, float height, bool reverse, bool monospace)
    {
        var glyphs = new StringBuilder();
        int i = 0;
        while (i < line.Length)
        {
            int start = i;
            ref var first = ref line.Cells[i++];
            if (first.IsWideTrailing) continue;
            var flags = first.Flags;
            if (first.IsBlank && first.Background.IsDefault && flags == CellFlags.None && !reverse) continue;
            var foreground = Resolve(first.Foreground, Ink);
            var background = Resolve(first.Background, Paper);
            if (reverse != flags.HasFlag(CellFlags.Inverse)) (foreground, background) = (background, foreground);
            if (flags.HasFlag(CellFlags.Faint)) foreground = foreground.WithAlpha(.6f);
            glyphs.Clear();
            first.AppendGlyph(glyphs);
            while (monospace && i < line.Length && !first.IsWideLeading)
            {
                ref var next = ref line.Cells[i];
                if (next.Flags != flags || next.Foreground != first.Foreground || next.Background != first.Background) break;
                if (next.IsBlank && background == Paper) break;
                next.AppendGlyph(glyphs);
                i++;
            }
            float left = x + start * width;
            float span = (first.IsWideLeading ? 2 : i - start) * width;
            if (background != Paper)
                canvas.FillRect(new Rect(left, y, span, height), background);
            if (flags.HasFlag(CellFlags.Invisible)) continue;
            int weight = flags.HasFlag(CellFlags.Bold) ? 700 : 400;
            string text = glyphs.ToString();
            float size = 13, center = 0;
            if (!monospace)
            {
                float advance = canvas.MeasureText(text, size, weight).Width;
                if (advance > span) size *= span / advance;
                else center = (span - advance) / 2;
            }
            canvas.DrawText(text, new Point(left + center, y + 1 + (13 - size) * .8f), foreground, size, weight);
            if (flags.HasFlag(CellFlags.Underline))
                canvas.FillRect(new Rect(left, y + height - 2, span, 1), foreground);
            if (flags.HasFlag(CellFlags.Strikethrough))
                canvas.FillRect(new Rect(left, y + height / 2, span, 1), foreground);
        }
    }
}
