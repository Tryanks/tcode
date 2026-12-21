using System.Globalization;
using System.Text.Json.Nodes;

namespace Tcode.Host;

internal sealed record ForgeRepository(string Kind, string Host, string Repository)
{
    internal PullKey Key(ulong number) => new(Host, Repository, number);
}

internal sealed record PullKey(string Host, string Repository, ulong Number)
{
    internal static PullKey Parse(JsonNode? node)
    {
        if (node is not JsonObject value || !ulong.TryParse(value["number"]?.ToString(), CultureInfo.InvariantCulture, out var number)
            || number == 0) throw Invalid();
        return new(value.Required("host").Trim().ToLowerInvariant(), value.Required("repository").Trim().ToLowerInvariant(), number);
    }

    internal static ProtocolException Invalid() => new("pull_request_invalid_reference", "Enter a pull request URL or positive number.");
    internal JsonObject ToJson() => new() { ["host"] = Host, ["repository"] = Repository, ["number"] = Number };
    public override string ToString() => $"{Host}/{Repository}#{Number}";

    internal string Page(string kind)
    {
        if (kind == "azure")
        {
            var parts = Repository.Split('/');
            return $"https://{Host}/{Uri.EscapeDataString(parts[0])}/_git/{Uri.EscapeDataString(parts[1])}/pullrequest/{Number}";
        }
        var segment = kind switch
        {
            "gitlab" => "-/merge_requests", "forgejo" or "gitea" => "pulls",
            "bitbucket" => "pull-requests", "github" => "pull", _ => throw Invalid()
        };
        return $"https://{Host}/{Repository}/{segment}/{Number}";
    }

    internal string FileUrl(string kind, string revision, string path)
    {
        revision = Uri.EscapeDataString(revision);
        if (kind == "azure")
            return $"{Page(kind).Split("/pullrequest/")[0]}?path={Uri.EscapeDataString("/" + path)}&version=GC{revision}";
        var segment = kind switch { "gitlab" => "-/blob", "forgejo" or "gitea" => "src/commit", "bitbucket" => "src", _ => "blob" };
        return $"https://{Host}/{Repository}/{segment}/{revision}/{string.Join('/', path.Split('/').Select(Uri.EscapeDataString))}";
    }
}

internal sealed class ForgeHosts
{
    private readonly Dictionary<string, string> known = new(StringComparer.Ordinal);
    internal ForgeHosts(JsonObject settings)
    {
        foreach (var field in new[] { "status", "hosts" })
        {
            if (settings["source_control"]?[field] is not JsonObject list) continue;
            foreach (var (name, entry) in list)
                if ((string?)entry?["kind"] is { } kind && ValidAuthority(name, kind))
                    known[name.ToLowerInvariant()] = kind;
        }
    }

    internal static string Normalize(string raw, string kind)
    {
        var host = raw.Trim().TrimEnd('/').ToLowerInvariant();
        if (host.StartsWith("https://", StringComparison.Ordinal)) host = host[8..];
        else if (host.StartsWith("http://", StringComparison.Ordinal)) host = host[7..];
        if (kind == "azure")
        {
            var parts = host.Split('/');
            if (parts[0] == "dev.azure.com") host = parts.Length < 2 ? "" : $"dev.azure.com/{parts[1]}";
            else if (parts[0].EndsWith(".visualstudio.com", StringComparison.Ordinal))
                host = "dev.azure.com/" + parts[0][..^".visualstudio.com".Length];
            else host = $"dev.azure.com/{host}";
        }
        if (!ValidAuthority(host, kind))
            throw new ProtocolException("invalid_host", "The address does not match the source control host kind.");
        return host;
    }

    private static bool ValidAuthority(string authority, string kind)
    {
        var segments = authority.Split('/');
        var domain = segments[0].Split(':');
        bool validDomain = domain[0].Length <= 253 && domain[0].Split('.').All(ValidLabel);
        if (!validDomain || domain.Length > 2 || domain.Length == 2 &&
            (!ushort.TryParse(domain[1], NumberStyles.None, CultureInfo.InvariantCulture, out var port) || port == 0)) return false;
        return kind switch
        {
            "github" => segments.Length == 1 && domain.Length == 1,
            "gitlab" => segments.Length == 1,
            "forgejo" or "gitea" => segments.Skip(1).All(part => ValidComponent(part, "~")),
            "bitbucket" => authority == "bitbucket.org",
            "azure" => segments is ["dev.azure.com", var org] && org.Length <= 50 && ValidLabel(org),
            _ => false
        };

        static bool ValidLabel(string part) => part.Length is > 0 and <= 63 && !part.StartsWith('-') && !part.EndsWith('-')
            && part.All(c => char.IsAsciiLetterOrDigit(c) || c == '-');
    }

