namespace Tcode.Host;

public static class ProfilePaths
{
    private static string? EnvironmentPath(string name)
        => Environment.GetEnvironmentVariable(name) is { Length: > 0 } path && !string.IsNullOrWhiteSpace(path)
            ? Path.GetFullPath(path) : null;

    public static string DataDirectory
    {
        get
        {
            if (EnvironmentPath("TCODE_DATA_DIR") is { } data) return data;
            if (EnvironmentPath("TCODE_HOME") is { } prototype) return prototype;
            var home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
            if (home.Length == 0) throw new IOException("No home directory. Set TCODE_DATA_DIR to choose a location.");
            return Path.Combine(home, ".tcode");
        }
    }

    internal static string? EarlierDirectory(string root)
    {
        if (EnvironmentPath("LEGACY_TCODE_DATA_DIR") is { } forced) return forced;
        if (Explicit(root)) return null;
        var home = Environment.GetFolderPath(OperatingSystem.IsLinux()
            ? Environment.SpecialFolder.LocalApplicationData : Environment.SpecialFolder.ApplicationData);
        return home.Length > 0 ? Path.Combine(home, "tcode") : null;
    }

    public static void RequireRelocated(string root)
    {
        var earlier = EarlierDirectory(root);
        if (new ProfileRelocation(root, earlier).Pending && !ProfileStore.Initialized(root))
            throw new IOException($"Finish moving the previous Tcode profile to {root} first. Start Tcode once, then try again.");
    }

    internal static string? PrototypeFile(string root)
    {
        var file = Path.Combine(root, "library.json");
        if (File.Exists(file)) return file;
        if (Explicit(root)) return null;
        var home = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        if (home.Length == 0) return null;
        file = Path.Combine(home, "Tcode", "library.json");
        return File.Exists(file) ? file : null;
    }

    private static bool Explicit(string root)
        => EnvironmentPath("TCODE_DATA_DIR") is not null || EnvironmentPath("TCODE_HOME") is not null
            || !Path.GetFullPath(root).Equals(Path.GetFullPath(DataDirectory),
                OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal);

    internal static void CreatePrivateDirectory(string path)
    {
        if (OperatingSystem.IsWindows()) Directory.CreateDirectory(path);
        else Directory.CreateDirectory(path, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
    }

    private static FileStream Exclusive(string path)
    {
        var options = new FileStreamOptions { Mode = FileMode.OpenOrCreate, Access = FileAccess.ReadWrite, Share = FileShare.None };
        if (!OperatingSystem.IsWindows()) options.UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite;
        return new FileStream(path, options);
    }

    internal static FileStream? TryStart(string directory)
    {
        CreatePrivateDirectory(directory);
        try { return Exclusive(Path.Combine(directory, "tcode.starting")); }
        catch (IOException error) when (OperatingSystem.IsWindows()
            ? (error.HResult & 0xffff) == 32
            : error.HResult == (OperatingSystem.IsMacOS() ? 35 : 11)) { return null; }
    }

    internal static FileStream Own(string directory)
    {
        try { return Exclusive(Path.Combine(directory, "tcode.lock")); }
        catch (IOException error)
        {
            throw new IOException($"Cannot own {directory}. Close the other host or set TCODE_DATA_DIR to another location.", error);
        }
    }
}
