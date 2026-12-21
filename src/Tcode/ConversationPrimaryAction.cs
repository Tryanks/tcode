using Fuju;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node SendControls(string host, string id, MessageDraft draft)
    {
        bool running = SessionStatus?["running_turn"] != null;
        bool preparing = Flag(SessionStatus, "preparing_turn");
        bool worktree = Flag(SessionStatus, "preparing_worktree");
        bool relay = SessionStatus?["relay_confirmation"] != null;
        bool question = BlockingQuestion != null;
        bool feedback = Elements(SessionStatus?["pending_approvals"]).Any(row => Field(row["kind"], "kind") == "plan");
        bool queue = running && !relay && !question && !feedback;
        bool steerable = queue && Flag(SessionStatus, "supports_steering");
        string label = L(question ? "userinput.submit_message" : relay ? "composer.relay_confirm" : "composer.send");

        Node Stop(float side) => Design.IconButton("square", L("composer.stop"),
            () => _ = InterruptTurn(host, id, draft), 13, side)
            .Background(Design.Secondary).Foreground(Design.Negative).CornerRadius(side / 2)
            .Enabled(() => !draft.Interrupting.Value && !Flag(SessionStatus, "stopping") && !ViewOnly).TestId("stop-turn");
        Node Submit(bool compact) => ComposerArrow(locale, compact, queue, steerable, label,
            () => CanSend(draft), steer => _ = SubmitMessage(host, id, draft, steer));

        if (Design.Compact)
        {
            if (worktree) return ProgressRing().Width(24).Height(24).AccessibleName(L("composer.preparing_worktree"));
            if (!running && !preparing) return Submit(true);
            return Show(() => CanSend(draft) || draft.Busy.Value, () => Submit(true), () => Stop(44));
        }
        var row = Row().Gap(8).AlignItems(Align.Center);
        if (running || preparing || worktree) row.Add(ProgressRing().Width(16).Height(16));
        if (!worktree && (!preparing || running)) row.Add(Submit(false));
        if (running || preparing) row.Add(Stop(32));
        else if (worktree) row.Add(Text(L("composer.preparing_worktree")).FontSize(12).Foreground(Design.Muted));
        return row;
    }

    internal static Node ComposerArrow(Locale locale, bool compact, bool queue, bool steerable, string label,
        Func<bool> enabled, Action<bool> submit)
    {
        var steer = steerable && !compact;
        var queueLabel = locale.Get("mobile.queue");
        var steerLabel = locale.Get("mobile.steer");
        var action = steer ? locale.Get("composer.steer_tooltip") : queue ? queueLabel : label;
        float side = compact ? 44 : 32;
        var arrow = Design.IconButton("arrow-up", action, () => submit(steer), 16, side)
            .Background(Design.Blue).Foreground(Color.White).CornerRadius(side / 2)
            .Disabled(style => style.Background(Design.Blue).Foreground(Color.White).Opacity(.5f))
            .Enabled(enabled).TestId(steerable ? "steer-turn" : "send-message");
        if (!steerable) return arrow;
        arrow.ContextMenu(MenuFlyoutItem(queueLabel, () => submit(false), isEnabled: enabled),
            MenuFlyoutItem(steerLabel, () => submit(true), isEnabled: enabled));
        if (!compact) return arrow;
        var armed = new Signal<bool>(false);
        arrow.Draggable(e =>
        {
            bool above = e.Position.Y < -8;
            bool dragging = e.Phase is DragPhase.Started or DragPhase.Moved;
            if (dragging && armed.Value != above && enabled()) GestureFeedback.Threshold(arrow, above);
            armed.Value = dragging && above;
            if (e.Phase == DragPhase.Ended && e.Position.Y <= side && enabled()) submit(above);
        }, threshold: 3);
        return Column(arrow, Text(() => armed.Value ? steerLabel : queueLabel).FontSize(11)
            .Foreground(() => AppWindow.Current.Theme.Get(armed.Value ? Design.Blue : Design.Muted)))
            .AlignItems(Align.Center);
    }
}
