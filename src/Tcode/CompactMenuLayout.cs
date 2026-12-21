using Fuju;
using Fuju.Graphics;

namespace Tcode;

internal sealed class CompactMenuFrame : Layout
{
    internal CompactMenuFrame(Node content) => AddChild(content);

    protected override Size Arrange(LayoutChildren children, Constraints constraints)
    {
        var size = children[0].Measure(constraints);
        children[0].Place(0, 0);
        return size;
    }

    protected override void PaintContent(PaintContext context)
    {
        if (WindowHost is not { } host) return;
        var bounds = new Rect(0, 0, Bounds.Width, Bounds.Height);
        var ink = host.Theme.IsDark ? Color.Black : host.Theme.Get(Design.Ink);
        var corners = new CornerRadii(12);
        context.DrawShadow(bounds, corners, new BoxShadow(0, 1, 4, 0, ink.WithAlpha(.06f)));
        context.DrawShadow(bounds, corners, new BoxShadow(0, 16, 80, -12, ink.WithAlpha(.22f)));
    }
}

internal sealed class CompactMenuPlacement : Layout
{
    private readonly Point point;
    private readonly float contentHeight;
    private readonly float? above;

    internal CompactMenuPlacement(Node dismiss, Node list, Point point, float contentHeight, float? above = null)
    {
        this.point = point;
        this.contentHeight = contentHeight;
        this.above = above;
        AddChild(dismiss);
        AddChild(list);
    }

    protected override Size Arrange(LayoutChildren children, Constraints constraints)
    {
        float width = constraints.MaxWidth, height = constraints.MaxHeight;
        children[0].Measure(Constraints.Tight(new Size(width, height)));
        children[0].Place(0, 0);
        float h = Math.Min(contentHeight, Math.Max(1, height - 16));
        float max = Math.Min(420, Math.Max(1, width - 16));
        // Measure max-content before imposing the viewport. An offered finite width
        // makes a stretched scroll surface expand even when each label is short.
        float intrinsic = children[1].Measure(new Constraints(0, float.PositiveInfinity, h, h)).Width;
        float w = Math.Clamp(intrinsic, Math.Min(160, max), max);
        children[1].Measure(Constraints.Tight(new Size(w, h)));
        float y = point.Y + h > height - 8 && above is { } top ? top - h : point.Y;
        children[1].Place(Math.Clamp(point.X, 8, Math.Max(8, width - w - 8)),
            Math.Clamp(y, 8, Math.Max(8, height - h - 8)));
        return new Size(width, height);
    }
}
