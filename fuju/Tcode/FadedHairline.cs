using Fuju;
using Fuju.Graphics;

namespace Tcode;

public sealed partial class Workspace
{
    internal static Node FadedHairline() => new Hairline().Height(1).AlignSelf(Align.Stretch);

    private sealed class Hairline : Layout
    {
        protected override Size Arrange(LayoutChildren children, Constraints constraints) =>
            constraints.Constrain(new Size(0, 1));

        protected override void PaintContent(PaintContext context)
        {
            if (WindowHost is not { } host || Bounds.Width <= 0) return;
            var ink = host.Theme.Get(Design.Border);
            // Fuju samples texels at their centres. Render one texel per destination pixel
            // to preserve the linear rise and fall at the ends and at the exact centre.
            int width = Math.Max(1, (int)MathF.Round(Bounds.Width * context.Scale));
            if (width != cachedWidth)
            {
                cachedWidth = width;
                ramp?.Dispose();
                var rgba = new byte[4 * width];
                for (int x = 0; x < width; x++)
                {
                    byte level = (byte)MathF.Round(255 * (1 - MathF.Abs(2 * (x + .5f) / width - 1)));
                    rgba.AsSpan(4 * x, 4).Fill(level);
                }
                ramp = new Bitmap(width, 1, rgba);
            }
            context.DrawImage(ramp!, new Rect(0, 0, width, 1), new Rect(0, 0, Bounds.Width, Bounds.Height),
                default, ink, true);
        }

        private int cachedWidth;
        private Bitmap? ramp;

        protected override void OnUnmount()
        {
            ramp?.Dispose();
            ramp = null;
            cachedWidth = 0;
            base.OnUnmount();
        }
    }
}
