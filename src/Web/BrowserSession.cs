using System.Net;
using System.Runtime.InteropServices.JavaScript;
using System.Text;
using System.Text.Json.Nodes;

namespace Tcode;

internal static partial class BrowserSession
{
    private static readonly HttpClient Client = new()
    {
        BaseAddress = new Uri(JSHost.GlobalThis.GetPropertyAsJSObject("location")!.GetPropertyAsString("origin")!),
        Timeout = TimeSpan.FromSeconds(22)
    };

    internal static Uri Origin => Client.BaseAddress!;
    internal static string? Language => JSHost.GlobalThis.GetPropertyAsJSObject("navigator")?.GetPropertyAsString("language");
    internal static JsonObject Current { get; private set; } = new();
    internal static string HostId => (string)Current["host_id"]!;
    internal static string DeviceId => (string)Current["device_id"]!;
    internal static bool SignedIn => Current["device_id"] != null;
    internal static bool Setup => (bool?)Current["configured"] == false;
    private static string Family
    {
        get
        {
            var agent = JSHost.GlobalThis.GetPropertyAsJSObject("navigator")?.GetPropertyAsString("userAgent") ?? "";
            return agent.Contains("Edg/") ? "Edge" : agent.Contains("Firefox/") ? "Firefox" :
                agent.Contains("Chrome/") ? "Chrome" : agent.Contains("Safari/") ? "Safari" : "Browser";
        }
    }

    [JSImport("globalThis.location.reload")]
    internal static partial void Reload();

    private static async Task<JsonObject> State(CancellationToken cancel)
    {
        if (Origin.Scheme != Uri.UriSchemeHttps) throw new IOException("Tcode requires HTTPS.");
        return JsonNode.Parse(await Client.GetStringAsync("/auth/state", cancel).ConfigureAwait(false))!.AsObject();
    }

    internal static async Task<bool> CheckAsync(CancellationToken cancel)
    {
        var response = await State(cancel).ConfigureAwait(false);
        if (SignedIn && ((string?)response["device_id"] != DeviceId || (string?)response["host_id"] != HostId))
        {
            Reload();
            return false;
        }
        Current = response;
        return SignedIn;
    }

    internal static async Task<string?> SignInAsync(string password, CancellationToken cancel)
    {
        var request = new JsonObject
        {
            ["password"] = password, ["device_name"] = Family,
            ["platform"] = "Web", ["cookie"] = true
        };
        using var body = new StringContent(request.ToJsonString(), Encoding.UTF8, "application/json");
        using var response = await Client.PostAsync(Setup ? "/auth/setup" : "/auth/login", body, cancel).ConfigureAwait(false);
        if (response.StatusCode == HttpStatusCode.Conflict)
        {
            await CheckAsync(cancel).ConfigureAwait(false);
            return "conflict";
        }
        if (!response.IsSuccessStatusCode) return "failed";
        return await CheckAsync(cancel).ConfigureAwait(false) ? null : "network";
    }

    internal static async Task SignOutAsync(CancellationToken cancel)
    {
        using var body = new StringContent("{}", Encoding.UTF8, "application/json");
        using var response = await Client.PostAsync("/auth/logout", body, cancel).ConfigureAwait(false);
        response.EnsureSuccessStatusCode();
        BrowserStorage.ClearOutbox();
        DevicePreferences.Save(null, "navigation", "browser", HostId, DeviceId);
        Reload();
    }
}
