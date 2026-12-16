using System.Runtime.InteropServices;

namespace Tcode;

public sealed partial class Workspace
{
    internal sealed partial class GtkPreview
    {
        [DllImport(WebKit)] private static extern nint webkit_web_context_new_ephemeral();
        [DllImport(WebKit)] private static extern nint webkit_network_proxy_settings_new(
            [MarshalAs(UnmanagedType.LPUTF8Str)] string origin, nint ignoreHosts);
        [DllImport(WebKit)] private static extern void webkit_web_context_set_network_proxy_settings(nint context, int mode, nint settings);
        [DllImport(WebKit)] private static extern void webkit_network_proxy_settings_free(nint settings);
        [DllImport(WebKit)] private static extern nint webkit_web_view_new_with_context(nint context);
        [DllImport(WebKit)] private static extern nint webkit_web_view_get_settings(nint view);
        [DllImport(WebKit)] private static extern void webkit_settings_set_enable_webrtc(nint settings, int enabled);

        private static nint CreateIsolatedGtkView(Uri proxy)
        {
            var context = webkit_web_context_new_ephemeral();
            if (context == 0) return 0;
            try
            {
                var settings = webkit_network_proxy_settings_new(proxy.GetLeftPart(UriPartial.Authority), 0);
                if (settings == 0) return 0;
                try { webkit_web_context_set_network_proxy_settings(context, 2 /* WEBKIT_NETWORK_PROXY_MODE_CUSTOM */, settings); }
                finally { webkit_network_proxy_settings_free(settings); }
                var view = webkit_web_view_new_with_context(context);
                if (view != 0) webkit_settings_set_enable_webrtc(webkit_web_view_get_settings(view), 0);
                return view;
            }
            finally { g_object_unref(context); }
        }
    }

    private sealed partial class ApplePreview
    {
        private const string Network = "/System/Library/Frameworks/Network.framework/Network";
        [DllImport(Network)] private static extern nint nw_endpoint_create_host(
            [MarshalAs(UnmanagedType.LPUTF8Str)] string host, [MarshalAs(UnmanagedType.LPUTF8Str)] string port);
        [DllImport(Network)] private static extern nint nw_proxy_config_create_http_connect(nint endpoint, nint tls);
        [DllImport(Network)] private static extern void nw_proxy_config_set_failover_allowed(nint config, byte allowed);

        private static bool SetIsolatedAppleProxy(nint configuration, Uri proxy)
        {
            // WKWebsiteDataStore.proxyConfigurations is available on macOS 14 and iOS 17.
            // An older engine cannot route all redirects, workers and subresources for this slot.
            var store = Send(objc_getClass("WKWebsiteDataStore"), "nonPersistentDataStore");
            if (store == 0 || (Send(store, "respondsToSelector:", sel_registerName("setProxyConfigurations:")) & 0xff) == 0)
                return false;
            var endpoint = nw_endpoint_create_host(proxy.Host, proxy.Port.ToString(System.Globalization.CultureInfo.InvariantCulture));
            if (endpoint == 0) return false;
            try
            {
                var networkProxy = nw_proxy_config_create_http_connect(endpoint, 0);
                if (networkProxy == 0) return false;
                try
                {
                    nw_proxy_config_set_failover_allowed(networkProxy, 0);
                    var configurations = Send(objc_getClass("NSArray"), "arrayWithObject:", networkProxy);
                    Send(store, "setProxyConfigurations:", configurations);
                    Send(configuration, "setWebsiteDataStore:", store);
                    return true;
                }
                finally { Send(networkProxy, "release"); }
            }
            finally { Send(endpoint, "release"); }
        }
    }
}
