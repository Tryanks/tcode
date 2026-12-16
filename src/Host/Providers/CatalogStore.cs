using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Tcode.Host.Providers;

internal sealed class CatalogStore(HostRuntime host, HarnessProfiles profiles)
{
    private readonly Dictionary<string, Task> pending = [];
    internal IEnumerable<HarnessProfile> Profiles => profiles.All();
    internal JsonObject Models { get; } = new();
    internal JsonObject AcpModels { get; } = new();
    internal JsonObject AccountModels { get; } = new();
    internal JsonObject AcpDescriptors { get; } = new();
    internal JsonObject Commands { get; } = new();

    private static string AgentKey(string id)
    {
        var bytes = Encoding.UTF8.GetBytes(id);
        return bytes.Length <= 96 ? Convert.ToHexStringLower(bytes) : "sha256-" + Convert.ToHexStringLower(SHA256.HashData(bytes));
    }

    private string CommandsPath(HarnessProfile profile)
    {
        var key = profile.Kind == "acp" ? "acp-" + AgentKey(profile.Id) :
            profile.Harness.Key + "-" + (profile.Settings.Text("home_path") is { } home ? HomeHash(home) : "default");
        return Path.Combine(host.DataDirectory, $"commands-{key}.json");
    }

    private static string HomeHash(string home)
    {
        ulong hash = 14695981039346656037UL;
        foreach (byte value in Encoding.UTF8.GetBytes(home)) hash = unchecked((hash ^ value) * 1099511628211UL);
        return hash.ToString("x16");
    }

    private string ModelsPath(HarnessProfile profile)
        => Path.Combine(host.DataDirectory, profile.Kind == "acp" ? $"acp-catalog-{AgentKey(profile.Id)}.json"
            : profile.Builtin ? $"models-{profile.Harness.Key}.json" : $"models-profile-{AgentKey(profile.Id)}.json");

    internal async Task ReadAsync(HarnessProfile profile)
    {
        var models = await ReadFileAsync(ModelsPath(profile));
        var commands = await ReadFileAsync(CommandsPath(profile));
        if (!profiles.Current(profile)) return;
        if (profile.Kind == "acp" && models is JsonObject catalog)
        {
            AcpModels[profile.Id] ??= catalog["models"]?.DeepClone() ?? new JsonArray();
            AcpDescriptors[profile.Id] ??= catalog["options"]?.DeepClone() ?? new JsonArray();
        }
        else if (models is JsonArray entries)
        {
            if (profile.Builtin) Models[profile.Kind] ??= entries;
            else AccountModels[profile.Id] ??= entries;
        }
        if (commands is JsonArray actions) Commands[profile.Slot] ??= actions;
    }

    private async Task<JsonNode?> ReadFileAsync(string path)
    {
        try
        {
            Task? writing;
            lock (pending) writing = pending.GetValueOrDefault(path);
            if (writing is not null) await writing;
            if (!File.Exists(path)) return null;
            return JsonNode.Parse(await File.ReadAllTextAsync(path, host.Stopping));
        }
        catch (Exception e) when (e is IOException or JsonException or UnauthorizedAccessException)
        {
            Console.Error.WriteLine($"Unable to read {Path.GetFileName(path)}. {e.Message}");
            return null;
        }
    }

    internal Task SetModelsAsync(HarnessProfile profile, JsonArray entries, JsonArray? descriptors = null, bool live = false)
    {
        if (!profiles.Current(profile)) return Task.CompletedTask;
        var models = (JsonArray)entries.DeepClone();
        string path = ModelsPath(profile);
        if (profile.Kind == "acp")
        {
            if (live)
            {
                var initial = AcpModels.Rows(profile.Id).FirstOrDefault(m => m.Flag("is_default")).Text("id");
                foreach (var row in models.OfType<JsonObject>()) row["is_default"] = initial is not null && row.Text("id") == initial;
            }
            if (descriptors is not null) AcpDescriptors[profile.Id] = descriptors.DeepClone();
            AcpModels[profile.Id] = models;
            return StoreAsync(path, new JsonObject
            {
                ["models"] = models.DeepClone(), ["options"] = AcpDescriptors[profile.Id]?.DeepClone() ?? new JsonArray()
            });
        }
        if (profile.Builtin) Models[profile.Kind] = models;
        else AccountModels[profile.Id] = models;
        return StoreAsync(path, models);
    }

    internal Task SetCommandsAsync(HarnessProfile profile, JsonArray commands)
    {
        if (!profiles.Current(profile)) return Task.CompletedTask;
        Commands[profile.Slot] = commands.DeepClone();
        return StoreAsync(CommandsPath(profile), commands);
    }

    internal Task ClearCommandsAsync(HarnessProfile profile)
    {
        Commands.Remove(profile.Slot);
        return StoreAsync(CommandsPath(profile), null);
    }

    internal async Task RemoveAsync(HarnessProfile profile)
    {
        Invalidate(profile.Slot);
        var path = CommandsPath(profile);
        bool shared = Profiles.Any(p => p.Slot != profile.Slot && CommandsPath(p) == path);
        await Task.WhenAll(shared ? Task.CompletedTask : ClearCommandsAsync(profile), StoreAsync(ModelsPath(profile), null));
    }

    internal void Invalidate(string slot)
    {
        Commands.Remove(slot);
        if (slot.StartsWith("acp:", StringComparison.Ordinal))
        {
            AcpModels.Remove(slot[4..]);
            AcpDescriptors.Remove(slot[4..]);
        }
        else if (ProviderCapabilities.Native.FirstOrDefault(p => ProviderCapabilities.Builtin(p) == slot) is { } provider)
            Models.Remove(provider);
        else AccountModels.Remove(slot);
    }

    private async Task StoreAsync(string path, JsonNode? value)
    {
        Task task;
        lock (pending)
        {
            var previous = pending.GetValueOrDefault(path) ?? Task.CompletedTask;
            pending[path] = task = WriteAsync(previous, path, value?.ToJsonString());
        }
        try { await task; }
        finally
        {
            lock (pending)
                if (pending.GetValueOrDefault(path) == task) pending.Remove(path);
        }
    }

    private static async Task WriteAsync(Task previous, string path, string? text)
    {
        try { await previous; }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Console.Error.WriteLine(e.Message); }
        if (text is null) await Task.Run(() => File.Delete(path));
        else await PrivateFile.WriteAsync(path, text, default);
    }

    internal Task FlushAsync()
    {
        lock (pending) return Task.WhenAll(pending.Values);
    }
}
