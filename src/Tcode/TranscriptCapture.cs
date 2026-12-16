using Fuju;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly Signal<bool> capturingHistory = new(false);

    internal readonly record struct TranscriptRegion(Workspace View, string Session,
        ListNode<ConversationPresentation.Row, string> List, float Scale, int Left, int Top, int Right, int Bottom);

    internal TranscriptRegion? VisibleTranscript()
    {
        if (!HostIsVisible || Page != "chat" || !IsMounted) return null;
        var view = ActivePane.View ?? this;
        if (view.mountedDock?.CoversChat == true || view.messageHit != null || view.loadingHistory.Value ||
            view.messageList is not { IsMounted: true, IsEffectivelyVisible: true, Count: > 0, WindowHost: { } host } list ||
            list.MaxScrollOffset.Y <= 0 || !host.OverlayRoots.IsEmpty || host.OpenPopupHosts.Count > 0) return null;
        var bounds = list.BoundsInWindow.Intersect(new Rect(0, 0, window.Size.Width, window.Size.Height));
        for (var parent = list.Parent; parent != null; parent = parent.Parent)
            if (parent.ClipsContent) bounds = bounds.Intersect(parent.BoundsInWindow);
        if (bounds.Width < 1 || bounds.Height < 1) return null;
        float scale = host.Scale;
        return new(view, view.SessionId, list, scale,
            (int)MathF.Ceiling(bounds.X * scale), (int)MathF.Ceiling(bounds.Y * scale),
            (int)MathF.Floor(bounds.Right * scale), (int)MathF.Floor(bounds.Bottom * scale));
    }

    internal sealed class TranscriptCapture : IDisposable
    {
        internal enum Progress { Moving, Ready, Invalid }

        internal TranscriptRegion Region { get; }
        private readonly ScrollAxes bars;
        private readonly Dictionary<string, float> positions = [];
        private float distance;
        private bool disposed;

        internal TranscriptCapture(TranscriptRegion region)
        {
            Region = region;
            var list = region.List;
            bars = list.ScrollBarAxes;
            list.ScrollBy(0, 0);
            region.View.SaveHistory(list, region.Session, region.View.HistoryFrom);
            region.View.capturingHistory.Value = true;
            list.ScrollBarAxes = ScrollAxes.None;
        }

        internal Progress Seek(int requested, out int reached)
        {
            reached = 0;
            var view = Region.View;
            if (disposed || (view.paneOwner ?? view).VisibleTranscript() != Region) return Progress.Invalid;
            var list = Region.List;
            bool first = list.ScrollOffset.Y <= .01f;
            bool last = AtTranscriptEnd(list);
            if (positions.Count > 0)
            {
                float? moved = null;
                foreach (var child in list.Children)
                    if (child.TestIdentifier is { } id && positions.TryGetValue(id, out float y))
                    {
                        moved = y - child.Bounds.Y;
                        break;
                    }
                if (!moved.HasValue) return Progress.Invalid;
                if (moved.Value == 0 && !first && !last) return Progress.Moving;
                distance += moved.Value;
                positions.Clear();
            }
            reached = (int)MathF.Round(distance * Region.Scale);
            if (requested == reached || first && requested < reached || last && requested > reached)
                return Progress.Ready;
            foreach (var child in list.Children)
                if (child.TestIdentifier is { } id && id.StartsWith("chat-message/", StringComparison.Ordinal))
                    positions[id] = child.Bounds.Y;
            if (positions.Count == 0) return Progress.Invalid;
            float step = list.ViewportSize.Height / 2;
            list.ScrollBy(0, Math.Clamp(requested / Region.Scale - distance, -step, step));
            return Progress.Moving;
        }

        public void Dispose()
        {
            if (disposed) return;
            disposed = true;
            var view = Region.View;
            view.capturingHistory.Value = false;
            var list = Region.List;
            if (!list.IsMounted) return;
            list.ScrollBarAxes = bars;
            if (list.Parent is BottomAlignedHistory history && view.SessionId == Region.Session)
                history.RestoreReadingPosition();
        }
    }
}
