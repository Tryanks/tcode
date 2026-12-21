using Fuju.Graphics;

namespace Tryanks.Fuju.Web.Presentation;

// Tryanks preview.6 sends a translation, a uniform scale and its pivot. Fuju
// preview.18 folds that pivot into the offset of the affine transform already.
internal static class Transforms
{
    extension(PaintTransform transform)
    {
        internal Point Translation => new(transform.Matrix.OffsetX, transform.Matrix.OffsetY);
        internal float Scale => transform.Matrix.M11;
        internal Point Pivot => default;
    }
}
