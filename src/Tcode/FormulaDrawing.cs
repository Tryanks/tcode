using CSharpMath.Rendering.FrontEnd;
using Fuju;
using Fuju.Graphics;
using Ink = System.Drawing.Color;
using Outline = CSharpMath.Rendering.FrontEnd.Path;

namespace Tcode;

internal sealed class FormulaDrawing(float width, float height, float descent) : ICanvas
{
    private sealed class Painter : MathPainter<ICanvas, Ink>
    {
        public override Ink WrapColor(Ink color) => color;
        public override Ink UnwrapColor(Ink color) => color;
        public override ICanvas WrapCanvas(ICanvas canvas) => canvas;
    }

    private static readonly SemaphoreSlim Typesetter = new(1, 1);

    internal static async Task<FormulaDrawing> RenderAsync(string source, bool display, CancellationToken cancel)
    {
        await Typesetter.WaitAsync(cancel).ConfigureAwait(false);
        try { return await Task.Run(() => Render(source, display), cancel).ConfigureAwait(false); }
        finally { Typesetter.Release(); }
    }

    private static FormulaDrawing Render(string source, bool display)
    {
        var painter = new Painter
        {
            DisplayErrorInline = false,
            FontSize = display ? 16 : 13,
            LineStyle = display ? CSharpMath.Atom.LineStyle.Display : CSharpMath.Atom.LineStyle.Text,
            LaTeX = source
        };
        var bounds = painter.Measure();
        if (painter.ErrorMessage is { Length: > 0 } error) throw new FormatException(error);
        var drawing = new FormulaDrawing(bounds.Width, bounds.Height, painter.Display?.Descent ?? 0);
        painter.Draw(drawing, CSharpMath.Rendering.FrontEnd.TextAlignment.TopLeft);
        return drawing;
    }

    public float Width => width;
    public float Height => height;
    internal float Descent => descent;
    public Ink DefaultColor { get; set; }
    public Ink? CurrentColor { get; set; }
    public PaintStyle CurrentStyle { get; set; }

    private readonly List<(VectorPath Outline, Color? Color, float Thickness)> paths = [];
    private readonly Stack<(float, float, float, float, Ink?, PaintStyle)> transforms = [];
    private float scaleX = 1, scaleY = 1, dx, dy;

    internal void Paint(CanvasContext canvas, float scale)
    {
        foreach (var (outline, color, thickness) in paths)
        {
            var ink = color ?? canvas.Foreground;
            if (thickness > 0) canvas.StrokePath(outline, ink, thickness, scale: scale);
            else canvas.FillPath(outline, ink, scale: scale);
        }
    }

    public void Save() => transforms.Push((scaleX, scaleY, dx, dy, CurrentColor, CurrentStyle));
    public void Restore() => (scaleX, scaleY, dx, dy, CurrentColor, CurrentStyle) = transforms.Pop();
    public void Scale(float x, float y) { scaleX *= x; scaleY *= y; }
    public void Translate(float x, float y) { dx += x * scaleX; dy += y * scaleY; }
    private float X(float x) => x * scaleX + dx;
    private float Y(float y) => y * scaleY + dy;
    private PathBuilder Rectangle(float x, float y, float w, float h) =>
        new PathBuilder().MoveTo(X(x), Y(y)).LineTo(X(x + w), Y(y))
            .LineTo(X(x + w), Y(y + h)).LineTo(X(x), Y(y + h)).Close();

    public void FillRect(float x, float y, float w, float h) => Add(Rectangle(x, y, w, h), CurrentColor, 0);
    public void StrokeRect(float x, float y, float w, float h) => Add(Rectangle(x, y, w, h), CurrentColor, 1);
    public void DrawLine(float x, float y, float x2, float y2, float thickness) =>
        Add(new PathBuilder().MoveTo(X(x), Y(y)).LineTo(X(x2), Y(y2)), CurrentColor, thickness);

    private void Add(PathBuilder path, Ink? ink, float thickness)
    {
        if (ink is { A: 0 }) return;
        var vector = path.ToPath();
        if (vector.IsEmpty) return;
        paths.Add((vector, ink is { } color ? Color.Argb((uint)color.ToArgb()) : null, thickness));
    }

    public Outline StartNewPath() => new Glyph(this);

    private sealed class Glyph(FormulaDrawing sheet) : Outline
    {
        private readonly PathBuilder path = new();
        public override Ink? Foreground { get; set; }
        public override void MoveTo(float x, float y) => path.MoveTo(sheet.X(x), sheet.Y(y));
        public override void LineTo(float x, float y) => path.LineTo(sheet.X(x), sheet.Y(y));
        public override void Curve3(float x, float y, float x2, float y2) =>
            path.QuadTo(sheet.X(x), sheet.Y(y), sheet.X(x2), sheet.Y(y2));
        public override void Curve4(float x, float y, float x2, float y2, float x3, float y3) =>
            path.CubicTo(sheet.X(x), sheet.Y(y), sheet.X(x2), sheet.Y(y2), sheet.X(x3), sheet.Y(y3));
        public override void CloseContour() => path.Close();
        public override void Dispose() =>
            sheet.Add(path, Foreground ?? sheet.CurrentColor, sheet.CurrentStyle == PaintStyle.Stroke ? 1 : 0);
    }
}
