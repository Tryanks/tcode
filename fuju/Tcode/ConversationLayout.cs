using Fuju;
using Fuju.Fluent;
using Fuju.Accessibility;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private static readonly ElevationToken ComposerElevation = ElevationToken.Define(
        new(new Shadow(1, 2, Fuju.Color.Argb(0x0d000000)), new Shadow(4, 12, Fuju.Color.Argb(0x21000000))),
        new(new Shadow(1, 2, Fuju.Color.Argb(0x40000000)), new Shadow(4, 12, Fuju.Color.Argb(0x55000000))), default);
    private readonly Signal<bool> narrowComposer = new(false);

    // The Rust chat centers a 680-DIP column in each pane independently, including split panes.
    private sealed class ReadingColumn : Layout
    {
        private readonly bool bubble;

        private readonly Action<bool>? resize;
        private bool? lastNarrow;

        internal ReadingColumn(Node content, bool bubble = false, Action<bool>? resize = null)
        {
            this.bubble = bubble;
            this.resize = resize;
            AddChild(content);
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            float available = constraints.HasBoundedWidth ? constraints.MaxWidth : 680;
            float inset = Design.Compact ? 16 : 24;
            float scale = WindowHost?.Scale ?? 1;
            if (bubble)
            {
                // Measure the real shaped text before wrapping, as the original bubble does.
                float natural = children[0].Measure(new Constraints(0, float.PositiveInfinity, 0, float.PositiveInfinity)).Width;
                float maximum = MathF.Ceiling(available * .75f * scale) / scale;
                float fitted = Math.Clamp(MathF.Ceiling(natural) + 3, 0, maximum);
                var size = children[0].Measure(new Constraints(fitted, fitted, 0, float.PositiveInfinity));
                children[0].Place(available - fitted, 0);
                return new Size(available, size.Height);
            }
            float width = Math.Clamp(available - 2 * inset, 0, 680);
            bool narrow = width - 28 < 520;
            if (resize != null && lastNarrow != narrow)
            {
                lastNarrow = narrow;
                resize(narrow);
            }
            var panel = children[0].Measure(new Constraints(width, width, constraints.MinHeight, constraints.MaxHeight));
            children[0].Place(MathF.Floor((available - width) / 2f * scale) / scale, 0);
            return new Size(available, panel.Height);
        }
    }

    // Only the latest thread in each pane needs a saved viewport when the split tree remounts.
    private sealed record HistoryAnchor(string Session, float Offset, bool AtEnd);
    private readonly Dictionary<int, HistoryAnchor> historyAnchors = [];

    private static bool AtTranscriptEnd(Scroller list) => list.MaxScrollOffset.Y - list.ScrollOffset.Y <= 1;

    private sealed class BottomAlignedHistory : Layout
    {
        private readonly ListNode list;
        private readonly Workspace view;
        private readonly int pane;
        private readonly string session;
        private Size? available;
        private float? previousMaximum;

        internal BottomAlignedHistory(Workspace owner, ListNode content, Node jump)
        {
            list = content;
            view = owner;
            pane = owner.paneSlot?.Id ?? 0;
            session = owner.SessionId;
            AddChild(content);
            AddChild(jump);
            // The virtual list can lay out independently at its previous tight height.
            // Remeasure the surrounding viewport when rows arrive or change their extent.
            Effect.Start(() =>
            {
                _ = list.ContentSize;
                InvalidateLayout();
            });
        }

        private Dictionary<int, HistoryAnchor> Anchors => (view.paneOwner ?? view).historyAnchors;

        protected override void OnUnmount()
        {
            if (available.HasValue && list.Count > 0)
                Anchors[pane] = new(session, list.ScrollOffset.Y, AtTranscriptEnd(list));
            base.OnUnmount();
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            var size = new Size(constraints.MaxWidth, constraints.MaxHeight);
            bool resized = available != null && available.Value != size;
            bool first = available == null && list.Count > 0;
            bool wasAtEnd = previousMaximum is { } maximum && list.ScrollOffset.Y >= maximum - 1;
            HistoryAnchor? previous = first && Anchors.TryGetValue(pane, out var saved) && saved.Session == session ? saved : null;
            var full = Constraints.Tight(size);
            children[0].Measure(full);
            if (list.Count > 0)
            {
                available = size;
                bool contentChanged = previousMaximum != list.MaxScrollOffset.Y;
                if (view.messageHit == null && !AtTranscriptEnd(list) &&
                    ((resized || contentChanged) && wasAtEnd || first && previous?.AtEnd != false))
                {
                    list.ScrollToIndex(list.Count - 1, ScrollAlignment.End);
                    children[0].Measure(full);
                }
                else if (first && previous is { AtEnd: false } && view.messageHit == null)
                {
                    list.ScrollTo(0, previous.Offset);
                    children[0].Measure(full);
                }
            }
            float content = Math.Min(size.Height, list.ContentSize.Height);
            if (list.Count == 0) content = size.Height;
            if (content < size.Height) children[0].Measure(Constraints.Tight(new Size(size.Width, content)));
            children[0].Place(0, size.Height - content);
            if (children.Count > 1)
            {
                var jump = children[1].Measure(new Constraints(0, size.Width, 0, size.Height));
                children[1].Place((size.Width - jump.Width) / 2, Math.Max(0, size.Height - jump.Height - 12));
            }
            previousMaximum = list.MaxScrollOffset.Y;
            return size;
        }
    }

    private static Node ChatAction(string icon, string label, Action? invoke = null, bool chevron = false,
        bool secondary = false, float height = 26, bool chip = false)
    {
        var content = Row().Gap(chip ? 6 : 5).AlignItems(Align.Center).Justify(Justify.Center);
        if (icon.Length > 0) content.Add(Design.Icon(icon, height <= 24 ? 12 : 14));
        if (label.Length > 0) content.Add(Text(label).FontSize(height <= 24 ? 12 : 14).MaxLines(1));
        if (chevron) content.Add(Design.Icon("chevron-down", 12));
        return content.Padding(chip ? 8 : 5, 0).MinWidth(0).Height(height).CornerRadius(6)
            .Foreground(secondary ? Design.Muted : Design.Ink).Hover(s => s.Background(Design.Hover))
            .Pressed(s => s.Background(Design.Active)).Role(SemanticRole.Button).Clickable(invoke ?? (() => {})).AccessibleName(label);
    }

    private static Node ChatPanel(Node body) => Stack(body).Padding(12).Background(Design.Secondary)
        .Border(1, Design.Border).CornerRadius(12).AlignItems(Align.Stretch);

    private static Node ChatDisclosure(string label, Func<Node> body, bool startOpen = false)
    {
        var open = new Signal<bool>(startOpen);
        return Column(Dynamic(() => ChatAction(open.Value ? "chevron-down" : "chevron-right",
                label, () => open.Value = !open.Value, secondary: true).AlignSelf(Align.Start)),
            Show(() => open.Value, body)).Gap(4).AlignItems(Align.Stretch);
    }
}