    private static bool ValidComponent(string value, string extra = "")
        => value is not ("" or "." or "..") && value.All(c => char.IsAsciiLetterOrDigit(c) || c is '-' or '_' or '.' || extra.Contains(c));

    internal string? Kind(string host)
    {
        if (known.TryGetValue(host, out var kind)) return kind;
        var domain = host.Split('/', ':')[0];
        kind = domain switch
        {
            "github.com" => "github", "gitlab.com" => "gitlab", "codeberg.org" => "forgejo",
            "gitea.com" => "gitea", "bitbucket.org" => "bitbucket", "dev.azure.com" => "azure",
            _ => domain.Split('.').FirstOrDefault(part => part is "github" or "gitlab" or "gitea" or "forgejo")
        };
        return kind != null && ValidAuthority(host, kind) ? kind : null;
    }

    internal string RequireKind(string host) => Kind(host) ?? throw new ProtocolException("pull_request_unknown_host",
        $"Choose a source control host kind for {host}.");

    internal ForgeRepository Selector(string host, string name)
    {
        host = host.ToLowerInvariant().Trim();
        var kind = RequireKind(host);
        var raw = name.Trim().TrimEnd('/').ToLowerInvariant();
        if (raw.StartsWith("https://", StringComparison.Ordinal)) raw = raw[8..];
        else if (raw.StartsWith("http://", StringComparison.Ordinal)) raw = raw[7..];
        if (raw.StartsWith(host + "/", StringComparison.Ordinal)) raw = raw[(host.Length + 1)..];
        if (kind == "azure") raw = raw.Replace("/_git/", "/", StringComparison.Ordinal);
        if (kind != "azure" && raw.EndsWith(".git", StringComparison.Ordinal)) raw = raw[..^4];
        var components = raw.Split('/');
        if (components.Length < 2 || components.Length > 2 && kind != "gitlab" || !components.All(Valid))
            throw PullKey.Invalid();
        return new(kind, host, raw);

        bool Valid(string part) => kind == "azure"
            ? !string.IsNullOrWhiteSpace(part) && part is not ("." or "..") && !part.Any(c => char.IsControl(c) || c == '\\')
            : ValidComponent(part) && (kind != "gitlab" || !part.StartsWith('-'));
    }

    internal PullKey ParseUrl(string value)
    {
        if (!Uri.TryCreate(value.Trim(), UriKind.Absolute, out var uri) || uri.Scheme is not ("http" or "https")
            || uri.UserInfo.Length != 0 || value.Contains('\\')) throw PullKey.Invalid();
        var (host, path) = Route(uri, ssh: false);
        if (path.Length < 3) throw PullKey.Invalid();
        var marker = RequireKind(host) switch
        {
            "github" => "pull", "gitlab" => "merge_requests", "gitea" or "forgejo" => "pulls",
            "bitbucket" => "pull-requests", "azure" => "pullrequest", _ => throw PullKey.Invalid()
        };
        var at = marker switch
        {
            "merge_requests" => Array.FindLastIndex(path, part => part == marker),
            "pullrequest" when path[0] != "_git" => 3,
            _ => 2
        };
        if (at < 2 || at + 1 >= path.Length || path[at] != marker || !ulong.TryParse(path[at + 1], NumberStyles.None,
                CultureInfo.InvariantCulture, out var number) || number == 0) throw PullKey.Invalid();
        var repository = marker == "merge_requests" && path[at - 1] == "-" ? path[..(at - 1)] : path[..at];
        return Selector(host, Name(host, repository)).Key(number);
    }

