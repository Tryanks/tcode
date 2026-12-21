using System.Globalization;
using Fuju;
using Fuju.Input;
using Fuju.Platform;

namespace Tcode;

internal static partial class Design
{
    internal static void MovePreeditCaret(PointerEventArgs e)
    {
        if (e.Button != PointerButton.Primary ||
            e.Window.FocusedNode is not TextEditorNode { IsComposing: true, IsReadOnly: false } editor)
            return;
        var hit = e.Target;
        while (hit != null && hit != editor) hit = hit.Parent;
        if (hit == null) return;

        ITextInputTarget target = editor;
        var text = target.Content;
        if (!text.IsAvailable || text.CompositionLength <= 0 || text.Anchor != text.Caret) return;
        var bounds = editor.BoundsInWindow;
        var point = new Point(e.WindowPosition.X - bounds.X, e.WindowPosition.Y - bounds.Y);
        int start = text.CompositionStart, end = text.CompositionEnd;
        int index = target.HitTestText(point);
        if (index >= start && index < end)
        {
            int count = StringInfo.GetNextTextElementLength(target.ReadText(index, end - index));
            var glyph = target.TextBounds(index, count);
            bool after = point.X >= glyph.X + glyph.Width / 2;
            if (target.TextBounds(index, 0).X > glyph.X + glyph.Width / 2) after = !after;
            if (after) index += count;
        }
        else if (AtEdge(end)) index = end;
        else if (AtEdge(start)) index = start;
        else return;
        editor.Select(index, index);

        bool AtEdge(int offset)
        {
            var caret = target.TextBounds(offset, 0);
            return point.Y >= caret.Y && point.Y < caret.Bottom && Math.Abs(point.X - caret.X) <= 2;
        }
    }
}
