#if TCODE_DESKTOP
using Fuju;
using Fuju.Graphics;
using Fuju.Imaging;
using Fuju.Platform;
using Fuju.Typography;

namespace Tcode;

internal sealed class DesktopFrames(IPlatform platform) : IPlatform, IPlatformSettingsStore, IPlatformTrayIcons,
    IPlatformNotifications, IPlatformUriLauncher, IPlatformOpenRequests
#if TCODE_MACOS || TCODE_WINDOWS
    , IPlatformScrollBarWatch
#endif
#if TCODE_MACOS
    , IPlatformMenuBar, IPlatformStorageAccess
#elif TCODE_WINDOWS
    , IPlatformPermissions
#endif
{
    public IPlatformWindow CreateWindow(in WindowOptions options, IWindowEvents events)
    {
        if (events is not WindowHost host) return platform.CreateWindow(options, events);
        var frames = new WindowFrames(host);
        host.SetExtension(WindowFrames.Slot, frames);
        return platform.CreateWindow(options, frames);
    }

    public ITextSystem TextSystem => platform.TextSystem;
    public IClipboard? Clipboard => platform.Clipboard;
    public IImageDecoder? ImageDecoder => platform.ImageDecoder;
    public KeyModifiers PrimaryModifier => platform.PrimaryModifier;
    public bool OpensContextMenuOnRelease => platform.OpensContextMenuOnRelease;
    public ScrollProfile WheelScrollProfile => platform.WheelScrollProfile;
    public TouchOverscroll TouchOverscroll => platform.TouchOverscroll;
    public bool FlingsScrollGestures => platform.FlingsScrollGestures;
    public SystemAppearance Appearance => platform.Appearance;
    public bool RunsWithoutWindows => platform.RunsWithoutWindows;
    public bool HasWindows => platform.HasWindows;
    public bool HasWindowButtons => platform.HasWindowButtons;
    public bool SupportsMultipleWindows => platform.SupportsMultipleWindows;
    public bool HasDock => platform.HasDock;
    public void Run(Action onReady) => platform.Run(onReady);
    public void Quit() => platform.Quit();
    public void Post(Action action) => platform.Post(action);
    public void ObserveAppearance(Action? changed) => platform.ObserveAppearance(changed);
    public void ObserveQuitRequests(Action? requested) => platform.ObserveQuitRequests(requested);
    public void SetShowsInDock(bool shows) => platform.SetShowsInDock(shows);
    public void ObserveReopenRequests(Func<bool>? requested) => platform.ObserveReopenRequests(requested);
    public void ObserveSuspension(Action<bool>? changed) => platform.ObserveSuspension(changed);
    public void ObserveTermination(Action? terminating) => platform.ObserveTermination(terminating);
    public void ObserveMemoryPressure(Action<bool>? warned) => platform.ObserveMemoryPressure(warned);

    private IPlatformTrayIcons Tray => (IPlatformTrayIcons)platform;
    private IPlatformNotifications Notifications => (IPlatformNotifications)platform;
    public PixelSize TrayIconPixelSize => Tray.TrayIconPixelSize;
    public float TrayIconScale => Tray.TrayIconScale;
    public bool ShowsTrayIcons => Tray.ShowsTrayIcons;
    public bool ShowsTitleWithoutImage => Tray.ShowsTitleWithoutImage;
    public IPlatformTrayIcon CreateTrayIcon(ITrayIconEvents events) => Tray.CreateTrayIcon(events);
    public bool CanShowNotifications => Notifications.CanShowNotifications;
    public PermissionSource? NotificationPermission => Notifications.NotificationPermission;
    public IPlatformNotification? ShowNotification(string title, string? body, INotificationEvents events) =>
        Notifications.ShowNotification(title, body, events);
    public string? ReadSetting(string key) => ((IPlatformSettingsStore)platform).ReadSetting(key);
    public void WriteSetting(string key, string? value) => ((IPlatformSettingsStore)platform).WriteSetting(key, value);
    public bool CanOpenUris => ((IPlatformUriLauncher)platform).CanOpenUris;
    public Task<bool> OpenUriAsync(Uri uri, IPlatformWindow? owner) => ((IPlatformUriLauncher)platform).OpenUriAsync(uri, owner);
    public void ObserveOpenRequests(Action<StorageItem[]>? requested) => ((IPlatformOpenRequests)platform).ObserveOpenRequests(requested);

#if TCODE_MACOS || TCODE_WINDOWS
    public void WatchScrollBars() => ((IPlatformScrollBarWatch)platform).WatchScrollBars();
#endif
#if TCODE_MACOS
    public void SetMenuBar(MenuBarItem[] items, Action<MenuEntry> invoke) => ((IPlatformMenuBar)platform).SetMenuBar(items, invoke);
    public string? RememberPath(string path) => ((IPlatformStorageAccess)platform).RememberPath(path);
    public Task<StorageItem?> RestoreAsync(string token, CancellationToken cancellationToken) =>
        ((IPlatformStorageAccess)platform).RestoreAsync(token, cancellationToken);
#elif TCODE_WINDOWS
    private IPlatformPermissions Permissions => (IPlatformPermissions)platform;
    public bool TryQuery(SystemPermission permission, out PermissionStatus status) => Permissions.TryQuery(permission, out status);
    public Task<PermissionStatus>? RequestAsync(SystemPermission permission, IPlatformWindow? window) =>
        Permissions.RequestAsync(permission, window);
    public void Watch(SystemPermission permission) => Permissions.Watch(permission);
    public bool CanOpenSettings(SystemPermission permission) => Permissions.CanOpenSettings(permission);
    public Task<bool> OpenSettingsAsync(SystemPermission permission) => Permissions.OpenSettingsAsync(permission);
#endif
}

