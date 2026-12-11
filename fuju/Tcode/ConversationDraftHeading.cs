using Fuju;

namespace Tcode;

public sealed partial class Workspace
{
    // The browser's GPUI flex title has a min-content width. With a desktop sidebar
    // open on a phone the longest phrase can be wider than the remaining chat pane.
    // Keep its shaped width and centre whole lines, including the project picker.
    private sealed class DraftHeading : Layout
    {
        internal DraftHeading(IEnumerable<Node> parts)
        {
            foreach (var part in parts) AddChild(part);
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            const float gap = 8;
            Span<Size> sizes = stackalloc Size[children.Count];
            float longest = 0, total = 0;
            for (int i = 0; i < sizes.Length; i++)
            {
                sizes[i] = children[i].Measure(Constraints.Unbounded);
                longest = Math.Max(longest, sizes[i].Width);
                total += sizes[i].Width + (i == 0 ? 0 : gap);
            }
            float width = constraints.Constrain(new Size(total, 0)).Width;
            float wrapAt = Math.Max(width, longest);
            float y = 0;
            for (int start = 0; start < sizes.Length;)
            {
                int end = start + 1;
                float length = sizes[start].Width, height = Math.Max(28, sizes[start].Height);
                while (end < sizes.Length && length + gap + sizes[end].Width <= wrapAt)
                {
                    length += gap + sizes[end].Width;
                    height = Math.Max(height, sizes[end].Height);
                    end++;
                }
                float x = (width - length) / 2;
                for (int i = start; i < end; i++)
                {
                    children[i].Place(x, y + (height - sizes[i].Height) / 2);
                    x += sizes[i].Width + gap;
                }
                y += height + (end < sizes.Length ? gap : 0);
                start = end;
            }
            return new Size(width, y);
        }
    }
}
