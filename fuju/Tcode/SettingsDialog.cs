using Fuju;
using Fuju.Accessibility;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    // Fuju's modal layer owns focus containment, input blocking and restoration when dismissed.
    private async Task<bool> SettingsDialog(string title, Func<Action<bool>, Node> body, bool wide = false, bool closeButton = true, Func<Node>? titleContent = null)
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
            var heading = Row((titleContent?.Invoke() ?? Text(title).FontSize(16).FontWeight(500).Color(Design.Ink)).Grow()).AlignItems(titleContent == null ? Align.Center : Align.Start);
            if (closeButton) heading.Add(close);
            float inset = Design.Compact ? 12 : 24;
            var card = Column(heading, body(Close)).AlignItems(Align.Stretch).Gap(8).Padding(16)
                .Width(Math.Min(wide ? 640 : 448, Math.Max(160, window.Size.Width - inset * 2))).Background(Design.Popover).Border(1, Design.Border)
                .CornerRadius(14).Elevation(Fuju.Theming.ThemeElevation.Popup).Clip().Role(SemanticRole.Dialog).AccessibleName(title);
            var scrim = Spacer().AlignSelf(Align.Stretch, Align.Stretch)
                .Background(() => window.Theme.IsDark ? Color.Argb(0x80000000) : window.Theme.Get(Design.Ink).WithAlpha(.32f))
                .OnPointerPressed(e => { e.Handled = true; Close(false); });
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
}
