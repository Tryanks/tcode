using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private string? SwipeLabel(string id)
    {
        if (!Online || ViewOnly || RenamingThread?.Id == id || ThreadMeta(id) is not { } meta ||
            meta["archived_at"] != null) return null;
        if (meta["draft_text"] != null) return "draft";
        if (IsRowSettled(meta)) return "unsettle";
        var state = Common.Activity?[id] ?? threadBrowserActivity.GetValueOrDefault(id);
        if ((bool?)state?["settle_blocked"] != true) return "settle";
        if ((bool?)state["waiting_for_approval"] == true) return "waiting_approval";
        if ((bool?)state["waiting_for_input"] == true) return "waiting_input";
        return (bool?)state["working"] == true ? "working" : "waiting";
    }

    internal static bool CommitsSwipe(float travel, float speed, float width) =>
        speed > -100 && travel >= 32 && travel + Math.Max(speed, 0) * .12f >= width / 3;

    private Node SwipeThread(Node row, string id)
    {
        var offer = new Signal<string?>(null);
        int access = 0;
        bool armed = false;
        var underlay = Show(() => offer.Value != null, () =>
        {
            var label = offer.Value!;
            bool settle = label == "settle", reopen = label == "unsettle";
            var hint = Column().AlignItems(Align.Center).Gap(4);
            if (settle || reopen)
                hint.Add(Design.Icon(settle ? "check" : "undo-2", 18).Foreground(settle ? Design.Positive : Design.Blue));
            hint.Add(Text(L("sidebar." + label)).Foreground(Design.Ink).FontSize(12).MaxLines(2).Wrap());
            return hint.Width(112).Padding(10, 0);
        });
        row.Background(DesignWindow.CompactPageSurface).Draggable(e =>
        {
            if (e.Phase == DragPhase.Started)
            {
                armed = false;
                access = threadAccessRevision;
                offer.Value = SwipeLabel(id);
            }
            var label = offer.Value;
            float width = row.Bounds.Width, travel = Math.Max(0, -e.Total.X);
            if (e.Phase is DragPhase.Started or DragPhase.Moved && label != null &&
                access == threadAccessRevision && label == SwipeLabel(id))
            {
                var reach = width / 3;
                bool past = travel >= reach && label is "settle" or "unsettle";
                if (armed != past)
                {
                    armed = past;
                    GestureFeedback.Threshold(row, armed);
                }
                var extra = Math.Max(0, travel - reach);
                row.Translate(-Math.Min(reach, travel) - extra * .4f, 0);
                return;
            }
            row.Translate(0, 0);
            offer.Value = null;
            if (e.Phase != DragPhase.Ended || label is not ("settle" or "unsettle") ||
                access != threadAccessRevision || label != SwipeLabel(id) ||
                !CommitsSwipe(travel, -e.Velocity.X, width) || ThreadMeta(id) is not { } meta) return;
            if (label == "settle") _ = ChangeThread("settle_session", meta);
            else Command("unsettle_session", SessionFields(id));
        }, threshold: 8, axis: Orientation.Horizontal, pointers: DragPointers.Touch, direction: DragDirection.Backward);
        var strip = Row(Spacer().Grow(), underlay).AlignItems(Align.Center).Height(CompactThreadHeight)
            .Background(() => window.Theme.Get(offer.Value switch
            {
                "settle" => Design.Positive,
                "unsettle" => Design.Blue,
                _ => Design.Muted
            }).WithAlpha(.12f));
        return Stack(strip, row).Height(CompactThreadHeight).AlignItems(Align.Stretch).Clip();
    }
}
