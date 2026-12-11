using Fuju;
using Fuju.Accessibility;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

internal static partial class Design
{
    internal static ColorToken Danger => Colors["danger.background"];
}

public sealed partial class Workspace
{
    // Fuju's modal layer owns focus containment, input blocking and restoration when dismissed.
    private async Task<bool> SettingsDialog(string title, Func<Action<bool>, Node> body, bool wide = false, bool closeButton = true, Func<Node>? titleContent = null, bool alert = false)
    {
        var host = WindowHost;
        if (host == null || conversationScope is not { IsDisposed: false } workspaceScope) return false;
        // Settings rows can remount after a host snapshot. The visible modal owns its bindings
        // until it closes, independently of the row or menu that opened it.
        var modal = new Fuju.Scope(workspaceScope, this);
        var completion = new TaskCompletionSource<bool>();
        Node? layer = null;
        CancellationTokenRegistration cancel = default;
        void Close(bool result)
        {
            if (completion.Task.IsCompleted || layer == null) return;
            host.RemoveOverlay(layer);
            cancel.Dispose();
            completion.TrySetResult(result);
            modal.Dispose();
        }
        modal.Run(() =>
        {
            var close = Design.IconButton("close", L("settings.cancel"), () => Close(false), 14, 26);
            var heading = Row((titleContent?.Invoke() ?? Text(title).FontSize(alert ? 18 : 16).LineHeight(alert ? 28 : 24).FontWeight(alert ? 400 : 500).Color(Design.Ink)).Grow()).AlignItems(titleContent == null ? Align.Center : Align.Start);
            if (closeButton) heading.Add(close);
            float inset = Design.Compact ? 12 : 24;
            var card = Column(heading, body(Close)).AlignItems(Align.Stretch).Gap(8).Padding(17)
                .Width(Math.Min(wide ? 640 : 448, Math.Max(160, window.Size.Width - inset * 2))).Background(Design.Popover).Border(1, Design.Border)
                .CornerRadius(14).Elevation(Design.OverlayShadow).Clip().Role(SemanticRole.Dialog).AccessibleName(title);
            var scrim = Spacer().AlignSelf(Align.Stretch, Align.Stretch)
                .Background(Design.Scrim)
                .OnPointerPressed(e => { e.Handled = true; if (!alert) Close(false); });
            float top = window.Size.Height / 10 + 16 * host.OverlayRoots.Length;
            layer = Stack(scrim, Column(card).AlignItems(Align.Center)
                .Padding(inset, top, inset, inset)).AlignItems(Align.Stretch).Focusable().FocusScope(contain: true)
                .Font(Design.Sans)
                .OnKeyDown(e => { if (e.Key == Key.Escape) { e.Handled = true; Close(false); } });
            host.ShowOverlay(layer, modal: true);
            host.MoveFocus();
            cancel = Unmounted.Register(() => host.AppWindow.Post(() => Close(false)));
        });
        return await completion.Task;
    }

    private Node AlertButton(string label, Action click, bool danger = false, bool primary = false, bool outline = false)
    {
        var color = window.Theme.Get(Design.Danger);
        var button = Row(Text(label).FontSize(16).Color(danger ? color : primary ? Color.White : window.Theme.Get(Design.Ink)))
            .Height(outline ? 24 : 32).Padding(outline ? 10 : 12, 0).AlignItems(Align.Center).Justify(Justify.Center)
            .CornerRadius(10).Role(SemanticRole.Button).AccessibleName(label).Focusable().Clickable(click);
        if (danger)
        {
            button.Background(color.WithAlpha(outline ? .02f : .2f)).Hover(s => s.Background(color.WithAlpha(.3f)));
            if (outline) button.Border(1, color);
        }
        else if (primary) button.Background(Design.Blue);
        else button.Background(Design.Canvas).Border(1, Design.Input).Hover(s => s.Background(Design.Hover));
        return button;
    }

    private Task<bool> SettingsAlert(string title, string description, string actionKey, bool danger) =>
        SettingsDialog(title, done => Column(
            Text(description).FontSize(14).LineHeight(20).Color(Design.Ink).Wrap(),
            Row(AlertButton(L("settings.cancel"), () => done(false)),
                AlertButton(L(actionKey), () => done(true), danger, primary: !danger))
                .Gap(8).Justify(Justify.End)).AlignItems(Align.Stretch).Gap(16), closeButton: false, alert: true);
}
