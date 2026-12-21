using Fuju;
using Fuju.Graphics;

namespace Tcode;

// The original composer paints an inset highlight and a dithered gradient over two
// shadows. The wide shadow follows keyboard focus; the small contact shadow stays.
internal sealed class ComposerSurface(bool compact) : Layout
{
    private Bitmap? gradient;
    private (int Width, int Height, int PhaseX, int PhaseY, Color Top, Color Tint, float Strength) cached;
    private bool focused;

    internal void SetForm(Node form) => AddChild(form);

    protected override Size Arrange(LayoutChildren children, Constraints constraints)
    {
        var size = children[0].Measure(constraints);
        children[0].Place(0, 0);
        return size;
    }

    internal void SetFocus(bool value)
    {
        if (value == focused) return;
        focused = value;
        InvalidatePaint();
    }

    protected override void PaintContent(PaintContext context)
    {
        if (WindowHost is not { } host || Bounds.Width <= 0 || Bounds.Height <= 0) return;
        var box = new Rect(0, 0, Bounds.Width, Bounds.Height);
        var corners = new CornerRadii(compact ? 22 : 20);
        bool dark = host.Theme.IsDark;
        var ink = dark ? Color.Black : host.Theme.Get(Design.Ink);
        // GPUI supplies sigma; Fuju takes a CSS blur diameter.
        context.DrawShadow(box, corners, new BoxShadow(0, 1, 4, 0, ink.WithAlpha(dark ? .25f : .05f)));
        if (focused)
            context.DrawShadow(box, corners, new BoxShadow(0, 12, 60, -12, ink.WithAlpha(dark ? .5f : .24f)));

        var origin = BoundsInWindow;
        var key = (Math.Max(1, (int)MathF.Round(box.Width * context.Scale)),
                   Math.Max(1, (int)MathF.Round(box.Height * context.Scale)),
                   (int)MathF.Round(origin.X * context.Scale) & 3,
                   (int)MathF.Round(origin.Y * context.Scale) & 3,
                   host.Theme.Get(Design.Popover), ink, dark ? .04f : .025f);
        if (gradient == null || cached != key)
        {
            cached = key;
            gradient?.Dispose();
            gradient = CreateGradient();
        }
        context.DrawImage(gradient, new Rect(0, 0, gradient.Width, gradient.Height), box, corners, Color.White, true);
        context.FillQuad(box, Color.Transparent, host.Theme.Get(Design.Border), new Edges(1), corners);
        var inner = new Rect(1, 1, Math.Max(0, box.Width - 2), Math.Max(0, box.Height - 2));
        context.DrawShadow(inner, new CornerRadii(corners.TopLeft - 1),
            new BoxShadow(0, 1, 0, 0, Color.White.WithAlpha(dark ? .06f : .9f), true));
    }

    private Bitmap CreateGradient()
    {
        var (width, height, phaseX, phaseY, top, tint, strength) = cached;
        var pixels = new byte[checked(width * height * 4)];
        for (int y = 0; y < height; ++y)
        {
            float t = (y + .5f) / height * strength;
            Span<byte> band = pixels.AsSpan(y * width * 4, width * 4);
            for (int x = 0; x < Math.Min(width, 4); ++x)
            {
                int cy = (phaseY + y) & 3, xor = ((phaseX + x) & 3) ^ cy;
                int rank = ((xor & 1) << 3) | ((cy & 1) << 2) | (xor & 2) | ((cy & 2) >> 1);
                float dither = (rank + .5f) / 8 - 1;
                float alpha = Math.Clamp(top.A + dither * (1.5f / 255), 0, 1);
                byte Channel(float start, float end) =>
                    (byte)Math.Clamp(MathF.Round(((start + (end - start) * t) * 255 + dither) * alpha), 0, 255);
                band[x * 4] = Channel(top.R, tint.R);
                band[x * 4 + 1] = Channel(top.G, tint.G);
                band[x * 4 + 2] = Channel(top.B, tint.B);
                band[x * 4 + 3] = (byte)MathF.Round(alpha * 255);
            }
            for (int filled = 16; filled < band.Length; filled *= 2)
                band[..Math.Min(filled, band.Length - filled)].CopyTo(band[filled..]);
        }
        return new Bitmap(width, height, pixels);
    }

    protected override void OnUnmount()
    {
        gradient?.Dispose();
        gradient = null;
        base.OnUnmount();
    }
}
