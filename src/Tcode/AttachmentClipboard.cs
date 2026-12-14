using Fuju;
using Fuju.Platform;

namespace Tcode;

internal static class AttachmentClipboard
{
    internal static async Task<StorageItem[]> Read(IClipboard clipboard, bool system, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
#if !TCODE_BROWSER && !IOS && !ANDROID
        if (system && OperatingSystem.IsWindows() && WindowsClipboard.Read() is { Length: > 0 } windows)
            return windows;
        if (system && OperatingSystem.IsMacOS() && AppleClipboard.Read() is { Length: > 0 } mac)
            return mac;
#elif IOS
        if (system && AppleClipboard.Read() is { Length: > 0 } ios) return ios;
#elif ANDROID
        if (system && AndroidClipboard.Read() is { Length: > 0 } android) return android;
#endif
        if (!OperatingSystem.IsBrowser() && !OperatingSystem.IsAndroid() && !OperatingSystem.IsIOS())
        {
            var paths = Paths(await clipboard.GetFormatAsync("text/uri-list", cancel));
            if (paths.Length > 0) return paths;
#if !TCODE_BROWSER && !IOS && !ANDROID
            if (OperatingSystem.IsLinux())
            {
                paths = Paths(await clipboard.GetFormatAsync("x-special/gnome-copied-files", cancel));
                if (paths.Length > 0) return paths;
                if (system)
                    foreach (string type in new[] { "image/png", "image/jpeg", "image/gif", "image/webp", "image/bmp", "image/tiff" })
                        if (await clipboard.HasFormatAsync(type, cancel) && LinuxClipboard.Read(type) is { } image)
                            return [image];
            }
#endif
        }
        return [];
    }

    internal static StorageItem[] Paths(string? listing)
    {
        if (string.IsNullOrWhiteSpace(listing)) return [];
        var files = new List<StorageItem>();
        var seen = new HashSet<string>(OperatingSystem.IsWindows() ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal);
        foreach (string line in listing.Split(['\r', '\n'], StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
        {
            if (!line.StartsWith("file:", StringComparison.OrdinalIgnoreCase) || !Uri.TryCreate(line, UriKind.Absolute, out var uri) ||
                !uri.IsFile || uri.IsUnc || !uri.IsLoopback || uri.Query.Length > 0 || uri.Fragment.Length > 0 ||
                !Path.IsPathFullyQualified(uri.LocalPath) || !seen.Add(uri.LocalPath)) continue;
            files.Add(StorageItem.FromPath(uri.LocalPath));
        }
        return files.ToArray();
    }
}
