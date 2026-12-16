using Fuju;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed partial class PreviewPage : IDisposable
    {
        private readonly CancellationTokenSource closed = new();
        private readonly TaskCompletionSource<IPreviewScript?> ready = new(TaskCreationOptions.RunContinuationsAsynchronously);
        private string failure = "";
        private PreviewViewport? viewport;
        private Action? closeProxy;
        internal CancellationToken Closed => closed.Token;
        internal string? Slot { get; private set; }
        internal IPreviewSurface? Surface { get; private set; }

        internal void Attach(PreviewViewport view)
        {
            if (viewport == view) return;
            viewport?.Release();
            viewport = view;
            view.ShowAddress(address);
            if (Surface != null || failure.Length > 0) view.ShowSurface(Surface, failure);
#if TCODE_WPE
            host.RemoveHiddenPage(this);
#endif
        }

        internal void Detach(PreviewViewport view)
        {
            if (viewport != view) return;
            viewport = null;
            if (host.previewPages.GetValueOrDefault(Thread) != this) Dispose();
            else host.window.Post(ReleaseIdle);
        }

        internal void ReleaseIdle()
        {
            if (closed.IsCancellationRequested || viewport != null || requests > 0 ||
                host.PreviewPane(Thread)?.SessionStatus?["running_turn"] != null ||
                ToolBool(host.Common.Activity?[Thread], "turn_running")) return;
            if (host.previewPages.GetValueOrDefault(Thread) == this) host.previewPages.Remove(Thread);
            Dispose();
        }

        public void Dispose()
        {
            if (closed.IsCancellationRequested) return;
            closed.Cancel();
            ready.TrySetCanceled();
            previewLayout?.TrySetCanceled();
            viewport?.Release();
            viewport = null;
#if TCODE_WPE
            host.RemoveHiddenPage(this);
#endif
            Surface?.Dispose();
            Surface = null;
            closeProxy?.Invoke();
        }

        internal void Start() => _ = Open();

        private async Task<Uri> Proxy()
        {
            if (host.connection is not { } client || !host.ToolAllowed("preview"))
                throw new InvalidOperationException(host.L("preview.remote_isolation_unavailable"));
            var slot = Guid.NewGuid().ToString("N");
            Slot = slot;
            var opening = client.OpenPreviewProxyAsync(slot, (url, error) => host.window.Post(() =>
            {
                if (host.connection == client && !closed.IsCancellationRequested) host.Error = $"{url} · {error}";
            }));
            closeProxy = () => _ = CloseLease(opening, () => client.ClosePreviewProxyAsync(slot));
            string origin = await opening;
            if (host.connection != client || !Uri.TryCreate(origin, UriKind.Absolute, out var proxy) ||
                proxy.Scheme != "http" || proxy.Host != "127.0.0.1" || proxy.Port < 1 || proxy.UserInfo.Length > 0 ||
                proxy.PathAndQuery != "/" || proxy.Fragment.Length > 0)
                throw new InvalidOperationException(host.L("preview.remote_isolation_unavailable"));
            return proxy;
        }

        private static async Task CloseLease(Task<string> opening, Func<Task> close)
        {
            try { await opening.ConfigureAwait(false); await close().ConfigureAwait(false); }
            catch (Exception) { }
        }

        private async Task Open()
        {
            try
            {
                Uri? proxy = host.IsLocalHost ? null : await Proxy();
                if (closed.IsCancellationRequested) return;
#if TCODE_WPE
                if (DesignWindow.Wayland)
                {
                    Surface = WaylandPreview.Open(proxy, PreviewDocument.Initialize);
                    if (Surface is WaylandPreview page && viewport == null)
                        host.HidePage(page);
                }
                else
#endif
                    Surface = TryOpen(host.window.NativeHandle, proxy, Slot, PreviewDocument.Initialize);
                if (Surface is not IPreviewScript script)
                    throw new InvalidOperationException(host.L(proxy == null ? "preview.unavailable_hint" : "preview.remote_isolation_unavailable"));
#if TCODE_DESKTOP
                if (Surface is GtkPreview gtk && host.frames != null)
                    gtk.ConnectInput(host.frames, host.window.NativeHandle);
#endif
                Surface.SetVisible(false);
                if (address.Length > 0) Navigate(address);
                viewport?.ShowSurface(Surface, "");
                await UpdateSurface(Surface, script);
            }
            catch (OperationCanceledException) when (closed.IsCancellationRequested) { }
            catch (Exception error)
            {
                if (closed.IsCancellationRequested) return;
                failure = error.Message;
                ready.TrySetResult(null);
                previewLayout?.TrySetException(error);
                viewport?.ShowSurface(null, failure);
                Surface?.Dispose();
                Surface = null;
                closeProxy?.Invoke();
                closeProxy = null;
            }
        }

        private int requests;

        private async Task UpdateSurface(IPreviewSurface surface, IPreviewScript script)
        {
            var window = host.window;
            using var timer = new PeriodicTimer(TimeSpan.FromMilliseconds(32));
            Rect lastBounds = default;
            float lastScale = 0;
            bool wasVisible = false;
            long nextInputCheck = Environment.TickCount64;
            Task? inputCheck = null;
            while (await timer.WaitForNextTickAsync(Closed) && !closed.IsCancellationRequested)
            {
                var (bounds, scale, visible) = viewport?.Placement() ??
                    (new Rect(0, 0, window.Size.Width, window.Size.Height), host.WindowHost?.Scale ?? 1, false);
                bounds = PreviewBounds(bounds);
                if (bounds.Width > 0 && bounds.Height > 0 && (bounds != lastBounds || scale != lastScale))
                {
                    surface.Move(bounds, scale, window.Size.Height);
                    lastBounds = bounds;
                    lastScale = scale;
                }
                if (visible != wasVisible)
                {
                    surface.SetVisible(visible);
                    wasVisible = visible;
                }
                surface.Pump();
                if (closed.IsCancellationRequested) return;
                AdvancePreviewLayout();
                ready.TrySetResult(script);
                if (visible && Environment.TickCount64 >= nextInputCheck && inputCheck?.IsCompleted != false)
                {
                    nextInputCheck = Environment.TickCount64 + 700;
                    inputCheck = PollUserInput(script);
                }
                var url = surface.Address;
                if (!string.IsNullOrWhiteSpace(url) && url != address && url != "about:blank" &&
                    (previewNavigation is not { } pending || PreviewCommitted(url, pending)))
                {
                    ShowAddress(url);
                }
            }
        }

        private async Task PollUserInput(IPreviewScript script)
        {
            try { await CheckPreviewInput(script, Closed); }
            catch (Exception) { }
        }
    }
}
