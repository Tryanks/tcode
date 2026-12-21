#if TCODE_DESKTOP
using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;
using Tcode.Host.Providers;

namespace Tcode;

/// <summary>Linux image entrypoint. Only prepare /data before replacing root with the configured account.</summary>
internal static class ContainerStartup
{
    private const string Executable = "/opt/tcode/Tcode";
    private const string SetPriv = "/usr/bin/setpriv";

    [DllImport("libc", EntryPoint = "geteuid")]
    private static extern uint EffectiveUser();

    [DllImport("libc", EntryPoint = "execv", SetLastError = true)]
    private static extern int Execute(string path, [In] string?[] argv);

    internal static string[] Enter(string[] args)
    {
        if (!OperatingSystem.IsLinux() || Environment.ProcessPath != Executable)
            throw new ArgumentException("Use --container inside the Tcode image only.");
        var command = args.Length == 1 ? ["serve", "--no-web"] : args[1..];
        if (EffectiveUser() != 0) return command;

        var uid = Id("PUID", "1000");
        var gid = Id("PGID", "1000");
        var groups = Run("/usr/bin/id", "-G").Split(' ', StringSplitOptions.RemoveEmptyEntries)
            .Where(id => id != "0").ToHashSet();
        groups.Add(gid);
        if (Environment.GetEnvironmentVariable("DOCKER_GID") != null) groups.Add(Id("DOCKER_GID", ""));

        if (command[0] == "serve")
        {
            string[] folders = ["/data", "/data/home", "/data/tcode", "/data/agents", "/data/bin"];
            foreach (string folder in folders)
            {
                if (new DirectoryInfo(folder).LinkTarget != null)
                    throw new IOException($"{folder} must be a directory, not a symbolic link.");
                Directory.CreateDirectory(folder);
            }
            if (Run("/usr/bin/id", "-g", "tcode") != gid)
                Run("/usr/sbin/groupmod", "--non-unique", "--gid", gid, "tcode");
            if (Run("/usr/bin/id", "-u", "tcode") != uid || Run("/usr/bin/id", "-g", "tcode") != gid)
                Run("/usr/sbin/usermod", "--non-unique", "--uid", uid, "--gid", gid, "tcode");
            var owner = $"{uid}:{gid}";
            if (Run("/usr/bin/stat", "-c", "%u:%g", "/data") != owner)
                Run("/usr/bin/find", "/data", "-xdev", "-exec", "/usr/bin/chown", "-h", owner, "{}", "+");
            else Run("/usr/bin/chown", ["-h", owner, .. folders]);
            Run("/usr/bin/chmod", "700", "/data/home", "/data/tcode");
        }
        // Keep the same PID and stdin. tini forwards termination directly to the host.
        Execute(SetPriv, [SetPriv, $"--reuid={uid}", $"--regid={gid}", $"--groups={string.Join(',', groups)}",
            "--", Executable, "--container", .. command, null]);
        throw new Win32Exception(Marshal.GetLastPInvokeError());
    }

    internal static void PrepareAgents()
    {
        string Prefix() => Environment.GetEnvironmentVariable("NPM_CONFIG_PREFIX") ??
            throw new ArgumentException("The container needs an npm prefix.");
        ContainerAgents.Prepare(Environment.GetEnvironmentVariable("TCODE_AGENTS"), "/data/home", Prefix(), "/data/agents/bin");
    }

    private static string Id(string name, string fallback)
    {
        var value = Environment.GetEnvironmentVariable(name) ?? fallback;
        if (!uint.TryParse(value, NumberStyles.None, CultureInfo.InvariantCulture, out uint number) ||
            number == uint.MaxValue || value.Length > 1 && value.StartsWith('0') || number == 0 && name == "PUID")
            throw new ArgumentException($"Invalid {name}. Supply a decimal ID. PUID cannot be root.");
        return value;
    }

    private static string Run(string executable, params string[] args)
    {
        var start = new ProcessStartInfo(executable) { RedirectStandardOutput = true, UseShellExecute = false, WorkingDirectory = "/" };
        start.Environment.Clear();
        start.Environment["PATH"] = "/usr/sbin:/usr/bin:/sbin:/bin";
        foreach (string arg in args) start.ArgumentList.Add(arg);
        using var process = Process.Start(start) ?? throw new IOException($"Could not run {executable}.");
        var result = process.StandardOutput.ReadToEnd().Trim();
        process.WaitForExit();
        if (process.ExitCode != 0) throw new IOException($"{executable} exited with {process.ExitCode}.");
        return result;
    }
}
#endif
