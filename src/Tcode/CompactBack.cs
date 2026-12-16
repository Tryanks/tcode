using Fuju;
using Fuju.Input;
using Fuju.Platform;

namespace Tcode;

public sealed partial class Machines
{
    internal bool Back() => machineScope is { IsDisposed: false } lifetime && lifetime.Run(() =>
    {
        if (!Choosing && workspaces.TryGetValue(Selected, out var active)) return active.Back();
        if (Workspace.BackOverlay(WindowHost)) return true;
        if (PairPage) { ClosePair(); return true; }
        if (!open.Contains(Selected)) return false;
        ClosePicker();
        return true;
    });
}

public sealed partial class Workspace
{
    internal bool Back() => conversationScope is { IsDisposed: false } lifetime && lifetime.Run(() =>
    {
        if (BackOverlay(WindowHost)) return true;
        if (MigrationState.Length > 0) return false;
        return BackPage(true);
    });

    internal static bool BackOverlay(WindowHost? host)
    {
        if (host == null || host.OverlayRoots.IsEmpty && host.OpenPopupHosts.Count == 0) return false;
        bool handled = host.OnKey(new KeyEvent(KeyEventKind.Down, KeyCode.Escape, Key.Escape, KeyModifiers.None));
        host.OnKey(new KeyEvent(KeyEventKind.Up, KeyCode.Escape, Key.Escape, KeyModifiers.None));
        if (handled || host.OpenPopupHosts.Count > 0) return true;
        foreach (var root in host.OverlayRoots)
            for (var node = host.AppWindow.FocusedNode; node != null; node = node.Parent)
                if (node == root) return true;
        return false;
    }

    private bool BackPage(bool includeThread)
    {
        if (Page is "chat" or "tools")
        {
            if (paneOwner == null && ActivePane.View is { } active && active != this) return active.BackPage(includeThread);
            if (SessionId.Length > 0 && HasOpenTools) return BackFromTools();
        }
        switch (Page)
        {
            case "arrange": Page = arrangeOrigin; break;
            case "settings": return SettingsBack();
            case "hosts": CloseMachinePicker?.Invoke(); break;
            case "palette": DismissPalette(); break;
            case "settled": OpenConversation(); break;
            case "tools":
                if (Design.CompactFor(window) && selectedPrKey != null) ClearPullRequests();
                else OpenConversation();
                break;
            case "chat" when includeThread:
                if (Design.CompactFor(window) || LeadLink() != null) FollowLead();
                else
                {
                    var owner = paneOwner ?? this;
                    if (owner.ActivePane.Cursor <= 0) return false;
                    owner.GoBack(owner.ActivePane, -1);
                }
                break;
            default: return false;
        }
        return true;
    }

    internal static Node CompactBackGesture(Node surface, AppWindow window, Func<bool> back)
    {
        if (!DesignWindow.MobileLayout) return surface;
        PointerEvent? start = null;
        return surface.OnPointerPressed(e =>
        {
            start = Design.CompactFor(window) && e.PointerType == PointerType.Touch && e.WindowPosition.X <= 24
                ? e.Event : null;
        }).OnPointerMoved(e =>
        {
            if (start is not { } down || down.PointerId != e.Event.PointerId) return;
            var movement = e.WindowPosition;
            if (Math.Abs(movement.Y - down.Position.Y) > Math.Abs(movement.X - down.Position.X) + 10) start = null;
        }).OnPointerReleased(e =>
        {
            if (start is not { } down || e.Event.PointerId != down.PointerId) return;
            start = null;
            float dx = e.WindowPosition.X - down.Position.X, dy = e.WindowPosition.Y - down.Position.Y;
            if (dx < Math.Min(window.Size.Width * .22f, 96) || dx < Math.Abs(dy) * 2) return;
            window.Post(() =>
            {
                if (surface.IsMounted && Design.CompactFor(window)) back();
            });
        });
    }
}
