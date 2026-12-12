#if TCODE_DESKTOP && !TCODE_WINDOWS && !TCODE_MACOS
using Fuju;
using Fuju.Imaging;
using Fuju.Platform;
using Fuju.Typography;

namespace Tcode;

// Keep Fuju in charge of the display, input and system services. Each native window owns its glyph textures.
internal sealed class LinuxTextPlatform(IPlatform inner, LinuxTextSystem text) : IPlatform, IPlatformNotifications, IPlatformSettingsStore, IPlatformTrayIcons, IPlatformUriLauncher, IPlatformOpenRequests
{
    public ITextSystem TextSystem => inner.TextSystem;
    public IClipboard? Clipboard => inner.Clipboard;
    public IImageDecoder? ImageDecoder => inner.ImageDecoder;
    public KeyModifiers PrimaryModifier => inner.PrimaryModifier;
    public bool OpensContextMenuOnRelease => inner.OpensContextMenuOnRelease;
    public ScrollProfile WheelScrollProfile => inner.WheelScrollProfile;
    public SystemAppearance Appearance => inner.Appearance;
    public bool RunsWithoutWindows => inner.RunsWithoutWindows;
    public bool HasWindows => inner.HasWindows;
    public bool HasWindowButtons => inner.HasWindowButtons;
    public bool SupportsMultipleWindows => inner.SupportsMultipleWindows;
    public bool HasDock => inner.HasDock;
    public IPlatformWindow CreateWindow(in WindowOptions options, IWindowEvents events) =>
        new LinuxTextWindow(inner.CreateWindow(options, events), text);
    public void Run(Action onReady) => inner.Run(onReady);
    public void Quit() => inner.Quit();
    public void Post(Action action) => inner.Post(action);
    public void ObserveAppearance(Action? changed) => inner.ObserveAppearance(changed);
    public void ObserveQuitRequests(Action? requested) => inner.ObserveQuitRequests(requested);
    public void SetShowsInDock(bool shows) => inner.SetShowsInDock(shows);
    public void ObserveReopenRequests(Func<bool>? requested) => inner.ObserveReopenRequests(requested);

    public bool CanShowNotifications => ((IPlatformNotifications)inner).CanShowNotifications;
    public IPlatformNotification? ShowNotification(string title, string? body, INotificationEvents events) => ((IPlatformNotifications)inner).ShowNotification(title, body, events);

    public string? ReadSetting(string key) => ((IPlatformSettingsStore)inner).ReadSetting(key);
    public void WriteSetting(string key, string? value) => ((IPlatformSettingsStore)inner).WriteSetting(key, value);

    public PixelSize TrayIconPixelSize => ((IPlatformTrayIcons)inner).TrayIconPixelSize;
    public float TrayIconScale => ((IPlatformTrayIcons)inner).TrayIconScale;
    public bool ShowsTrayIcons => ((IPlatformTrayIcons)inner).ShowsTrayIcons;
    public bool ShowsTitleWithoutImage => ((IPlatformTrayIcons)inner).ShowsTitleWithoutImage;
    public IPlatformTrayIcon CreateTrayIcon(ITrayIconEvents events) => ((IPlatformTrayIcons)inner).CreateTrayIcon(events);

    public bool CanOpenUris => ((IPlatformUriLauncher)inner).CanOpenUris;
    public Task<bool> OpenUriAsync(Uri uri, IPlatformWindow? owner) => ((IPlatformUriLauncher)inner).OpenUriAsync(uri, owner is LinuxTextWindow window ? window.Inner : owner);

    public void ObserveOpenRequests(Action<StorageItem[]>? requested) => ((IPlatformOpenRequests)inner).ObserveOpenRequests(requested);
}
#endif
