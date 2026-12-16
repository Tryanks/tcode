using System.Diagnostics;

namespace Tcode.Host.Providers;

internal static class WindowsLaunch
{
    public static void Resolve(ProcessStartInfo start, string path)
    {
        string name = start.FileName;
        var directories = path.Split(';', StringSplitOptions.RemoveEmptyEntries)
            .Select(part => part.Trim('"')).Where(Path.IsPathFullyQualified).ToArray();
        IEnumerable<string> candidates = Path.GetDirectoryName(name) is { Length: > 0 }
            ? [Path.GetFullPath(name)] : directories.Select(folder => Path.Combine(folder, name));
        foreach (var candidate in candidates)
        {
            string[] choices = Path.HasExtension(candidate) ? [candidate] : [candidate + ".exe", candidate + ".cmd"];
            foreach (var choice in choices)
            {
                if (!File.Exists(choice)) continue;
                if (choice.EndsWith(".cmd", StringComparison.OrdinalIgnoreCase))
                    ResolveShim(start, choice, directories);
                else if (choice.EndsWith(".exe", StringComparison.OrdinalIgnoreCase) ||
                         choice.EndsWith(".com", StringComparison.OrdinalIgnoreCase))
                    start.FileName = choice;
                else
                    throw new InvalidOperationException($"Select a native executable for {name}.");
                return;
            }
        }
        throw new FileNotFoundException($"Cannot find {name}. Check PATH or select a harness executable.", name);
    }

    private static void ResolveShim(ProcessStartInfo start, string shim, string[] directories)
    {
        var folder = Path.GetDirectoryName(shim)!;
        foreach (string line in File.ReadLines(shim).Select(line => line.Trim()))
        {
            if (line.Length <= 4 || !line.EndsWith("\" %*", StringComparison.Ordinal)) continue;
            int begin = line.LastIndexOf('"', line.Length - 5);
            if (begin < 0) continue;
            string path = line[(begin + 1)..^4];
            string? relative = path switch
            {
                _ when path.StartsWith(@"%dp0%\", StringComparison.OrdinalIgnoreCase) => path[6..],
                _ when path.StartsWith(@"%~dp0\", StringComparison.OrdinalIgnoreCase) => path[6..],
                _ => null
            };
            if (string.IsNullOrEmpty(relative) || relative.Contains('%')) continue;
            string file = Path.GetFullPath(relative.Replace('\\', Path.DirectorySeparatorChar), folder);
            if (!File.Exists(file)) continue;
            if (file.EndsWith(".exe", StringComparison.OrdinalIgnoreCase))
            {
                start.FileName = file;
                return;
            }
            string launcher = line[..begin].TrimEnd();
            if (!launcher.EndsWith("\"%_prog%\"", StringComparison.OrdinalIgnoreCase) &&
                !launcher.EndsWith("\\node.exe\"", StringComparison.OrdinalIgnoreCase) &&
                !launcher.Equals("node", StringComparison.OrdinalIgnoreCase))
                continue;
            start.FileName = directories.Prepend(folder).Select(dir => Path.Combine(dir, "node.exe"))
                .FirstOrDefault(File.Exists) ?? throw new FileNotFoundException($"node.exe is required by {shim}.");
            start.ArgumentList.Add(file);
            return;
        }
        throw new InvalidOperationException($"Unsupported launcher {shim}. Select the harness executable directly.");
    }
}
