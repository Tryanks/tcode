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
