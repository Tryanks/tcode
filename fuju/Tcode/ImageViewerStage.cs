using Fuju;
using Fuju.Animation;
using Fuju.Imaging;
using Fuju.Input;
using Fuju.Platform;
using static Fuju.UI;

namespace Tcode;

internal sealed class ImageViewerStage : Layout, IAnimator
{
#if TCODE_DESKTOP && !TCODE_WINDOWS && !TCODE_MACOS
    protected override void PaintChildren(Fuju.Graphics.PaintContext context)
    {
        if (!context.Supports(LinuxTextRenderer.PictureSampler))
        {
            base.PaintChildren(context);
            return;
        }
        context.PushLayer(new Rect(0, 0, viewport.Width, viewport.Height), default, LinuxTextRenderer.PicturePass);
        try { base.PaintChildren(context); }
        finally { context.PopLayer(); }
    }
#endif

    internal const float Step = 1.25f;
    private readonly Action dismiss;
    private readonly AppWindow window;
    private readonly ImageNode preview, delivered;
    private readonly Animated<float> opacity = Animated.Create(0f);
    private readonly Signal<bool> pannable = new(false);
    internal ImageNode Picture => delivered.ImageSource == null ? preview : delivered;
    internal bool HasPreview => preview.LoadState == ImageLoadState.Loaded;
    internal readonly Signal<int?> Percent = new(null);
    internal readonly Signal<bool> Zoomed = new(false), AtLimit = new(false), CanShowActual = new(false);
    private readonly Dictionary<uint, Point> fingers = new();
    private Size viewport;
    private Size? original;
    private bool loading, moved, pinch;
    private Point offset, start, panLimit;
    private float fit = 1, zoom = 1, fromZoom = 1, progress = 1;
    private Point fromOffset;
    private TimeSpan transitionStart;
    private Rect bounds;

    internal ImageViewerStage(AppWindow window, ImageSource? preview, Action dismiss)
    {
        this.window = window;
        this.dismiss = dismiss;
        this.preview = Image(preview).TestId("image-viewer-image");
        delivered = Image((ImageSource?)null).TestId("image-viewer-original").Opacity(() => opacity.Value);
        // Keep the original rendition and let the compositor sample it for each zoom level.
        AddChild(Viewbox(this.preview));
        AddChild(Viewbox(delivered));
        this.Clip().Cursor(() => pannable.Value, CursorShape.Grab, CursorShape.Arrow)
            .TestId("image-viewer-stage").OnPointerPressed(Pressed).OnPointerMoved(Moved)
            .OnPointerReleased(Released).OnScroll(Scrolled);
    }

    internal void SetOriginal(ImageSource image)
    {
        opacity.SnapTo(0);
        preview.TestId("image-viewer-preview");
        delivered.TestId("image-viewer-image").ImageSource = image;
    }

    internal void DiscardOriginal()
    {
        opacity.SnapTo(0);
        preview.TestId("image-viewer-image");
        delivered.TestId("image-viewer-original").ImageSource = null;
    }

    internal async Task RevealOriginal()
    {
        var image = delivered.ImageSource;
        // A cubic Bézier with x(t) = t and y(t) = 1 - (1-t)^3 matches the original step.
        var motion = Motion.Milliseconds(200, Easing.CubicBezier(1f / 3, 1, 2f / 3, 1));
        if (await opacity.AnimateTo(1, motion).ConfigureAwait(false))
            window.Post(() => { if (WindowHost != null && delivered.ImageSource == image) preview.ImageSource = null; });
    }

    internal void Transfer(bool reading, Size? dimensions = null)
    {
        // A stopped transfer still owns its declared size while its preview is visible.
        var size = reading ? dimensions : original;
        if (loading == reading && original == size) return;
        loading = reading;
        original = size;
        InvalidateLayout();
    }

    internal void DecodeChanged() => InvalidateLayout();

