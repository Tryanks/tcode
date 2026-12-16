using System.Globalization;
using System.Text.RegularExpressions;

namespace Tcode;

internal sealed record ThreadAnchor(string Thread, string? Machine, long? Position)
{
    internal static ThreadAnchor? Parse(string address)
    {
        const string scheme = "tcode-thread://";
        if (!address.StartsWith(scheme, StringComparison.OrdinalIgnoreCase)) return null;
        var parts = address[scheme.Length..].Split('#', 2);
        var target = parts[0].Split('@', 2);
        if (target.Any(string.IsNullOrWhiteSpace)) return null;
        long? position = parts.Length == 2 &&
            long.TryParse(parts[1], NumberStyles.None, CultureInfo.InvariantCulture, out var at) ? at : null;
        return new(target[0], target.Length > 1 ? target[1] : null, position);
    }
}

internal sealed partial record MarkdownFile(string Path)
{
    internal bool Network => Path.StartsWith("//") || Path.StartsWith(@"\\");

    [GeneratedRegex(@"(?:#L[0-9]+(?:-L?[0-9]+)?|:[0-9]+(?::[0-9]+)?)\z", RegexOptions.CultureInvariant)]
    private static partial Regex Location();

    private static bool Drive(string path) =>
        path.Length > 2 && char.IsAsciiLetter(path[0]) && path[1] == ':' && path[2] is '/' or '\\';

    internal static MarkdownFile? Parse(string address)
    {
        if (string.IsNullOrWhiteSpace(address)) return null;
        string path;
        if (address.StartsWith("file://", StringComparison.OrdinalIgnoreCase))
        {
            if (!Uri.TryCreate(address, UriKind.Absolute, out var file) || !file.IsFile || file.UserInfo.Length > 0) return null;
            path = Uri.UnescapeDataString(file.AbsolutePath);
            if (file.Host.Length > 0 && !file.Host.Equals("localhost", StringComparison.OrdinalIgnoreCase))
                path = $"//{file.Host}{path}";
            else if (path.StartsWith('/') && Drive(path[1..])) path = path[1..];
        }
        else
        {
            path = Uri.UnescapeDataString(address);
            if (!Drive(path) && (path.Contains("://") || Uri.TryCreate(WithoutLocation(path), UriKind.Absolute, out var uri)
                && !uri.IsFile)) return null;
        }
        return path.Length > 0 && !path.Any(char.IsControl) ? new(path) : null;
    }

    private static string WithoutLocation(string path)
    {
        while (Location().Match(path) is { Success: true } location)
            path = path[..location.Index];
        return path;
    }

    internal string? Resolve(string cwd, string? home, bool local)
    {
        string? result;
        string candidate = Path;
        do
        {
            result = Absolute(candidate, cwd, home);
            if (local && result != null && System.IO.Path.Exists(result)) break;
            if (Location().Match(candidate) is not { Success: true } location) break;
            candidate = candidate[..location.Index];
        }
        while (candidate.Length > 0);
        return result;
    }

    private static string? Absolute(string path, string cwd, string? home)
    {
        if (path.StartsWith("~/") || path.StartsWith("~\\"))
        {
            if (string.IsNullOrEmpty(home)) return null;
            path = home.TrimEnd('/', '\\') + "/" + path[2..];
        }
        else if (!path.StartsWith('/') && !path.StartsWith(@"\\") && !Drive(path))
        {
            if (string.IsNullOrEmpty(cwd)) return null;
            path = cwd.TrimEnd('/', '\\') + "/" + path;
        }

        // Paths belong to the host. A browser on Unix can be viewing a Windows checkout and vice versa.
        bool network = path.StartsWith("//") || path.StartsWith(@"\\");
        bool windows = Drive(path) || path.StartsWith(@"\\");
        if (windows) path = path.Replace('\\', '/');
        string prefix = network ? "//" : windows ? path[..3] : "/";
        if (!path.StartsWith(prefix, StringComparison.Ordinal)) return null;
        var parts = new List<string>();
        foreach (string part in path[prefix.Length..].Split('/', StringSplitOptions.RemoveEmptyEntries))
        {
            if (part == ".") continue;
            if (part == "..")
            {
                if (parts.Count > (network ? 2 : 0)) parts.RemoveAt(parts.Count - 1);
            }
            else parts.Add(part);
        }
        string normalized = prefix + string.Join('/', parts);
        return windows ? normalized.Replace('/', '\\') : normalized;
    }
}
