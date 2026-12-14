using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class InstallProbe
{
    private static bool PackageName(string? name) => !string.IsNullOrEmpty(name) &&
        char.IsAsciiLetterOrDigit(name[0]) && name.All(c => char.IsAsciiLetterOrDigit(c) || "+._:-".Contains(c));

    internal static string? DebianOwner(string? output, string path)
    {
        if (output is null) return null;
        string? owner = null;
        foreach (var line in output.Split('\n'))
        {
            int split = line.LastIndexOf(": ", StringComparison.Ordinal);
            if (split < 0 || line[(split + 2)..].TrimEnd('\r') != path) continue;
            string name = line[..split];
            if (!PackageName(name) || owner is not null && name != owner) return null;
            owner = name;
        }
        return owner;
    }

    internal static string? AptCandidate(string text)
    {
        var row = text.Split('\n').Select(line => line.Trim()).FirstOrDefault(line => line.StartsWith("Candidate:", StringComparison.Ordinal));
        if (row is null) throw Unread("apt-cache");
        string version = row["Candidate:".Length..].Trim();
        if (version == "(none)") return null;
        if (version.Length == 0 || version.Any(char.IsWhiteSpace)) throw Unread("apt-cache");
        return version.Split(':', 2)[^1];
    }

    private HarnessCommand? Terminal(string program, params IEnumerable<string> args)
    {
        if (Find(program, args) is not { } target) return null;
        var privilege = Find("sudo") ?? Find("doas");
        return privilege?.Append(target.Arguments.Prepend(target.Program)) ?? target;
    }

    private async Task<Installation?> SystemAsync()
    {
        if (actual.StartsWith("/nix/store/", StringComparison.Ordinal)) return new("nix");
        if (OperatingSystem.IsWindows()) return Scoop() ?? Chocolatey() ?? await WingetAsync();
        if (!OperatingSystem.IsLinux()) return null;
        foreach (var path in new[] { actual, binary }.Distinct())
        {
            var name = DebianOwner(await OutputAsync("dpkg-query", "--search", "--", path), path);
            if (name is not null)
            {
                string? flags = await OutputAsync("dpkg-query", "--show", "--showformat",
                    "${db:Status-Want} ${db:Status-Status}\n", "--", name);
                if (flags != "install installed") return new("apt");
                var query = Find("apt-cache", "policy", "--", name);
                return new("apt", Terminal("apt-get", "install", "--only-upgrade", "--", name), query is null ? null :
                    async token =>
                    {
                        var local = query with { Environment = new Dictionary<string, string>(query.Environment) { ["LC_ALL"] = "C" } };
                        return AptCandidate((await local.RunAsync(token)).RequireSuccess());
                    }, true);
            }
            var rpm = await OutputAsync("rpm", "-qf", "--queryformat", "%{NAME}\n", "--", path);
            if (rpm is not null && PackageName(rpm))
                return new("rpm", Terminal("dnf", "upgrade", "--", rpm) ?? Terminal("yum", "upgrade", "--", rpm)
                    ?? Terminal("zypper", "update", "--", rpm), Terminal: true);
            if (PackageName(await OutputAsync("pacman", "-Qoq", "--", path))) return new("pacman");
            var apk = await OutputAsync("apk", "info", "--who-owns", "--quiet", "--", path);
            if (apk is null || !PackageName(apk) || await OutputAsync("apk", "info", "--installed", "--", apk) != apk) continue;
            var world = Read("/etc/apk/world");
            if (world is null || world.Split('\n').Select(line => line.Split('#')[0].Trim())
                .Any(row => row.Split(['@', '=', '<', '>', '~'])[0] == apk && row.IndexOfAny(['=', '<', '>', '~']) >= 0))
                return new("apk");
            var list = Find("apk", "version", "--", apk)!;
            return new("apk", Terminal("apk", "upgrade", "--", apk), async token =>
            {
                var text = (await list.RunAsync(token)).RequireSuccess();
                foreach (var line in text.Split('\n'))
                {
                    var fields = line.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);
                    if (fields is [var id, "<" or "=" or ">", var latest, ..] && id.StartsWith(apk + "-", StringComparison.Ordinal) &&
                        id.Length > apk.Length + 1 && char.IsAsciiDigit(id[apk.Length + 1]) && char.IsAsciiDigit(latest[0])) return latest;
                }
                return null;
            }, true);
        }
        return null;
    }

    private Installation? Scoop()
    {
        var user = environment.Variable("SCOOP") ?? (home is null ? null : Path.Combine(home, "scoop"));
        var global = environment.Variable("SCOOP_GLOBAL") ??
            (environment.Variable("ProgramData") is { } programData ? Path.Combine(programData, "scoop") : null);
        foreach (var root in new[] { user, global }.OfType<string>())
        {
            if (Canonical(Path.Combine(root, "apps")) is not { } apps) continue;
            var selected = actual;
            if (Same(Path.GetDirectoryName(binary), Path.Combine(root, "shims")))
            {
                string? target = Read(Path.ChangeExtension(binary, "shim"))?.Split('\n').Select(line => line.Split('=', 2))
                    .FirstOrDefault(row => row.Length == 2 && row[0].Trim() == "path")?[1].Trim().Trim('"');
                if (Canonical(target) is not { } real) continue;
                selected = real;
            }
            if (!In(selected, apps) || Path.GetRelativePath(apps, selected).Split(Path.DirectorySeparatorChar) is not
                [var name, var version, _, ..] || !PackageName(name)) continue;
            var info = ParseObject(Read(Path.Combine(apps, name, version, "install.json")));
            if (info.Text("architecture") is null || ParseObject(Read(Path.Combine(apps, name, version, "manifest.json"))).Text("version") is null)
                continue;
            if (info.Flag("hold")) return new("scoop");
            var command = Find("scoop", root == global ? ["update", "--global", name] : ["update", name]);
            if (user is not null && info.Text("bucket") is { } bucket && PackageName(bucket))
                foreach (var directory in new[] { "bucket", "" })
                {
                    var path = Path.Combine(user, "buckets", bucket, directory, name + ".json");
                    if (!File.Exists(path)) continue;
                    return new("scoop", command, async token =>
                        (await AccountStatus.ReadAsync(path, token)).Text("version") ?? throw Unread(path), true);
                }
            return new("scoop", command, Terminal: true);
        }
        return null;
    }

    private Installation? Chocolatey()
    {
        var root = environment.Variable("ChocolateyInstall") ??
            (environment.Variable("ProgramData") is { } programData ? Path.Combine(programData, "chocolatey") : null);
        if (root is null || Canonical(Path.Combine(root, "lib")) is not { } lib || !In(actual, lib)) return null;
        var name = Path.GetRelativePath(lib, actual).Split(Path.DirectorySeparatorChar)[0];
        if (!PackageName(name) || Read(Path.Combine(lib, name, name + ".nuspec")) is not { } xml ||
            xml.Split("<id>", 2) is not [_, var rest] || rest.Split("</id>", 2) is not [var id, _] ||
            !id.Trim().Equals(name, StringComparison.OrdinalIgnoreCase)) return null;
        return new("chocolatey", Find("choco", "upgrade", name), Terminal: true);
    }

    private async Task<Installation?> WingetAsync()
    {
        const string suffix = "_Microsoft.Winget.Source_8wekyb3d8bbwe";
        for (var dir = new FileInfo(actual).Directory; dir is not null; dir = dir.Parent)
        {
            if (!dir.Name.EndsWith(suffix, StringComparison.OrdinalIgnoreCase) || !File.Exists(Path.Combine(dir.FullName, dir.Name + ".db"))) continue;
            var name = dir.Name[..^suffix.Length];
            if (!PackageName(name)) continue;
            var output = await OutputAsync("winget", "list", "--id", name, "--exact", "--source", "winget", "--disable-interactivity");
            if (output?.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries).Contains(name, StringComparer.OrdinalIgnoreCase) != true)
                continue;
            return new("winget", Find("winget", "upgrade", "--id", name, "--exact", "--source", "winget"), Terminal: true);
        }
        return null;
    }
}
