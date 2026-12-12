using System.Text.Json;
using System.Text.Json.Serialization;

namespace Tcode;

internal sealed record Profile(Harness Provider, string? Model = null, string? Executable = null, string[]? Arguments = null)
{
    public static string Name(Harness provider) => provider switch
    {
        Harness.Claude => "Claude Code",
        Harness.Pi => "pi",
        Harness.Acp => "Custom ACP",
        _ => provider.ToString()
    };
}

internal sealed record Conversation(Guid Id, string Directory, string Title, Profile Agent)
{
    public string? Session { get; init; }
    public DateTimeOffset Updated { get; init; } = DateTimeOffset.UtcNow;
    public bool Archived { get; init; }
    public bool Pinned { get; init; }
    public Message[] Messages { get; init; } = [];
    public Message[] Queue { get; init; } = [];
    public bool Interrupted { get; init; }
    public Conversation Add(string role, string text) => this with
    {
        Messages = [.. Messages, new Message(Guid.NewGuid(), role, text)]
    };

    public Conversation Append(AgentEvent item)
    {
        if (item.Kind == EventKind.Session) return this with { Session = item.Content };
        if (item.Content.Length == 0) return this;
        string role = item.Kind == EventKind.Text ? "assistant" : item.Kind.ToString().ToLowerInvariant();
        if (role is "assistant" or "thinking" && Messages.LastOrDefault() is { } last && last.Role == role)
        {
            var next = (Message[])Messages.Clone();
            next[^1] = last with { Text = last.Text + item.Content };
            return this with { Messages = next };
        }
        return Add(role, item.Content);
    }
}

internal sealed record Library
{
    public string[] Projects { get; init; } = [];
    public Conversation[] Threads { get; init; } = [];
    public Profile[] Profiles { get; init; } = [];
    public Harness DefaultAgent { get; init; } = Harness.Codex;
    public Profile Resolve(Harness provider) => Profiles.FirstOrDefault(p => p.Provider == provider) ?? new(provider);
    public Conversation? Find(Guid id) => Threads.FirstOrDefault(t => t.Id == id);
    public Library Replace(Conversation thread) =>
        this with { Threads = Threads.Select(t => t.Id == thread.Id ? thread : t).ToArray() };
}

[JsonSourceGenerationOptions(UseStringEnumConverter = true)]
[JsonSerializable(typeof(Library))]
[JsonSerializable(typeof(string[]))]
internal sealed partial class WorkspaceJson : JsonSerializerContext;

internal sealed class LibraryStore(string path)
{
    public static string DefaultPath()
    {
        var home = Environment.GetEnvironmentVariable("TCODE_HOME");
        if (string.IsNullOrWhiteSpace(home))
            home = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Tcode");
        return Path.GetFullPath(Path.Combine(home, "library.json"));
    }

    public IDisposable Lock()
    {
        EnsureDirectory();
        return File.Open(path + ".lock", FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None);
    }

    private void EnsureDirectory()
    {
        var directory = Path.GetDirectoryName(Path.GetFullPath(path))!;
        if (OperatingSystem.IsWindows()) Directory.CreateDirectory(directory);
        else Directory.CreateDirectory(directory, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
    }

    public Library Read()
    {
        if (!File.Exists(path)) return new();
        using var input = File.OpenRead(path);
        var library = JsonSerializer.Deserialize(input, WorkspaceJson.Default.Library) ?? throw new InvalidDataException(path);
        return library with
        {
            Threads = library.Threads.Select(t => t.Interrupted
                ? t.Add("status", "Interrupted when Tcode closed.") with { Interrupted = false }
                : t).ToArray()
        };
    }

    public void Write(Library library)
    {
        EnsureDirectory();
        var temporary = path + ".new";
        try
        {
            using (var file = new FileStream(temporary, FileMode.Create, FileAccess.Write, FileShare.None))
            {
                if (!OperatingSystem.IsWindows()) File.SetUnixFileMode(temporary, UnixFileMode.UserRead | UnixFileMode.UserWrite);
                JsonSerializer.Serialize(file, library, WorkspaceJson.Default.Library);
                file.Flush(true);
            }
            File.Move(temporary, path, true);
        }
        finally { File.Delete(temporary); }
    }
}
