namespace Tcode.Host;

internal sealed class WorkspaceAccess
{
    internal static StringComparer PathComparer { get; } = OperatingSystem.IsWindows() ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal;
    private readonly string attachments;
    private readonly bool local;
    private readonly HashSet<string>? sessionIds;
    private readonly string[]? workspaces;

    internal WorkspaceAccess(HostRuntime host, HostPeer peer)
    {
        attachments = Path.Combine(host.DataDirectory, "attachments");
        local = peer.IsLocal;
        if (peer.SpaceId == null && !peer.ViewOnly) return;
        var sessions = host.Sessions.Values.Where(peer.AllowsSession).ToArray();
        sessionIds = sessions.Select(session => session.Id).ToHashSet(StringComparer.Ordinal);
        workspaces = host.Projects.Where(pair => peer.AllowsProject(pair.Key)).Select(pair => pair.Value.Required("root"))
            .Concat(sessions.Select(session => session.Cwd)).Distinct(PathComparer).ToArray();
    }

    internal string Workspace(string path)
    {
        path = local ? LocalPath(path) : RealPath(path);
        if (workspaces != null && !workspaces.Any(root => PathComparer.Equals(RealPath(root), path)))
            throw Outside();
        return path;
    }

    internal string Read(string path)
    {
        path = local ? LocalPath(path) : RealPath(path);
        if (workspaces == null) return path;
        if (HostFiles.UploadSession(RealPath(HostFiles.ScratchRoot), path) is { } owner)
            return sessionIds!.Contains(owner) ? path : throw Outside();
        if (workspaces.Any(root => Within(RealPath(root), path))) return path;
        var physical = RealPath(attachments);
        if (Within(physical, path) && sessionIds!.Any(id => Within(Path.Combine(physical, id), path))) return path;
        throw Outside();
    }

    internal string Attachment(string path, bool file)
    {
        RequireUnder(attachments, path);
        var parent = file ? Path.GetDirectoryName(path) : path;
        if (sessionIds != null && (parent == null || !sessionIds.Any(id => file
                ? Within(Path.Combine(attachments, id), parent)
                : PathComparer.Equals(Path.Combine(attachments, id), Path.TrimEndingDirectorySeparator(parent)))))
            throw Outside();
        return path;
    }

    internal static bool Within(string root, string path)
    {
        var relative = Path.GetRelativePath(root, path);
        return !Path.IsPathRooted(relative) && relative != ".." &&
            !relative.StartsWith(".." + Path.DirectorySeparatorChar, StringComparison.Ordinal);
    }

    internal static void RequireUnder(string root, string path)
    {
        var relative = Path.GetRelativePath(root, path);
        if (relative == "." || !Within(root, path) || !PathComparer.Equals(
                Path.GetFullPath(Path.Combine(RealPath(root), relative)), RealPath(path)))
            throw Outside();
    }

    internal static string LocalPath(string path)
        => Path.IsPathFullyQualified(path) ? RealPath(Path.GetFullPath(path)) : throw Outside();

    internal static string RealPath(string path)
    {
        if (!Path.IsPathFullyQualified(path) ||
            path.Split(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar).Contains("..")) throw Outside();
        var full = Path.GetFullPath(path);
        var current = Path.GetPathRoot(full)!;
        foreach (var step in full[current.Length..].Split(Path.DirectorySeparatorChar, StringSplitOptions.RemoveEmptyEntries))
        {
            current = Path.Combine(current, step);
            FileSystemInfo entry = Directory.Exists(current) ? new DirectoryInfo(current) : new FileInfo(current);
            if (entry.LinkTarget != null)
                current = entry.ResolveLinkTarget(returnFinalTarget: true)?.FullName ?? throw Outside();
        }
        return Path.TrimEndingDirectorySeparator(current);
    }

    private static ProtocolException Outside() => new("out_of_scope", "This path is outside the permitted directory.");
}