    private (string Host, string[] Parts) Route(Uri uri, bool ssh)
    {
        var host = ssh ? uri.Host : uri.Authority;
        var parts = uri.AbsolutePath.Split('/', StringSplitOptions.RemoveEmptyEntries)
            .Select(s => Uri.UnescapeDataString(s).ToLowerInvariant()).ToArray();
        if (parts.Length == 0 || parts.Any(s => s.Contains('/') || s.Contains('\\'))) throw PullKey.Invalid();
        if (host == "dev.azure.com") return ($"dev.azure.com/{parts[0]}", parts[1..]);
        if (host is "ssh.dev.azure.com" or "vs-ssh.visualstudio.com" && parts is ["v3", var org, var project, var name])
            return ($"dev.azure.com/{org}", [project, "_git", name]);
        if (host.EndsWith(".visualstudio.com", StringComparison.Ordinal))
            return ("dev.azure.com/" + host[..^".visualstudio.com".Length], parts[0] == "defaultcollection" ? parts[1..] : parts);
        if (ssh)
        {
            var matches = known.Keys.Where(h => h.Split('/', ':')[0] == host).ToArray();
            if (matches.Length > 1) throw PullKey.Invalid();
            if (matches.Length == 1) host = matches[0];
            if (Kind(host) is "gitea" or "forgejo" && parts.Length >= 2) return (host, parts[^2..]);
        }
        else
        {
            foreach (var key in known.Keys.Where(s => s.StartsWith(host + "/", StringComparison.Ordinal)).OrderByDescending(s => s.Length))
            {
                var mount = key.Split('/')[1..];
                if (parts.AsSpan().StartsWith(mount)) return (key, parts[mount.Length..]);
            }
        }
        return (host, parts);
    }

    private static string Name(string host, string[] path) =>
        host.StartsWith("dev.azure.com/", StringComparison.Ordinal) ? path switch
        {
            [var project, "_git", var name] => $"{project}/{name}",
            ["_git", var name] => $"{name}/{name}",
            _ => throw PullKey.Invalid()
        } : string.Join('/', path);

    private ForgeRepository? Remote(string value)
    {
        if (!value.Contains("://", StringComparison.Ordinal))
        {
            var colon = value.IndexOf(':');
            if (colon <= 0) return null;
            value = "ssh://" + value[..colon] + "/" + value[(colon + 1)..];
        }
        if (!Uri.TryCreate(value, UriKind.Absolute, out var uri) || uri.Scheme is not ("ssh" or "https" or "http")) return null;
        try
        {
            var (host, parts) = Route(uri, uri.Scheme == "ssh");
            return Selector(host, Name(host, parts));
        }
        catch (ProtocolException) { return null; }
    }

    internal async Task<Dictionary<string, ForgeRepository?>> RemotesAsync(GitProcess git)
    {
        var remotes = new Dictionary<string, ForgeRepository?>(StringComparer.Ordinal);
        foreach (var line in (await git.ReadAsync("remote", "-v")).Split('\n'))
        {
            var sep = line.IndexOf('\t');
            if (sep < 1 || !line.EndsWith(" (fetch)", StringComparison.Ordinal)) continue;
            remotes[line[..sep]] = Remote(line[(sep + 1)..^8]);
        }
        return remotes;
    }

    internal async Task<ForgeRepository?> RepositoryAsync(GitProcess git,
        Dictionary<string, ForgeRepository?>? remotes = null, bool githubOnly = false)
    {
        if (Environment.GetEnvironmentVariable("GH_REPO") is { Length: > 0 } value)
        {
            var parts = value.Split('/');
            var host = parts.Length == 3 ? parts[0] : Environment.GetEnvironmentVariable("GH_HOST") ?? "github.com";
            try
            {
                if (Kind(host) == "github") return Selector(host, value);
            }
            catch (ProtocolException) { }
        }
        remotes ??= await RemotesAsync(git);
        var github = remotes.Where(pair => pair.Value?.Kind == "github")
            .OrderBy(pair => pair.Key.ToLowerInvariant() switch { "upstream" => 0, "github" => 1, "origin" => 2, _ => 3 }).ToArray();
        if (github.Length != 0)
        {
            foreach (var pair in github)
            {
                if (await git.OptionalAsync("config", "--get", $"remote.{pair.Key}.gh-resolved") is not { } marked) continue;
                if (marked == "base") return pair.Value;
                try { return Selector(pair.Value!.Host, marked); }
                catch (ProtocolException) { }
            }
            var domain = remotes.GetValueOrDefault("origin") is { Kind: "github" } origin ? origin.Host : github[0].Value!.Host;
            return github.First(pair => pair.Value?.Host == domain).Value;
        }
        if (githubOnly) return null;
        return remotes.Where(pair => pair.Value != null)
            .OrderBy(pair => pair.Value!.Kind switch { "forgejo" or "gitea" => 1, "gitlab" => 2, "bitbucket" => 3, _ => 4 })
            .ThenBy(pair => pair.Key switch { "upstream" => 0, "origin" => 1, _ => 2 })
            .Select(pair => pair.Value).FirstOrDefault();
    }
}
