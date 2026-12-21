using System.Diagnostics;

namespace Tcode.Host.Providers;

/// <summary>Reconcile only the official harnesses in a persistent container volume.</summary>
public static class ContainerAgents
{
    public static void Prepare(string? selection, string home, string prefix, string links)
    {
        if (!OperatingSystem.IsLinux()) throw new PlatformNotSupportedException();
        if (!new[] { home, prefix, links }.All(Path.IsPathFullyQualified))
            throw new ArgumentException("Container agent paths must be absolute.");
        var catalog = ProviderCapabilities.Native.Select(Harness.Get).ToDictionary(h => h.Key);
        var selected = (selection ?? string.Join(',', catalog.Keys))
            .Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries).ToHashSet();
        foreach (string name in selected)
            if (!catalog.ContainsKey(name))
                throw new ArgumentException($"Unknown TCODE_AGENTS entry {name}. Choose {string.Join(", ", catalog.Keys)}.");

        Directory.CreateDirectory(links);
        var ready = new List<string>();
        foreach (var (name, harness) in catalog)
        {
            bool wanted = selected.Contains(name);
            try
            {
                var program = harness.Program!;
                string[] commands = name == "cursor" ? [program, "agent"] : [program];
                foreach (var command in commands)
                {
                    var link = Path.Combine(links, command);
                    if (new FileInfo(link).LinkTarget != null) File.Delete(link);
                }
                if (harness.NpmPackage is { } package)
                {
                    if (name == "opencode") Remove("opencode-ai");
                    if (!wanted)
                    {
                        Remove(package);
                        continue;
                    }
                    var command = Path.Combine(prefix, "bin", program);
                    if (!Executable(command))
                        Run("/usr/local/bin/npm", "install", "--global", "--no-audit", "--no-fund",
                            $"--allow-scripts={package}", "--", $"{package}@latest");
                    if (name == "grok" && Executable(Path.Combine(home, ".grok/bin/grok")))
                        Link(program, Path.Combine(home, ".grok/bin/grok"));
                    else if (!Executable(command))
                        throw new IOException($"Missing {command} after installation.");
                }
                else
                {
                    if (!wanted) continue;
                    string Installed(string command) => Path.Combine(home, ".local/bin", command);
                    // Only the built-in manufacturer's installer runs here. No user-supplied shell command.
                    if (!Executable(Installed(program))) Run("/bin/bash", "-o", "pipefail", "-c", harness.Install!);
                    foreach (var command in commands)
                        if (command == program || Executable(Installed(command))) Link(command, Installed(command));
                }
                ready.Add(name);
            }
            catch (Exception e) when (e is IOException or System.ComponentModel.Win32Exception or UnauthorizedAccessException)
            {
                // A missing CLI must not strand the operator outside the remote machine.
                Console.Error.WriteLine($"Could not {(wanted ? "prepare" : "remove")} {name}: {e.Message}");
            }
        }
        Console.Error.WriteLine($"Available agents: {(ready.Count == 0 ? "(none)" : string.Join(", ", ready))}");

        void Remove(string package)
        {
            if (Directory.Exists(Path.Combine(prefix, "lib/node_modules", package)))
                Run("/usr/local/bin/npm", "uninstall", "--global", "--no-audit", "--no-fund", "--", package);
        }

        void Link(string command, string target)
        {
            if (!Executable(target)) throw new IOException($"Missing {target} after installation.");
            File.CreateSymbolicLink(Path.Combine(links, command), target);
        }
    }

    private static bool Executable(string path) => OperatingSystem.IsLinux() && File.Exists(path) &&
        (File.GetUnixFileMode(path) & (UnixFileMode.UserExecute | UnixFileMode.GroupExecute | UnixFileMode.OtherExecute)) != 0;

    private static void Run(string program, params string[] args)
    {
        var info = new ProcessStartInfo(program) { UseShellExecute = false, WorkingDirectory = "/tmp" };
        foreach (string argument in args) info.ArgumentList.Add(argument);
        using var process = Process.Start(info) ?? throw new IOException($"Cannot start {program}.");
        if (!process.WaitForExit(TimeSpan.FromMinutes(5)))
        {
            process.Kill(entireProcessTree: true);
            throw new IOException($"{program} timed out.");
        }
        if (process.ExitCode != 0) throw new IOException($"{program} exited with {process.ExitCode}.");
    }
}
