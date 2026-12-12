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
    private Task<bool> SettingsDialog(string title, Func<Action<bool>, Node> body, bool wide = false, bool closeButton = true,
        Func<Node>? titleContent = null, bool alert = false, Func<bool>? locked = null, bool compactSheet = false, Rect? anchor = null, float popoverWidth = 440, bool popoverHeading = true, bool alignPopoverRight = false) =>
        ShowDialog(this, conversationScope, Unmounted, L("settings.cancel"), title, body, wide, closeButton, titleContent, alert, locked, compactSheet, anchor, popoverWidth, popoverHeading, alignPopoverRight);

    private static async Task<bool> ShowDialog(Component owner, Fuju.Scope? workspaceScope, CancellationToken lifetime,
        string cancelText, string title, Func<Action<bool>, Node> body, bool wide = false, bool closeButton = true,
        Func<Node>? titleContent = null, bool alert = false, Func<bool>? locked = null, bool compactSheet = false, Rect? anchor = null, float popoverWidth = 440, bool popoverHeading = true, bool alignPopoverRight = false)
    {
        var host = owner.WindowHost;
        if (host == null || workspaceScope is not { IsDisposed: false }) return false;
        var window = host.AppWindow;
        // Settings rows can remount after a host snapshot. The visible modal owns its bindings
        // until it closes, independently of the row or menu that opened it.
        var modal = new Fuju.Scope(workspaceScope, owner);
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
        void Dismiss() { if (locked?.Invoke() != true) Close(false); }
        modal.Run(() =>
        {
            var heading = titleContent?.Invoke() ?? Text(title).FontSize(18).LineHeight(28)
                .FontWeight(alert ? 400 : 600).Color(Design.Ink);
            if (closeButton) heading.Padding(0, 0, 32, 0);
            const float inset = 16;
            bool bottom = compactSheet && Design.Compact;
            var contents = Column().AlignItems(Align.Stretch).Gap(alert ? 8 : anchor.HasValue ? 12 : 16);
            if (bottom) contents.Add(ContextSheetHandle(window, Dismiss));
            if (bottom || popoverHeading) contents.Add(heading);
            contents.Add(body(Close));
            // An anchored popover wraps its contents even when the viewport offers a bounded height.
            if (anchor.HasValue && !bottom) contents.AlignSelf(Align.Stretch, Align.Start);
            var surface = Stack(contents.Padding(bottom ? new Insets(16, 0, 16, 16) : new Insets(anchor.HasValue ? (popoverHeading ? 12 : 4) : 17)))
                .AlignItems(Align.Stretch);
            if (closeButton)
                surface.Add(Column(Design.IconButton("close", cancelText, Dismiss, 14, 26)
                        .Enabled(() => locked?.Invoke() != true))
                    .Padding(8).AlignSelf(Align.End, Align.Start));
            var card = surface
                .Width(bottom ? window.Size.Width : Math.Min(anchor.HasValue ? popoverWidth : wide ? 640 : 448, Math.Max(160, window.Size.Width - inset * 2))).Background(Design.Popover).Border(1, Design.Border)
                .CornerRadius(14).Elevation(Design.OverlayShadow).Clip().Role(SemanticRole.Dialog).AccessibleName(title);
            var scrim = Spacer().AlignSelf(Align.Stretch, Align.Stretch)
                .Background(() => anchor.HasValue && !bottom ? Color.Transparent : window.Theme.Get(Design.Scrim))
                .OnPointerPressed(e => { e.Handled = true; if (!alert) Dismiss(); });
            float top = window.Size.Height / 10 + 16 * host.OverlayRoots.Length;
            if (bottom) card.CornerRadius(new CornerRadii(14, 14, 0, 0));
            if (anchor is { } bounds && !bottom)
                layer = new ComposerPopoverPlacement(scrim, card, bounds, popoverWidth, below: true, rightAligned: alignPopoverRight);
            else
            {
                var placement = bottom ? Column(Spacer().Grow(), card).AlignItems(Align.Stretch)
                    : Column(card).AlignItems(Align.Center).Padding(inset, top, inset, inset);
                layer = Stack(scrim, placement).AlignItems(Align.Stretch);
            }
            layer.Focusable().FocusScope(contain: true)
                .Font(Design.Sans)
                .OnKeyDown(e => { if (e.Key == Key.Escape) { e.Handled = true; Dismiss(); } });
            host.ShowOverlay(layer, modal: true);
            host.MoveFocus();
            cancel = lifetime.Register(() => host.AppWindow.Post(() => Close(false)));
        });
        return await completion.Task;
    }

    private Node AlertButton(string label, Action click, bool danger = false, bool primary = false, bool outline = false) =>
        AlertButton(window, label, click, danger, primary, outline);

    private static Node AlertButton(AppWindow window, string label, Action click, bool danger = false, bool primary = false, bool outline = false)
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
        ConfirmAction(this, conversationScope, Unmounted, L("settings.cancel"), title, description, L(actionKey), danger);

    internal static Task<bool> ConfirmAction(Component owner, Fuju.Scope? scope, CancellationToken lifetime,
        string cancel, string title, string description, string action, bool danger)
    {
        if (owner.WindowHost is not { AppWindow: var window }) return Task.FromResult(false);
        return ShowDialog(owner, scope, lifetime, cancel, title, done => Column(
            Text(description).FontSize(14).LineHeight(20).Color(Design.Ink).Wrap(),
            Row(AlertButton(window, cancel, () => done(false)),
                AlertButton(window, action, () => done(true), danger, primary: !danger))
                .Gap(8).Justify(Justify.End)).AlignItems(Align.Stretch).Gap(16), closeButton: false, alert: true);
    }
}