internal sealed class WindowFrames(WindowHost host) : IWindowEvents
{
    internal static readonly WindowExtensionSlot<WindowFrames> Slot = new();
    private static readonly TimeSpan Interval = TimeSpan.FromMilliseconds(100);
    private IWindowEvents Target => host;
    private TimeSpan next;
    private bool delayed;
    internal bool Throttle { get; set; } = true;

    public void OnFrame(TimeSpan timestamp)
    {
        if (host.IsClosed) return;
        if (Throttle && !host.IsFocused && timestamp < next)
        {
            delayed = true;
            host.Window.RequestFrameAfter(next - timestamp);
            return;
        }
        delayed = false;
        next = timestamp + Interval;
        Target.OnFrame(timestamp);
    }

    private void Wake()
    {
        next = default;
        if (delayed && !host.IsClosed) host.Window.RequestFrame();
    }

    public void OnFocusChanged(bool focused)
    {
        if (focused) Wake();
        Target.OnFocusChanged(focused);
    }

    public void OnResize(Size size, float scale)
    {
        Wake();
        Target.OnResize(size, scale);
    }

    internal event Action? ClientPressed;
    public void OnPointer(in PointerEvent pointerEvent)
    {
        if (pointerEvent.Kind == PointerEventKind.Down) ClientPressed?.Invoke();
        Target.OnPointer(pointerEvent);
    }

    public void OnCloseRequested() => Target.OnCloseRequested();
    public void OnClosed() => Target.OnClosed();
    public bool OnKey(in KeyEvent keyEvent) => Target.OnKey(keyEvent);
    public void OnTextInput(ReadOnlySpan<char> text) => Target.OnTextInput(text);
    public void OnCompositionStart() => Target.OnCompositionStart();
    public void OnCompositionUpdate(ReadOnlySpan<char> text, int start, int length) => Target.OnCompositionUpdate(text, start, length);
    public void OnCompositionUpdate(ReadOnlySpan<char> text, int start, int length, ReadOnlySpan<CompositionClause> clauses) =>
        Target.OnCompositionUpdate(text, start, length, clauses);
    public void OnCompositionEnd() => Target.OnCompositionEnd();
    public bool OnTextCommand(TextCommand command, bool extendSelection) => Target.OnTextCommand(command, extendSelection);
    public string ReadText(int start, int length) => Target.ReadText(start, length);
    public void OnTextReplace(int start, int length, ReadOnlySpan<char> text) => Target.OnTextReplace(start, length, text);
    public void OnTextSelect(int anchor, int caret) => Target.OnTextSelect(anchor, caret);
    public Rect ReadTextBounds(int start, int length) => Target.ReadTextBounds(start, length);
    public int HitTestText(Point point) => Target.HitTestText(point);
    public void OnScroll(in ScrollEvent scrollEvent) => Target.OnScroll(scrollEvent);
    public void OnPinch(in PinchEvent pinchEvent) => Target.OnPinch(pinchEvent);
    public void OnStateChanged(WindowState state) => Target.OnStateChanged(state);
    public void OnRendererReset() => Target.OnRendererReset();
    public void OnMoved() => Target.OnMoved();
    public FrameHit HitTestFrame(Point position) => Target.HitTestFrame(position);
    public void OnPlacementChanged() => Target.OnPlacementChanged();
    public void OnMaterialSupportChanged() => Target.OnMaterialSupportChanged();
    public void OnEffectSupportChanged() => Target.OnEffectSupportChanged();
    public void OnSafeAreaChanged() => Target.OnSafeAreaChanged();
    public void OnOcclusionChanged(bool occluded) => Target.OnOcclusionChanged(occluded);
}
#endif
