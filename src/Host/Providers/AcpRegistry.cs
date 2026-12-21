using System.Formats.Tar;
using System.IO.Compression;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal static class AcpRegistry
{
    private const string Source = "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";
    private const long MaxDownload = 1024L * 1024 * 1024;
    private const long MaxExpanded = 3 * MaxDownload;

    internal static string Platform
    {
        get
        {
            string os = OperatingSystem.IsWindows() ? "windows" : OperatingSystem.IsMacOS() ? "darwin" :
                OperatingSystem.IsLinux() ? "linux" : OperatingSystem.IsAndroid() ? "android" : "other";
            string arch = RuntimeInformation.ProcessArchitecture switch
            {
                Architecture.X64 => "x86_64", Architecture.Arm64 => "aarch64", Architecture.X86 => "x86",
                Architecture.Arm => "arm", _ => RuntimeInformation.ProcessArchitecture.ToString().ToLowerInvariant()
            };
            return os + "-" + arch;
        }
    }

    internal static IEnumerable<JsonObject> Visible(JsonObject? registry)
        => registry.Rows("agents").Where(agent => agent.Trimmed("id") is { } id && AccountFiles.FileName(id) &&
            !ProviderNames.NativeDuplicate(id) && agent.Trimmed("name") is not null).DistinctBy(agent => agent.Text("id"));

    internal static JsonObject? Recipe(JsonObject agent, string platform)
        => agent.Object("distribution").Object("binary").Object(platform) ?? agent.Object("distribution").Object("npx");

    internal static async Task<JsonObject> FetchAsync(HttpClient http, CancellationToken cancel)
    {
        using var request = await http.GetAsync(Source, HttpCompletionOption.ResponseHeadersRead, cancel);
        request.EnsureSuccessStatusCode();
        await request.Content.LoadIntoBufferAsync(16 * 1024 * 1024, cancel);
        var data = await request.Content.ReadAsStringAsync(cancel);
        return ParseObject(data) is { } registry && registry["agents"] is JsonArray ? registry :
            throw new InvalidDataException("The ACP registry did not return an agent list.");
    }

    internal static async Task<JsonObject> InstallAsync(JsonObject agent, string dataDirectory, HttpClient http, CancellationToken cancel)
    {
        string id = agent.Required("id");
        string version = agent.Trimmed("version") ?? "latest";
        if (!AccountFiles.FileName(id) || !AccountFiles.FileName(version) || ProviderNames.NativeDuplicate(id))
            throw new InvalidDataException("Invalid ACP installation directory.");
        var recipe = Recipe(agent, Platform) ?? throw new NotSupportedException($"{agent.Text("name")} publishes no build for {Platform}.");
        cancel.ThrowIfCancellationRequested();
        var env = new JsonArray();
        foreach (var pair in (recipe.Object("env") ?? new JsonObject()).OrderBy(item => item.Key, StringComparer.Ordinal))
            env.Add(new JsonArray(pair.Key, pair.Value?.GetValue<string>() ?? ""));
        var launch = new JsonObject { ["args"] = StringArray(recipe.Strings("args")), ["env"] = env };
        if (recipe.Trimmed("archive") is { } source)
        {
            var uri = new Uri(source, UriKind.Absolute);
            if (uri.Scheme != Uri.UriSchemeHttps || !string.IsNullOrEmpty(uri.UserInfo))
                throw new InvalidDataException("The ACP download must use an HTTPS address.");
            string command = recipe.Required("cmd");
            var relative = command == "node" ? null : Relative(command);
            var destination = Path.Combine(dataDirectory, "acp-agents", id, version);
            await InstallBinaryAsync(http, uri, relative, destination, recipe.Trimmed("sha256"), cancel);
            launch["kind"] = relative is null ? "custom" : "binary";
            launch["command"] = relative is null ? "node" : Path.Combine(destination, relative);
        }
        else
        {
            string package = recipe.Required("package");
            if (package.StartsWith('-') || package.Any(char.IsWhiteSpace) || package.Contains(':') || package.Contains('\\'))
                throw new InvalidDataException("Invalid npm package in the ACP registry.");
            launch["kind"] = "npx";
            launch["package"] = package;
        }
        return new JsonObject
        {
            ["id"] = id, ["name"] = agent.Required("name"), ["version"] = agent.Text("version") ?? "",
            ["icon"] = agent.Text("icon"), ["launch"] = launch, ["env"] = new JsonArray(), ["enabled"] = true
        };
    }

    private static async Task InstallBinaryAsync(HttpClient http, Uri uri, string? command, string destination,
        string? expected, CancellationToken cancel)
    {
        var version = new DirectoryInfo(destination);
        var parent = version.Parent!;
        var root = parent.Parent!;
        if (root.LinkTarget is not null || parent.LinkTarget is not null || version.LinkTarget is not null)
            throw new IOException("Cannot install an ACP agent through a symbolic link.");
        AccountFiles.CreatePrivateDirectory(root.FullName);
        AccountFiles.CreatePrivateDirectory(parent.FullName);
        var staging = Path.Combine(parent.FullName, ".install-" + Guid.NewGuid().ToString("N"));
        var payload = Path.Combine(staging, "payload");
        AccountFiles.CreatePrivateDirectory(staging);
        try
        {
            AccountFiles.CreatePrivateDirectory(payload);
            var archive = Path.Combine(staging, "download");
            using var response = await http.GetAsync(uri, HttpCompletionOption.ResponseHeadersRead, cancel);
            response.EnsureSuccessStatusCode();
            if (response.RequestMessage?.RequestUri?.Scheme != Uri.UriSchemeHttps || response.Content.Headers.ContentLength > MaxDownload)
                throw new InvalidDataException("The ACP download address or size is not supported.");
            await using (var file = new FileStream(archive, FileMode.CreateNew, FileAccess.ReadWrite, FileShare.None, 65536, true))
            {
                await using var input = await response.Content.ReadAsStreamAsync(cancel);
                await CopyAsync(input, file, MaxDownload, cancel);
                if (expected is not null)
                {
                    file.Position = 0;
                    var digest = Convert.ToHexStringLower(await SHA256.HashDataAsync(file, cancel));
                    if (!digest.Equals(expected, StringComparison.OrdinalIgnoreCase))
                        throw new InvalidDataException("The downloaded ACP archive does not match the registry checksum.");
                }
                file.Position = 0;
                var name = Uri.UnescapeDataString(Path.GetFileName(uri.AbsolutePath));
                if (name.Length == 0 && command is not null) name = Path.GetFileName(command);
                await ExtractAsync(file, payload, name, cancel);
            }
            if (command is not null)
            {
                var binary = new FileInfo(Path.Combine(payload, command));
                if (!binary.Exists || binary.LinkTarget is not null || binary.Length == 0)
                    throw new InvalidDataException($"The agent command {command} is missing from its archive.");
                if (!OperatingSystem.IsWindows()) binary.UnixFileMode |= UnixFileMode.UserExecute;
            }
            cancel.ThrowIfCancellationRequested();
            var previous = Path.Combine(staging, "previous");
            if (Directory.Exists(destination)) Directory.Move(destination, previous);
            try { Directory.Move(payload, destination); }
            catch
            {
                if (Directory.Exists(previous)) Directory.Move(previous, destination);
                throw;
            }
        }
        finally
        {
            try { Directory.Delete(staging, true); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Console.Error.WriteLine(e.Message); }
        }
    }

    private static string Relative(string path)
    {
        var parts = path.Replace('\\', '/').Split('/');
        var names = parts.Where(item => item is not ("" or ".")).ToArray();
        if (parts[0] == "" || names.Length == 0 || names.Any(item => !AccountFiles.FileName(item) ||
            OperatingSystem.IsWindows() && (item.EndsWith('.') || item.EndsWith(' '))))
            throw new InvalidDataException("An archive entry points outside the ACP agent directory.");
        return Path.Combine(names);
    }

    private static async Task<long> CopyAsync(Stream input, Stream output, long budget, CancellationToken cancel)
    {
        var buffer = new byte[65536];
        long total = 0;
        int count;
        while ((count = await input.ReadAsync(buffer, cancel)) > 0)
        {
            total += count;
            if (total > budget) throw new InvalidDataException("The ACP package exceeds the allowed size.");
            await output.WriteAsync(buffer.AsMemory(0, count), cancel);
        }
        return total;
    }

    internal static async Task ExtractAsync(Stream input, string output, string name, CancellationToken cancel)
    {
        long budget = MaxExpanded;
        int entries = 0;
        async Task WriteAsync(string entry, Stream? data, bool executable)
        {
            cancel.ThrowIfCancellationRequested();
            if (++entries > 100000) throw new InvalidDataException("The ACP archive contains too many entries.");
            if (data is null && entry is "." or "./") return;
            var path = Path.Combine(output, Relative(entry));
            if (data is null) { Directory.CreateDirectory(path); return; }
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            await using var file = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None, 65536, true);
            budget -= await CopyAsync(data, file, budget, cancel);
            if (executable && !OperatingSystem.IsWindows())
                File.SetUnixFileMode(path, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        }

        async Task TarAsync(Stream stream)
        {
            await using var tar = new TarReader(stream, true);
            while (await tar.GetNextEntryAsync(false, cancel) is { } entry)
            {
                switch (entry.EntryType)
                {
                    case TarEntryType.Directory:
                        await WriteAsync(entry.Name, null, false);
                        break;
                    case TarEntryType.V7RegularFile:
                    case TarEntryType.RegularFile:
                        await WriteAsync(entry.Name, entry.DataStream ?? Stream.Null, (entry.Mode & UnixFileMode.UserExecute) != 0);
                        break;
                    case TarEntryType.GlobalExtendedAttributes:
                        break;
                    default: throw new InvalidDataException($"Unsupported ACP archive entry type {entry.EntryType}.");
                }
            }
        }

        var lower = name.ToLowerInvariant();
        if (lower.EndsWith(".tar.gz", StringComparison.Ordinal) || lower.EndsWith(".tgz", StringComparison.Ordinal))
        {
            await using var decoded = new GZipStream(input, CompressionMode.Decompress, true);
            await TarAsync(decoded);
        }
        else if (lower.EndsWith(".tar", StringComparison.Ordinal)) await TarAsync(input);
        else if (lower.EndsWith(".zip", StringComparison.Ordinal))
        {
            using var zip = new ZipArchive(input, ZipArchiveMode.Read, true);
            foreach (var entry in zip.Entries)
            {
                if (((entry.ExternalAttributes >> 16) & 0xf000) == 0xa000)
                    throw new InvalidDataException("Links are not supported in an ACP archive.");
                if (entry.Name.Length == 0) await WriteAsync(entry.FullName, null, false);
                else
                {
                    await using var data = await entry.OpenAsync(cancel);
                    await WriteAsync(entry.FullName, data, (entry.ExternalAttributes & 0x00400000) != 0);
                }
            }
        }
        else if (lower.EndsWith(".tar.bz2", StringComparison.Ordinal) || lower.EndsWith(".tbz2", StringComparison.Ordinal))
            throw new NotSupportedException("Bzip2-compressed ACP packages are not supported.");
        else await WriteAsync(name, input, true);
    }
}