    protected override Size Arrange(LayoutChildren children, Constraints constraints)
    {
        viewport = new(constraints.MaxWidth, constraints.MaxHeight);
        var safe = window.SafeAreaInsets;
        bool hasOriginal = delivered.LoadState == ImageLoadState.Loaded;
        var decoded = hasOriginal ? delivered.NaturalSize : preview.NaturalSize;
        var natural = decoded;
        if (!hasOriginal && decoded.Width > 0 && decoded.Height > 0 && original is { } declared) natural = declared;
        if (natural.Width > 0 && natural.Height > 0)
        {
            float availableWidth = Math.Max(1, viewport.Width - safe.Horizontal - 32);
            float availableHeight = Math.Max(1, viewport.Height - 2 * (Math.Max(safe.Top, safe.Bottom) + 68));
            float ratio = Math.Min(availableWidth / natural.Width, availableHeight / natural.Height);
            fit = loading && original == null ? ratio : Math.Min(1, ratio);
            zoom = Math.Clamp(zoom, 1, MaxZoom);
            var shown = new Size(natural.Width * fit * zoom, natural.Height * fit * zoom);
            panLimit = new(Math.Max(0, (shown.Width - viewport.Width) / 2), Math.Max(0, (shown.Height - viewport.Height) / 2));
            offset = Clamped(offset);
            float drawnZoom = Interpolate(fromZoom, zoom);
            var drawn = new Size(natural.Width * fit * drawnZoom, natural.Height * fit * drawnZoom);
            bounds = new((viewport.Width - drawn.Width) / 2 + Interpolate(fromOffset.X, offset.X),
                (viewport.Height - drawn.Height) / 2 + Interpolate(fromOffset.Y, offset.Y), drawn.Width, drawn.Height);
            Percent.Value = (int)MathF.Round(fit * drawnZoom * 100, MidpointRounding.AwayFromZero);
        }
        else
        {
            fit = 1;
            panLimit = default;
            // A header-only image has no rendition yet. A nonzero box lets Fuju request its
            // first decode; the loaded image then receives its exact fitted size.
            bounds = new(viewport.Width / 2, viewport.Height / 2, 1, 1);
            Percent.Value = null;
        }
        pannable.Value = bounds.Width > viewport.Width || bounds.Height > viewport.Height;
        Zoomed.Value = zoom > 1;
        CanShowActual.Value = fit < 1;
        AtLimit.Value = zoom >= MaxZoom;
        // GPUI covers a device pixel if its centre lies on or inside the leading edge.
        var grid = children.Grid;
        float halfPixel = .5f / grid.Scale;
        float left = grid.RoundUp(bounds.X - halfPixel), top = grid.RoundUp(bounds.Y - halfPixel);
        for (int i = 0; i < children.Count; i++)
        {
            children[i].Measure(Constraints.Tight(bounds.Size));
            children[i].Place(left, top);
        }
        return viewport;
    }

    private float MaxZoom => Math.Max(8, 1 / fit);
    private Point Centre => new(viewport.Width / 2, viewport.Height / 2);
    internal void Change(float factor) => ZoomTo(zoom * factor, Centre, animate: true);
    internal void Fit() => ZoomTo(1, Centre, animate: true);
    internal void Actual() => ZoomTo(1 / fit, Centre, animate: true);

    private float Interpolate(float from, float to) => from + (to - from) * progress;

    public bool Tick(TimeSpan now, bool reduceMotion)
    {
        float t = reduceMotion ? 1 : Math.Clamp((float)(now - transitionStart).TotalMilliseconds / 200, 0, 1);
        progress = 1 - (1 - t) * (1 - t) * (1 - t);
        InvalidateLayout();
        return t < 1;
    }

    protected override void OnUnmount()
    {
        WindowHost?.Clock.Remove(this);
        opacity.Stop();
        base.OnUnmount();
    }

