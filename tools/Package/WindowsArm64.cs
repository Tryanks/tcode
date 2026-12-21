using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;

namespace Tcode.Package;

internal static class WindowsArm64
{
    private const string Target = "aarch64-pc-windows-msvc";

    internal static void Build()
    {
        if (!OperatingSystem.IsWindows())
            throw new PlatformNotSupportedException("Build these libraries with the Windows MSVC ARM64 tools.");

        var sdk = JsonNode.Parse(File.ReadAllText("global.json"))!["msbuild-sdks"]!["Fuju.Sdk"]!.ToString();
        var output = Directory.CreateDirectory("artifacts/native/win-arm64").FullName;
        using var build = new TempDirectory();
        var fuju = Fetch(build.Root, "eimsound/Fuju", sdk, "48918b67babc4448c6052518471aed77ac9f5cc4");
        var native = Path.Combine(fuju, "native");
        var channel = File.ReadLines(Path.Combine(native, "rust-toolchain.toml"))
            .Single(line => line.StartsWith("channel =", StringComparison.Ordinal)).Split('"')[1];
        Run(build.Root, "rustup", "toolchain", "install", channel, "--profile", "minimal", "--target", Target);
        var gitBash = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles),
            "Git", "bin", "bash.exe");
        Run(native, File.Exists(gitBash) ? gitBash : "sh.exe", "fetch.sh");
        var objects = Path.Combine(build.Root, "obj");
        Run(native, "cargo", "+" + channel, "rustc", "--locked", "--release", "-p", "fuju-native", "--lib",
            "--no-default-features", "--features", "windows", "--target", Target, "--target-dir", objects,
            "--crate-type", "cdylib");
        var iroh = Fetch(build.Root, "n0-computer/iroh-ffi", "1.2.0", "66a8d619a4d791d458d582f312df6e0ab42bc541");
        Run(iroh, "cargo", "+" + channel, "build", "--release", "--locked", "-p", "iroh-ffi", "--lib",
            "--target", Target, "--target-dir", objects);
        var relay = Fetch(build.Root, "n0-computer/iroh", "1.7.0", "21eba9a79aacee3542db5ca2e820c8414e36f26f");
        Run(relay, "cargo", "+" + channel, "build", "--release", "--locked", "-p", "iroh-relay", "--bin", "iroh-relay",
            "--features", "server", "--target", Target, "--target-dir", objects);
        var worker = Path.Combine(objects, Target, "release", "iroh-relay.exe");
        CheckMachine(worker);
        File.Copy(worker, Path.Combine(output, "iroh-relay.exe"), overwrite: true);
        foreach (var dll in new[] { "fuju_native.dll", "iroh_ffi.dll" })
        {
            var path = Path.Combine(objects, Target, "release", dll);
            CheckMachine(path);
            if (RuntimeInformation.ProcessArchitecture == Architecture.Arm64)
            {
                var module = NativeLibrary.Load(path);
                try
                {
                    string[] names = dll == "fuju_native.dll"
                        ? ["resvg_options_create", "accesskit_node_new"]
                        : ["ffi_iroh_ffi_uniffi_contract_version", "uniffi_iroh_ffi_fn_constructor_endpointbuilder_new"];
                    foreach (var name in names) NativeLibrary.GetExport(module, name);
                }
                finally { NativeLibrary.Free(module); }
            }
            File.Copy(path, Path.Combine(output, dll), overwrite: true);
        }
    }

    internal static void CheckMachine(string file)
    {
        using var stream = File.OpenRead(file);
        using var pe = new System.Reflection.PortableExecutable.PEReader(stream);
        if (pe.PEHeaders.CoffHeader.Machine != System.Reflection.PortableExecutable.Machine.Arm64)
            throw new InvalidDataException($"Expected an ARM64 image in {file}.");
    }

    private static string Fetch(string root, string repository, string version, string expected)
    {
        var directory = Path.Combine(root, repository.Split('/')[1]);
        Run(root, "git", "-c", "core.autocrlf=false", "clone", "--quiet", "--branch", "v" + version,
            "--depth", "1", "https://github.com/" + repository + ".git", directory);
        if (File.ReadAllText(Path.Combine(directory, ".git", "HEAD")).Trim() != expected)
            throw new InvalidDataException($"The {repository} v{version} tag does not resolve to the expected commit.");
        return directory;
    }

    private static void Run(string cwd, string tool, params string[] arguments)
    {
        var start = new ProcessStartInfo(tool) { WorkingDirectory = cwd, UseShellExecute = false };
        foreach (string argument in arguments) start.ArgumentList.Add(argument);
        using var process = Process.Start(start) ?? throw new IOException($"Cannot start {tool}.");
        process.WaitForExit();
        if (process.ExitCode != 0) throw new IOException($"{tool} failed with exit code {process.ExitCode}.");
    }

    private sealed class TempDirectory : IDisposable
    {
        private readonly DirectoryInfo folder = Directory.CreateTempSubdirectory("tcode-native-");
        internal string Root => folder.FullName;
        public void Dispose()
        {
            foreach (var file in folder.EnumerateFiles("*", SearchOption.AllDirectories))
                if (file.IsReadOnly) file.IsReadOnly = false;
            folder.Delete(true);
        }
    }
}
