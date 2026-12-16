using Fuju;
using Fuju.Graphics;

namespace Tcode;

public sealed partial class Workspace
{
    internal sealed partial class TerminalScreen
    {
        public Rect Caret(Size cell)
        {
            int column = Math.Clamp(CursorColumn, 0, Math.Max(0, Columns - 1));
            int row = Math.Clamp(CursorRow + Offset, 0, Math.Max(0, Rows - 1));
            return new(column * cell.Width, row * cell.Height, cell.Width, cell.Height);
        }

        public void Paint(CanvasContext context, Size cell, bool focused, bool blink, string composition, int insertion,
            int? firstRow = null)
        {
            var foreground = context.Foreground;
            var background = context.Resolve(Design.Popover);
            var selectionColor = context.Resolve(Design.Blue).WithAlpha(focused ? .32f : .2f);
            context.FillRect(new(0, 0, context.Size.Width, context.Size.Height), background);
            int start = Math.Clamp(firstRow ?? 0, 0, Rows);
            bool cursorVisible = firstRow is null && !Exited && Offset == 0 && CursorRow >= 0 && CursorColumn >= 0 &&
                Input.CursorVisible && CursorShape != "hidden" && (!focused || !Blinks || blink);
            bool block = cursorVisible && focused && CursorShape is "block" or "";
            for (int row = 0; row < Rows - start && row * cell.Height < context.Size.Height; row++)
            {
                var absolute = Top + start + row;
                var line = At(absolute);
                int length = marked is { } span && absolute >= span.First.Line && absolute <= span.Last.Line
                    ? Columns : line.Cells.Length;
                if (row == CursorRow && block) length = Math.Max(CursorColumn + 1, length);
                for (int column = 0; column < length && column * cell.Width < context.Size.Width; column++)
                {
                    var glyph = line.At(column);
                    if (glyph.Width == 0) continue;
                    Ink style = (uint)glyph.Style < line.Styles.Length ? line.Styles[glyph.Style] : default;
                    var ink = style.Foreground ?? foreground;
                    var paper = style.Background ?? background;
                    if ((style.Flags & 1) != 0) (ink, paper) = (paper, ink);
                    var bounds = new Rect(column * cell.Width, row * cell.Height, glyph.Width * cell.Width, cell.Height);
                    if (paper != background) context.FillRect(bounds, paper);
                    if (block && row == CursorRow && column == CursorColumn)
                    {
                        context.FillRect(bounds, ink.WithAlpha(.82f));
                        ink = paper;
                    }
                    if (marked?.Contains(absolute, column) == true) context.FillRect(bounds, selectionColor);
                    if ((style.Flags & 16) != 0) continue;
                    if ((style.Flags & 8) != 0) ink = ink.WithAlpha(.65f);
                    if (glyph.Text is { Length: > 0 } text)
                        context.DrawText(text, new(bounds.X, bounds.Y), ink, 13, (style.Flags & 2) != 0 ? 700 : 400);
                    if ((style.Flags & 32) != 0)
                        context.FillRect(new(bounds.X, bounds.Y + MathF.Round(cell.Height * .55f), bounds.Width, 1), ink);
                    float baseline = bounds.Y + cell.Height - 2;
                    if ((style.Flags & 0xc0) != 0 || glyph.Link != null)
                        context.FillRect(new(bounds.X, baseline, bounds.Width, 1), ink);
                    if ((style.Flags & 0x80) != 0) context.FillRect(new(bounds.X, baseline - 2, bounds.Width, 1), ink);
                    if ((style.Flags & 0x700) != 0)
                        for (int x = 0; x < bounds.Width; x += 3)
                        {
                            float y = (style.Flags & 256) != 0 && x % 2 != 0 ? baseline - 1 : baseline;
                            context.FillRect(new(bounds.X + x, y, (style.Flags & 512) != 0 ? 1 : 2, 1), ink);
                        }
                }
            }
            if (firstRow is not null) return;
            var cursor = Caret(cell);
            if (focused && composition != "")
            {
                float width = Math.Max(cell.Width, context.MeasureText(composition, 13).Width);
                context.FillRect(new(cursor.X, cursor.Y, width, cursor.Height), background);
                context.DrawText(composition, new(cursor.X, cursor.Y), foreground, 13);
                context.FillRect(new(cursor.X, cursor.Y + cell.Height - 1, width, 1), foreground);
                float x = context.MeasureText(composition[..insertion], 13).Width;
                context.FillRect(new(cursor.X + x, cursor.Y, 1, cursor.Height), foreground);
            }
            else if (cursorVisible && !block)
            {
                if (!focused) context.DrawRect(cursor, Color.Transparent, foreground.WithAlpha(.55f), 1);
                else if (CursorShape == "beam") context.FillRect(new(cursor.X, cursor.Y, 2, cursor.Height), foreground);
                else if (CursorShape == "underline")
                    context.FillRect(new(cursor.X, cursor.Y + cell.Height - 2, cursor.Width, 2), foreground);
            }
            if (History > 0 && Offset > 0)
            {
                float height = Math.Max(12, context.Size.Height * Rows / (Rows + History));
                float y = (context.Size.Height - height) * (History - Offset) / History;
                context.FillRect(new(context.Size.Width - 4, y, 3, height), foreground.WithAlpha(.4f));
            }
        }
    }
}
