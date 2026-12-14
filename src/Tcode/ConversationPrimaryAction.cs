using Fuju;
using Fuju.Accessibility;
using Fuju.Animation;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private static readonly ColorToken StopInk = ColorToken.Define(Color.Hex(0xFF3B30), Color.Hex(0xFF453A));
    private static readonly ColorToken StopFill = ColorToken.Define(Color.Hex(0xFF3B30).WithAlpha(.2f), Color.Hex(0xFF453A).WithAlpha(.2f));

    private Node DesktopPrimaryAction(string host, string id, MessageDraft draft, bool running, bool relay)
    {
        bool preparing = Flag(SessionStatus, "preparing_turn"), worktree = Flag(SessionStatus, "preparing_worktree");
        var row = Row().Gap(8).AlignItems(Align.Center);
        if (running || preparing || worktree) row.Add(new ComposerSpinner().Width(16).Height(16));
        if (running && Flag(SessionStatus, "supports_steering") || !(running || preparing || worktree))
        {
            string action = L(relay ? "composer.relay_confirm" : running ? "composer.steer_tooltip" : "composer.send");
            row.Add(Design.IconButton("arrow-up", action, () => _ = SubmitMessage(host, id, draft, false), 16, 32)
                .Background(Design.Blue).Foreground(Color.White).CornerRadius(16)
                .Disabled(style => style.Background(Design.Blue).Foreground(Color.White).Opacity(.5f))
                .Enabled(() => CanSend(draft)).TestId(running ? "steer-turn" : "send-message"));
        }
        if (running || preparing)
        {
            string label = L("composer.stop");
            row.Add(Stack(Stack().Width(11).Height(11).CornerRadius(2).Background(StopInk))
                .Width(32).Height(32).AlignItems(Align.Center).CornerRadius(16).Background(StopFill)
                .Role(SemanticRole.Button).Clickable(() => Command("interrupt", new() { ["session_id"] = id }))
                .AccessibleName(label).ToolTip(label).Enabled(!Flag(SessionStatus, "stopping")).TestId("stop-turn"));
        }
        else if (worktree) row.Add(Text(L("composer.preparing_worktree")).FontSize(12).Foreground(Design.Muted));
        return row;
    }

    // The original Loader icon has eight round-ended spokes and turns once every 800 ms.
    private sealed class ComposerSpinner : Component, IAnimator
    {
        private readonly Signal<float> turn = new(0);
        private TimeSpan start;

        protected override void OnMount()
        {
            base.OnMount();
            if (WindowHost is not { } host) return;
            start = host.Clock.Now;
            host.Clock.Add(this);
        }

        protected override void OnUnmount()
        {
            WindowHost?.Clock.Remove(this);
            base.OnUnmount();
        }

        public bool Tick(TimeSpan now, bool reduceMotion)
        {
            float elapsed = reduceMotion ? 0 : (float)((now - start).TotalMilliseconds % 800 / 800);
            turn.Value = (1 - MathF.Cos(MathF.PI * elapsed)) * .5f;
            return !reduceMotion;
        }

        protected override Node Build() => Canvas(context =>
        {
            var ink = context.Resolve(Design.Blue);
            for (int i = 0; i < 8; i++)
            {
                float angle = MathF.Tau * (turn.Value + i / 8f);
                float x = MathF.Sin(angle), y = -MathF.Cos(angle);
                context.DrawLine(new Point(8 + x * 4, 8 + y * 4), new Point(8 + x * 6.667f, 8 + y * 6.667f),
                    ink, 1.333f);
            }
        }).Width(16).Height(16);
    }
}
