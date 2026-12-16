using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class PreviewViewport(Workspace workspace, string thread) : Component
    {
        private readonly Signal<string> notice = new(workspace.L("preview.starting"));
        private readonly Signal<Node?> embedded = new(null);
        internal string Thread => thread;
        internal PreviewPage? Page { get; private set; }

        protected override Node Build()
        {
            workspace.previewViewport = this;
            Unmounted.Register(() =>
            {
                Page?.Detach(this);
                if (workspace.previewViewport != this) return;
                workspace.previewViewport = null;
                workspace.SetPreviewReady(false);
            });
            Connect();
            return Dynamic(() => notice.Value.Length > 0 ? Text(notice.Value).Wrap() : embedded.Value ?? Stack().Grow());
        }

        internal void Connect()
        {
            if (Page != null || Unmounted.IsCancellationRequested || workspace.SessionId != Thread) return;
            var host = workspace.PreviewHost;
            if (host.previewTabs.ContainsKey(Thread)) Page = host.PageForPreview(Thread);
            else if (Thread.Length == 0 || workspace.ViewOnly || ToolString(workspace.Scope, "type") == "space")
            {
                Page = new PreviewPage(host, Thread, []);
                Page.Start();
            }
            else
            {
                workspace.ClaimPreview(false);
                return;
            }
            Page.Attach(this);
        }

        internal void ShowAddress(string url)
        {
            if (workspace.previewViewport == this && workspace.SessionId == Thread)
                workspace.PreviewAddress = url;
        }

        internal void ShowSurface(IPreviewSurface? surface, string message)
        {
            if (workspace.previewViewport != this || Unmounted.IsCancellationRequested) return;
            workspace.SetPreviewReady(surface != null);
            notice.Value = message;
            if (surface != null && workspace.pendingPreview is { } url)
            {
                workspace.pendingPreview = null;
                _ = workspace.OpenPreview(url);
            }
#if TCODE_WPE
            embedded.Value = (surface as WaylandPreview)?.Content();
#endif
        }

        internal void Release()
        {
            Page = null;
            ShowSurface(null, workspace.L("preview.starting"));
        }

        private bool Uncovered(Rect clip)
        {
            var center = new Point(clip.X + clip.Width / 2, clip.Y + clip.Height / 2);
            for (Node? node = WindowHost?.HitTest(center); node != null; node = node.Parent)
                if (node == this) return true;
            return false;
        }

        internal (Rect Bounds, float Scale, bool Visible) Placement()
        {
            var window = workspace.window;
            var bounds = BoundsInWindow;
            var clip = bounds.Intersect(new Rect(0, 0, window.Size.Width, window.Size.Height));
            for (Node? parent = Parent; parent != null; parent = parent.Parent)
                if (parent.ClipsContent) clip = clip.Intersect(parent.BoundsInWindow);
            bool visible = workspace.PreviewHost.HostIsVisible && IsEffectivelyVisible &&
                WindowHost?.OverlayRoots.IsEmpty == true && clip.Width > 0 && clip.Height > 0 && Uncovered(clip);
            return (bounds, WindowHost?.Scale ?? 1, visible);
        }
    }
}
