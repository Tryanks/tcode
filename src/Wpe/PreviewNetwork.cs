using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace Fuju.WebView.Linux;

// A remote preview must use its own in-memory HTTP session. Every request,
// including redirects and subresources, uses that slot's authenticated route.
internal sealed class PreviewNetwork(Uri? proxy, Action<nint> initialize)
{
    private const string Library = "libWPEWebKit-2.0.so.1";
    private static readonly ConditionalWeakTable<WebViewOptions, PreviewNetwork> sessions = new();
    private Uri? Proxy => proxy;

    internal WebPage CreatePage()
    {
        var options = new WebViewOptions { PreferredBackend = WebViewBackendKind.WpeWebKit };
        sessions.Add(options, this);
        return new WebPage(options);
    }

    private static PreviewNetwork Settings(WebViewOptions options)
    {
        if (!sessions.TryGetValue(options, out var network) || options.UserDataFolder != null)
            throw new InvalidOperationException("Missing WPE preview configuration.");
        return network;
    }

    internal static nint CreateSession(WebViewOptions options)
    {
        if (Settings(options).Proxy is not { } route) return 0;
        var session = webkit_network_session_new_ephemeral();
        if (session == 0) throw new IOException("WPE did not create a private session.");
        try
        {
            nint settings = webkit_network_proxy_settings_new(route.GetLeftPart(UriPartial.Authority), 0);
            if (settings == 0) throw new IOException("WPE did not create proxy settings.");
            try { webkit_network_session_set_proxy_settings(session, 2, settings); }
            finally { webkit_network_proxy_settings_free(settings); }
            return session;
        }
        catch
        {
            unsafe { WpeNative.g_object_unref(session); }
            throw;
        }
    }

    internal static void Configure(WebViewOptions options, nint view)
    {
        var network = Settings(options);
        if (network.Proxy != null)
        {
            nint session = webkit_web_view_get_network_session(view);
            if (session == 0 || webkit_network_session_is_ephemeral(session) == 0)
                throw new IOException("A remote preview requires a private session.");
            webkit_settings_set_enable_webrtc(webkit_web_view_get_settings(view), 0);
        }
        webkit_settings_set_enable_fullscreen(webkit_web_view_get_settings(view), 0);
        network.Setup(view);
    }

    private void Setup(nint view) => initialize(view);

    [DllImport(Library)] private static extern nint webkit_network_session_new_ephemeral();
    [DllImport(Library)] private static extern int webkit_network_session_is_ephemeral(nint session);
    [DllImport(Library)] private static extern nint webkit_web_view_get_network_session(nint view);
    [DllImport(Library)] private static extern nint webkit_network_proxy_settings_new(
        [MarshalAs(UnmanagedType.LPUTF8Str)] string address, nint ignore);
    [DllImport(Library)] private static extern void webkit_network_session_set_proxy_settings(nint session, int mode, nint settings);
    [DllImport(Library)] private static extern void webkit_network_proxy_settings_free(nint settings);
    [DllImport(Library)] private static extern nint webkit_web_view_get_settings(nint view);
    [DllImport(Library)] private static extern void webkit_settings_set_enable_fullscreen(nint settings, int enabled);
    [DllImport(Library)] private static extern void webkit_settings_set_enable_webrtc(nint settings, int enabled);
}