    private void ZoomTo(float value, Point anchor, bool animate = false)
    {
        var clock = WindowHost?.Clock;
        var currentOffset = new Point(Interpolate(fromOffset.X, offset.X), Interpolate(fromOffset.Y, offset.Y));
        fromZoom = Interpolate(fromZoom, zoom);
        fromOffset = currentOffset;
        if (animate && clock is { ReducesMotion: false })
        {
            transitionStart = clock.Now;
            progress = 0;
            clock.Add(this);
        }
        else
        {
            clock?.Remove(this);
            progress = 1;
        }
        float next = Math.Clamp(value, 1, MaxZoom), ratio = next / zoom;
        offset = new((anchor.X - Centre.X) * (1 - ratio) + offset.X * ratio,
            (anchor.Y - Centre.Y) * (1 - ratio) + offset.Y * ratio);
        zoom = next;
        InvalidateLayout();
    }

    private Point Clamped(Point point) => new(Math.Clamp(point.X, -panLimit.X, panLimit.X),
        Math.Clamp(point.Y, -panLimit.Y, panLimit.Y));

    private void PanBy(float dx, float dy)
    {
        WindowHost?.Clock.Remove(this);
        progress = 1;
        offset = Clamped(new(offset.X + dx, offset.Y + dy));
        InvalidateLayout();
    }

    private static float Distance(Point a, Point b) => MathF.Sqrt((a.X - b.X) * (a.X - b.X) + (a.Y - b.Y) * (a.Y - b.Y));

    private static bool CrossedSlop(Point start, Point current) =>
        Math.Abs(current.X - start.X) >= 4 || Math.Abs(current.Y - start.Y) >= 4;

    private void Pressed(PointerEventArgs e)
    {
        if (e.Button != PointerButton.Primary && e.PointerType != PointerType.Touch) return;
        if (fingers.Count == 0 || fingers.ContainsKey(e.Event.PointerId)) { start = e.Position; moved = false; pinch = false; }
        fingers[e.Event.PointerId] = e.Position;
        if (fingers.Count > 1) pinch = true;
        e.Handled = true;
    }

    private void Moved(PointerEventArgs e)
    {
        if (!fingers.TryGetValue(e.Event.PointerId, out var previous)) return;
        fingers[e.Event.PointerId] = e.Position;
        if (fingers.Count == 2)
        {
            Point other = fingers.First(f => f.Key != e.Event.PointerId).Value;
            float before = Distance(previous, other);
            if (before > 0) ZoomTo(zoom * Distance(e.Position, other) / before,
                new((other.X + e.Position.X) / 2, (other.Y + e.Position.Y) / 2));
        }
        else if (!pinch && (moved || CrossedSlop(start, e.Position)))
        {
            moved = true;
            PanBy(e.Position.X - previous.X, e.Position.Y - previous.Y);
        }
        e.Handled = true;
    }

    // Releases over chrome bubble to the enclosing dialog instead of the image stage.
    internal void EndPointer(uint id) => fingers.Remove(id);

    private void Released(PointerEventArgs e)
    {
        if (!fingers.Remove(e.Event.PointerId)) return;
        e.Handled = true;
        if (pinch || moved || CrossedSlop(start, e.Position)) return;
        if (e.ClickCount == 2) ZoomTo(zoom > 1 ? 1 : Math.Max(2, 1 / fit), e.Position, animate: true);
        else if (!bounds.Contains(e.Position)) dismiss();
    }

    private void Scrolled(ScrollEventArgs e)
    {
        bool modified = (e.Modifiers & (KeyModifiers.Control | KeyModifiers.Meta)) != 0;
        if (e.IsPrecise && !modified)
        {
            PanBy(-e.DeltaX, -e.DeltaY);
        }
        else
        {
            // Fuju normalizes each discrete wheel notch to 48 logical pixels.
            float factor = e.IsPrecise ? MathF.Exp(-e.DeltaY / 100) : MathF.Pow(Step, -e.DeltaY / 48);
            ZoomTo(zoom * factor, e.Position);
        }
        e.Handled = true;
    }
}
