using Fuju;
using Fuju.Graphics;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node UserMessageBody(ConversationEntry entry)
    {
        var expanded = Expansion("message/" + entry.Key);
        var longMessage = new Signal<bool>(false);
        return Dynamic(() =>
        {
            bool open = expanded.Value == true;
            void Toggle() => expanded.Value = !open;
            var prose = new BubbleProse(LinkedMarkdown(entry.Text), open, longMessage, longMessage.Value ? Toggle : null);
            return Column(prose.Clip(), Show(() => longMessage.Value, () =>
                SubtleButton(L(open ? "chat.message_collapse" : "chat.message_expand"), Toggle)
                    .AlignSelf(Align.Center).TestId((open ? "collapse-user-" : "expand-user-") + entry.Key)))
                .AlignItems(Align.Stretch);
        });
    }

    // Measure the rendered Markdown at the final bubble width. The unbounded
    // intrinsic-width pass in ReadingColumn must not reset the fold state.
    private sealed class BubbleProse : Layout
    {
        private const float Line = 26, Limit = 10 * Line;
        private readonly bool open;
        private readonly Signal<bool> overflow;

        internal BubbleProse(Node content, bool open, Signal<bool> overflow, Action? toggle)
        {
            this.open = open;
            this.overflow = overflow;
            AddChild(content);
            if (!open && toggle != null) AddChild(new BubbleFade().Clickable(toggle));
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            var size = children[0].Measure(new Constraints(constraints.MinWidth, constraints.MaxWidth, 0, float.PositiveInfinity));
            children[0].Place(0, 0);
            bool longer = size.Height > Limit;
            if (constraints.HasBoundedWidth && constraints.MaxWidth > 0) overflow.Value = longer;
            if (open || children.Count == 1) return size;
            float fade = longer ? 2 * Line : 0;
            children[1].Measure(new Constraints(size.Width, size.Width, fade, fade));
            children[1].Place(0, Math.Min(size.Height, Limit) - fade);
            return constraints.Constrain(new Size(size.Width, Math.Min(size.Height, Limit)));
        }
    }

    private sealed class BubbleFade : Layout
    {
        protected override Size Arrange(LayoutChildren children, Constraints constraints) =>
            constraints.Constrain(new Size(0, 0));

        protected override void PaintContent(PaintContext context)
        {
            if (WindowHost is not { } host || Bounds.Height <= 0) return;
            var background = host.Theme.Get(Design.Canvas);
            var tint = host.Theme.Get(BubbleFill);
            for (int y = 0; y < Bounds.Height; y++)
            {
                var strip = new Rect(0, y, Bounds.Width, 1);
                float opacity = (y + 1) / Bounds.Height;
                context.FillRect(strip, background.WithAlpha(opacity));
                context.FillRect(strip, tint.WithAlpha(.06f * opacity));
            }
        }
    }
}
