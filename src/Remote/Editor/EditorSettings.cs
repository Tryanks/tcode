using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Tcode.Remote;

internal static class EditorSettings
{
    internal static string PathForUser()
    {
        if (OperatingSystem.IsWindows())
            return Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "Zed", "settings.json");
        string? config = OperatingSystem.IsLinux() ? Environment.GetEnvironmentVariable("FLATPAK_XDG_CONFIG_HOME")
            ?? Environment.GetEnvironmentVariable("XDG_CONFIG_HOME") : null;
        if (string.IsNullOrWhiteSpace(config)) config = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".config");
        return Path.Combine(config, "zed", "settings.json");
    }

    internal static string Alias(string id)
        => RemoteProtocol.ValidId(id) ? "tcode-" + id[..12].ToLowerInvariant() : throw new ArgumentException("Invalid machine identifier.");

    internal static string MachineUrl(string id, string path)
    {
        if (string.IsNullOrWhiteSpace(path) || path.Any(char.IsControl)) throw new ArgumentException("Invalid editor path.");
        path = path.Replace('\\', '/');
        if (!path.StartsWith('/') && !path.StartsWith("~/", StringComparison.Ordinal) && path != "~")
            throw new ArgumentException("An absolute or home-relative path is required.");
        return "ssh://" + Alias(id) + "/" + string.Join('/', path.TrimStart('/').Split('/').Select(Uri.EscapeDataString));
    }

    private static string Quote(string path)
    {
        if (path.Any(char.IsControl)) throw new InvalidDataException("Unsupported editor configuration path.");
        var word = new StringBuilder("\"");
        foreach (var ch in path)
        {
            if (ch == '%') word.Append('%');
            if (OperatingSystem.IsWindows() && ch == '"') throw new InvalidDataException("Invalid Windows path.");
            if (!OperatingSystem.IsWindows() && ch is '"' or '\\' or '$' or (char)96) word.Append('\\');
            word.Append(ch);
        }
        return word.Append('"').ToString();
    }

    internal static string Ssh(string data, string executable, IEnumerable<string> hosts)
    {
        var text = new StringBuilder();
        var aliases = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var id in hosts)
        {
            var alias = Alias(id);
            if (!aliases.Add(alias)) throw new InvalidDataException("Two machines share a Zed alias.");
            text.Append("Host ").AppendLine(alias)
                .Append("    ProxyCommand ").Append(Quote(executable)).Append(" ssh-proxy ").Append(id)
                .Append(" --data-dir ").AppendLine(Quote(data))
                .AppendLine("    User tcode")
                .AppendLine("    BatchMode yes")
                .AppendLine("    IdentityAgent none")
                .AppendLine("    PubkeyAuthentication no")
                .AppendLine("    PasswordAuthentication no")
                .AppendLine("    KbdInteractiveAuthentication no")
                .AppendLine("    StrictHostKeyChecking accept-new")
                .Append("    UserKnownHostsFile ").AppendLine(Quote(Path.Combine(data, "ssh", "known_hosts")))
                .AppendLine("    LogLevel ERROR").AppendLine();
        }
        return text.ToString();
    }

    private static string Replace(byte[] source, long start, long end, string value)
        => Encoding.UTF8.GetString(source.AsSpan(0, checked((int)start))) + value + Encoding.UTF8.GetString(source.AsSpan(checked((int)end)));

    private static InvalidDataException Invalid() => new("Zed settings must be a JSON object with an ssh_connections array.");

    internal static string Update(string current, string alias, string name, string config)
    {
        var bytes = Encoding.UTF8.GetBytes(string.IsNullOrWhiteSpace(current) ? "{}" : current);
        var options = new JsonReaderOptions { AllowTrailingCommas = true, CommentHandling = JsonCommentHandling.Skip };
        var reader = new Utf8JsonReader(bytes, options);
        var args = new JsonArray("-F", config);
        var entry = new JsonObject { ["host"] = alias, ["nickname"] = name, ["args"] = args };
        if (!reader.Read() || reader.TokenType != JsonTokenType.StartObject) throw Invalid();
        long root = reader.BytesConsumed;
        long? list = null;
        bool hasFields = false, hasEntries = false;
        string? update = null;
        while (reader.Read() && reader.TokenType != JsonTokenType.EndObject)
        {
            if (reader.TokenType != JsonTokenType.PropertyName) throw Invalid();
            hasFields = true;
            bool connections = reader.ValueTextEquals("ssh_connections"u8);
            if (!reader.Read()) throw Invalid();
            if (!connections) { reader.Skip(); continue; }
            if (reader.TokenType != JsonTokenType.StartArray || list != null) throw Invalid();
            list = reader.BytesConsumed;
            while (reader.Read() && reader.TokenType != JsonTokenType.EndArray)
            {
                hasEntries = true;
                if (reader.TokenType != JsonTokenType.StartObject) { reader.Skip(); continue; }
                long owner = reader.BytesConsumed;
                long start = -1, end = -1;
                bool ours = false;
                while (reader.Read() && reader.TokenType != JsonTokenType.EndObject)
                {
                    var key = reader.GetString();
                    if (!reader.Read()) throw Invalid();
                    if (key == "host") ours = reader.TokenType == JsonTokenType.String && reader.GetString() == alias;
                    if (key == "args") start = reader.TokenStartIndex;
                    reader.Skip();
                    if (key == "args") end = reader.BytesConsumed;
                }
                if (!ours) continue;
                if (update != null) throw new InvalidDataException("Zed has duplicate entries for this machine.");
                if (start < 0)
                    update = Replace(bytes, owner, owner, "\"args\":" + args.ToJsonString() + ",");
                else
                {
                    var old = new Utf8JsonReader(bytes.AsSpan((int)start, (int)(end - start)), options);
                    var value = JsonNode.Parse(ref old);
                    update = JsonNode.DeepEquals(value, args) ? current : Replace(bytes, start, end, args.ToJsonString());
                }
            }
        }
        if (reader.TokenType != JsonTokenType.EndObject || reader.Read()) throw Invalid();
        if (update != null) return update;
        var row = entry.ToJsonString();
        if (list != null) return Replace(bytes, list.Value, list.Value, "\n    " + row + (hasEntries ? "," : "") + "\n  ");
        return Replace(bytes, root, root, "\n  \"ssh_connections\": [\n    " + row + "\n  ]" + (hasFields ? "," : "") + "\n");
    }

    private static async Task WriteAsync(string file, string value, string? before, CancellationToken cancel)
    {
        var directory = Path.GetDirectoryName(file)!;
        if (OperatingSystem.IsWindows()) Directory.CreateDirectory(directory);
        else Directory.CreateDirectory(directory, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        var temp = file + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            await using (var output = new FileStream(temp, RemoteDirectory.PrivateOptions(FileMode.CreateNew)))
            {
                await output.WriteAsync(Encoding.UTF8.GetBytes(value), cancel);
                await output.FlushAsync(cancel);
            }
            if (before != null && File.Exists(file) && before != await File.ReadAllTextAsync(file, cancel))
                throw new IOException("Zed settings changed while Tcode was updating the connection. Try again.");
            File.Move(temp, file, overwrite: true);
        }
        finally { File.Delete(temp); }
    }

    internal static async Task<bool> PrepareAsync(string data, string executable, string settings, string machine, CancellationToken cancel)
    {
        var hosts = new RemoteDirectory(data).Hosts().OfType<JsonObject>().ToDictionary(row => row["host_id"]!.GetValue<string>(),
            row => (string?)row["name"] ?? "Tcode", StringComparer.Ordinal);
        hosts.TryAdd(machine, Alias(machine));
        var configuration = Path.Combine(data, "ssh", "config");
        var ssh = Ssh(data, executable, hosts.Keys);
        if (File.Exists(settings)) settings = new FileInfo(settings).ResolveLinkTarget(true)?.FullName ?? settings;
        var current = File.Exists(settings) ? await File.ReadAllTextAsync(settings, cancel) : "";
        var updated = current;
        foreach (var (id, name) in hosts) updated = Update(updated, Alias(id), name, configuration);
        await WriteAsync(configuration, ssh, null, cancel);
        if (updated == current) return false;
        await WriteAsync(settings, updated, current, cancel);
        return true;
    }
}
