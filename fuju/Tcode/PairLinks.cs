using System.Diagnostics.CodeAnalysis;

namespace Tcode;

internal static class PairLinks
{
    private static readonly object gate = new();
    private static Action<string>? listener;
    private static string? waiting;

    internal static bool IsInvitation([NotNullWhen(true)] string? value)
        => value is { Length: > 0 and <= 1024 } && Uri.TryCreate(value, UriKind.Absolute, out var url)
            && url.Scheme == "tcode" && url.Host == "pair";

    // The editor validates the same versioned invitation fields as tcode_client::pairing::parse_pair_url.
    // The host still performs its own validation when it redeems the invitation.
    internal static bool CanPair(string input, bool requireGroup = false)
    {
        string value = input.Trim();
        if (!IsInvitation(value) || System.Text.Encoding.UTF8.GetByteCount(value) > 1024) return false;
        var fields = new Dictionary<string, string>();
        var routes = new List<string>();
        string query = new Uri(value, UriKind.Absolute).Query;
        if (query.Length == 0) return false;
        foreach (string field in query[1..].Split('&', StringSplitOptions.RemoveEmptyEntries))
        {
            var parts = field.Split('=', 2);
            string key = System.Net.WebUtility.UrlDecode(parts[0]);
            string content = parts.Length == 2 ? System.Net.WebUtility.UrlDecode(parts[1]) : "";
            if (key == "traverse") routes.Add(content);
            else if (key is "v" or "id" or "secret" or "group" or "space" or "relay" or "port")
                if (!fields.TryAdd(key, content)) return false;
        }
        static bool Secret(string? secret)
        {
            if (secret is not { Length: 22 } || !secret.All(c => char.IsAsciiLetterOrDigit(c) || c is '-' or '_')) return false;
            // The final base64url digit encodes two value bits and four zero padding bits.
            return secret[^1] is 'A' or 'Q' or 'g' or 'w';
        }
        static bool HttpUrl(string url) => Uri.TryCreate(url, UriKind.Absolute, out var parsed) &&
            parsed.Scheme is "http" or "https" && !string.IsNullOrEmpty(parsed.Host);
        if (fields.GetValueOrDefault("v") != "3" || fields.GetValueOrDefault("id") is not { Length: 64 } id ||
            !id.All(char.IsAsciiHexDigit) || !Secret(fields.GetValueOrDefault("secret"))) return false;
        if (fields.TryGetValue("space", out string? space) && (space.Length == 0 ||
            System.Text.Encoding.UTF8.GetByteCount(space) > 64 || space.Any(char.IsControl))) return false;
        if (fields.TryGetValue("group", out string? group) && (space != null || !Secret(group))) return false;
        if (requireGroup && group == null) return false;
        if (fields.TryGetValue("relay", out string? relay) && !HttpUrl(relay)) return false;
        if (routes.Count > 8 || !routes.All(route => route == "official" || HttpUrl(route) || route == "off" && routes.Count == 1)) return false;
        return fields.TryGetValue("port", out string? port) && ushort.TryParse(port, out ushort number) && number > 0 &&
            number.ToString(System.Globalization.CultureInfo.InvariantCulture) == port;
    }

    internal static void Receive(string? invitation)
    {
        if (!IsInvitation(invitation)) return;
        Action<string>? present;
        lock (gate)
        {
            present = listener;
            if (present == null) waiting = invitation;
        }
        present?.Invoke(invitation);
    }

    internal static void Listen(Action<string> show, CancellationToken lifetime)
    {
        string? invitation;
        lock (gate)
        {
            listener = show;
            invitation = waiting;
            waiting = null;
        }
        lifetime.Register(() => { lock (gate) { if (listener == show) listener = null; } });
        if (invitation != null) show(invitation);
#if !TCODE_BROWSER && !ANDROID && !IOS
        if (OperatingSystem.IsMacOS()) ApplePairLinks.InstallMac();
        if (OperatingSystem.IsWindows()) RegisterWindows();
#endif
    }

#if !TCODE_BROWSER && !ANDROID && !IOS
    [System.Runtime.Versioning.SupportedOSPlatform("windows")]
    private static void RegisterWindows()
    {
        var exe = Environment.ProcessPath;
        if (exe == null || !Path.GetFileName(exe).Equals("Tcode.exe", StringComparison.OrdinalIgnoreCase)) return;
        try
        {
            using var classes = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(@"Software\Classes");
            using var protocol = classes.CreateSubKey("tcode");
            using var command = protocol.CreateSubKey(@"shell\open\command");
            if (command.GetValue(null) is string current && !current.Equals($"\"{exe}\" \"%1\"", StringComparison.OrdinalIgnoreCase))
                return;
            protocol.SetValue("", "URL:Tcode machine invitation");
            protocol.SetValue("URL Protocol", "");
            command.SetValue("", $"\"{exe}\" \"%1\"");
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            System.Diagnostics.Trace.TraceWarning("Could not register the tcode URI handler: {0}", error.Message);
        }
    }
#endif
}

#if ANDROID
[Android.App.Activity(Exported = true, NoHistory = true, ExcludeFromRecents = true,
    Theme = "@android:style/Theme.Translucent.NoTitleBar")]
[Android.App.IntentFilter([Android.Content.Intent.ActionView!], Categories = [Android.Content.Intent.CategoryDefault!, Android.Content.Intent.CategoryBrowsable!],
    DataScheme = "tcode", DataHost = "pair")]
public sealed class PairInvitationActivity : Android.App.Activity
{
    protected override void OnCreate(Android.OS.Bundle? state)
    {
        base.OnCreate(state);
        if (PairLinks.IsInvitation(Intent?.DataString))
        {
            PairLinks.Receive(Intent.DataString);
            using var open = PackageManager?.GetLaunchIntentForPackage(PackageName!);
            if (open != null)
            {
                open.AddFlags(Android.Content.ActivityFlags.ClearTop | Android.Content.ActivityFlags.SingleTop);
                StartActivity(open);
            }
        }
        Finish();
    }
}
#endif
