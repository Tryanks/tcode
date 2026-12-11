using Fuju;
using Fuju.Graphics;

namespace Tcode;

/// <summary>The two outer shadows of a GPUI settings group.</summary>
internal sealed class SettingsCardFrame : Layout
{
    private static readonly CornerRadii Corners = new(10);
    private static readonly Color ShadowInk = Color.Black.WithAlpha(.1f);

    internal SettingsCardFrame(Node card) => AddChild(card);

    protected override Size Arrange(LayoutChildren children, Constraints constraints)
    {
        var size = children[0].Measure(constraints);
        children[0].Place(0, 0);
        return size;
    }

    protected override void PaintContent(PaintContext context)
    {
        var bounds = new Rect(0, 0, Bounds.Width, Bounds.Height);
        // GPUI exposes the Gaussian sigma. Fuju's box shadow accepts a CSS blur radius (two sigma).
        context.DrawShadow(bounds, Corners, new BoxShadow(0, 4, 12, -1, ShadowInk));
        context.DrawShadow(bounds, Corners, new BoxShadow(0, 2, 8, -2, ShadowInk));
    }
}
