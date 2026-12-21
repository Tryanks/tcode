using Fuju;
using Fuju.Input;
using Fuju.Platform;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    internal enum Landing { Center, Left, Right, Top, Bottom }

    private static Landing LandingAt(Point p, Rect bounds)
    {
        float x = p.X / bounds.Width, y = p.Y / bounds.Height;
        float dx = Math.Min(x, 1 - x), dy = Math.Min(y, 1 - y);
        if (Math.Min(dx, dy) >= .22f) return Landing.Center;
        if (dx < dy) return x < .5f ? Landing.Left : Landing.Right;
        return y < .5f ? Landing.Top : Landing.Bottom;
    }

    private Node LandingPreview(Landing place)
    {
        var highlight = Column().Grow().Background(() => window.Theme.Get(Design.Blue).WithAlpha(.13f))
            .Border(2, Design.Blue).CornerRadius(8).TestId("pane-landing");
        var space = Column().Grow();
        LinearLayout area = place switch
        {
            Landing.Left => Row(highlight, space),
            Landing.Right => Row(space, highlight),
            Landing.Top => Column(highlight, space),
            Landing.Bottom => Column(space, highlight),
            _ => Column(highlight)
        };
        return area.AlignItems(Align.Stretch).Grow().Padding(4);
    }

    private Node PaneTarget(Pane target, Node content)
    {
        var preview = new Signal<Landing?>(null);
        var surface = Stack(content, Dynamic(() => preview.Value is { } p ? LandingPreview(p) : null))
            .AlignItems(Align.Stretch).Grow().TestId("pane-content-" + target.Id);
        void Drag(DropEventArgs e, bool commit)
        {
            if (commit) preview.Value = null;
            e.Effect = DragEffects.None;
            if (e.Data.GetLocal(ArrangeFormat) is not ThreadDrag drag || !drag.Host.Online || !drag.Host.IsMounted ||
                !Online || !HostIsVisible || !IsMounted || Zoomed || Design.CompactFor(window) ||
                drag.Access != drag.Host.threadAccessRevision || !ReferenceEquals(surface, target.Surface) ||
                !PaneList.Contains(target) || drag.Host.ThreadMeta(drag.Session) == null) return;
            var place = LandingAt(e.LocalPosition, surface.Bounds);
            if (drag.Host != this)
            {
                if (GroupWindow?.DropClient(this, drag.Host, place, commit) != true) return;
                e.Effect = DragEffects.Move;
                if (!commit) preview.Value = place;
                else drag.Host.SelectSession(drag.Session);
                return;
            }
            if (PaneList.Any(p => p.Thread.SessionId == drag.Session)) return;
            Split Beside(Pane incoming) => place is Landing.Top or Landing.Left
                ? new Split(incoming, target, place == Landing.Top)
                : new Split(target, incoming, place == Landing.Bottom);
            if (place != Landing.Center && (PaneList.Count() >= 6 ||
                !FitsPaneLayout(ChangePane(LayoutTree, target, Beside(WaitingPane))!, drag.Session))) return;
            e.Effect = DragEffects.Move;
            if (!commit) { preview.Value = place; return; }
            var landing = target;
            if (place != Landing.Center)
            {
                landing = new Pane(++nextPaneId, new Replica());
                layout = ChangePane(LayoutTree, target, Beside(landing));
                PaneRevision++;
            }
            SelectPaneSession(drag.Session, landing);
        }
        return surface.DropTarget(DragEffects.Move, ArrangeFormat)
            .OnDragEnter(e => Drag(e, false)).OnDragOver(e => Drag(e, false))
            .OnDragLeave(() => preview.Value = null).OnDrop(e => Drag(e, true));
    }
}
