using System.Text;
using Fuju;
using static Fuju.UI;

namespace Tcode;

internal static partial class Design
{
    // Static, non-selectable labels only. Fuju hangs trailing spaces; the original tests the
    // width through the space before deciding whether the word fits. UAX #14's zero-width
    // break just after the space lets Fuju count its real advance at the current font/scale.
    internal static TextNode WrappedLabel(string source)
    {
        if (!Compact) return Text(source).Wrap();

        StringBuilder? display = null;
        int copied = 0;
        for (int i = 1; i + 1 < source.Length; i++)
        {
            if (source[i] != ' ' || !char.IsLetterOrDigit(source[i + 1])) continue;
            display ??= new StringBuilder(source.Length + 8);
            display.Append(source, copied, i + 1 - copied).Append('\u200B');
            copied = i + 1;
        }
        if (display is null) return Text(source).Wrap();

        display.Append(source, copied, source.Length - copied);
        return Text(display.ToString()).Wrap().AccessibleName(source).Semantics(label => label.Value(source));
    }
}
