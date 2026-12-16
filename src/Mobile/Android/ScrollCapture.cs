#if ANDROID
using Android.Graphics;
using Android.OS;
using Android.Views;
using Java.Util.Functions;
using System.Runtime.Versioning;
using Transcript = Tcode.Workspace.TranscriptCapture;
using Region = Tcode.Workspace.TranscriptRegion;

namespace Tcode;

[SupportedOSPlatform("android31.0")]
internal sealed class ScrollCapture(SurfaceView view, Func<Region?> current) : Java.Lang.Object, IScrollCaptureCallback
{
    private Region? searched;
    private Transcript? capture;
    private Action? abort;

    internal Action Attach()
    {
        view.SetScrollCaptureCallback(this);
        return () =>
        {
            view.SetScrollCaptureCallback(null);
            End();
            Dispose();
        };
    }

    public void OnScrollCaptureSearch(CancellationSignal signal, IConsumer ready)
    {
        searched = signal.IsCanceled ? null : current();
        MobileDiagnostics.Record(searched == null ? "capture-unavailable" : "capture-search");
        ready.Accept(searched is { } r ? new Rect(r.Left, r.Top, r.Right, r.Bottom) : new Rect());
    }

    public void OnScrollCaptureStart(ScrollCaptureSession session, CancellationSignal signal, Java.Lang.IRunnable ready)
    {
        var region = searched;
        End();
        if (!signal.IsCanceled && region is { } r && current() == r &&
            session.ScrollBounds is { } bounds && bounds.Left == r.Left && bounds.Right == r.Right &&
            bounds.Top == r.Top && bounds.Bottom == r.Bottom)
        {
            capture = new Transcript(r);
            MobileDiagnostics.Record("capture-start");
        }
        ready.Run();
    }

    public void OnScrollCaptureImageRequest(ScrollCaptureSession session, CancellationSignal signal, Rect area, IConsumer complete)
    {
        abort?.Invoke();
        if (signal.IsCanceled) return;
        if (capture is not { } active)
        {
            complete.Accept(new Rect());
            return;
        }

        bool pending = true;
        var request = new Rect(area);
        long deadline = System.Environment.TickCount64 + 1500;
        void Finish(Rect? delivered = null)
        {
            if (!pending) return;
            pending = false;
            abort = null;
            if (delivered != null) MobileDiagnostics.Record("capture-tile");
            if (!signal.IsCanceled) complete.Accept(delivered ?? new Rect());
        }
        bool Valid() => pending && !signal.IsCanceled && view.IsAttachedToWindow &&
            active == capture && current() == active.Region && System.Environment.TickCount64 < deadline;

        void Copy(int reached)
        {
            if (!Valid() || view.Handler is not { } handler) { Finish(); return; }
            var r = active.Region;
            var visible = new Rect(request);
            if (!visible.Intersect(0, reached, r.Right - r.Left, reached + r.Bottom - r.Top))
            {
                Finish();
                return;
            }
            using var source = new Rect(visible);
            source.Offset(r.Left, r.Top - reached);
            var pixels = Bitmap.CreateBitmap(visible.Width(), visible.Height(), Bitmap.Config.Argb8888!);
            try
            {
                PixelCopy.Request(view, source, pixels, new Copied(success =>
                {
                    using (pixels)
                        Finish(success && Valid() && Draw(session, pixels, visible.Left - request.Left,
                            visible.Top - request.Top) ? visible : null);
                }), handler);
            }
            catch (Java.Lang.IllegalArgumentException)
            {
                pixels.Dispose();
                Finish();
            }
        }

        void Render()
        {
            if (!Valid()) { Finish(); return; }
            switch (active.Seek(request.Top, out int reached))
            {
                case Transcript.Progress.Ready:
                    view.PostOnAnimation(new Java.Lang.Runnable(() => Copy(reached)));
                    break;
                case Transcript.Progress.Moving:
                    view.PostOnAnimation(new Java.Lang.Runnable(Render));
                    break;
                default:
                    Finish();
                    break;
            }
        }
        abort = () => Finish();
        view.PostOnAnimation(new Java.Lang.Runnable(Render));
    }

    private static bool Draw(ScrollCaptureSession session, Bitmap pixels, int x, int y)
    {
        if (session.Surface is not { IsValid: true } surface) return false;
        try
        {
            if (surface.LockHardwareCanvas() is not { } canvas) return false;
            try
            {
                canvas.DrawColor(Color.Transparent, PorterDuff.Mode.Clear!);
                canvas.DrawBitmap(pixels, x, y, null);
            }
            finally { surface.UnlockCanvasAndPost(canvas); }
            return true;
        }
        catch (Exception e) when (e is Java.Lang.IllegalArgumentException or Java.Lang.IllegalStateException
            or Surface.OutOfResourcesException) { return false; }
    }

    private sealed class Copied(Action<bool> finished) : Java.Lang.Object, PixelCopy.IOnPixelCopyFinishedListener
    {
        public void OnPixelCopyFinished(int result) => finished((PixelCopyResult)result == PixelCopyResult.Success);
    }

    public void OnScrollCaptureEnd(Java.Lang.IRunnable ready)
    {
        End();
        ready.Run();
    }

    private void End()
    {
        searched = null;
        abort?.Invoke();
        if (capture != null)
        {
            capture.Dispose();
            capture = null;
            MobileDiagnostics.Record("capture-end");
        }
    }
}
#endif
