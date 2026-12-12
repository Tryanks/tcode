using System.Runtime.CompilerServices;
using System.Security.Cryptography;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace Tcode;

internal sealed class ImageArchive(string folder) : JsonConverter<AgentImage>
{
    private readonly ConditionalWeakTable<byte[], string> references = new();

    public override AgentImage Read(ref Utf8JsonReader reader, Type type, JsonSerializerOptions options)
    {
        using var entry = JsonDocument.ParseValue(ref reader);
        var value = entry.RootElement;
        var hash = value.GetProperty("hash").GetString();
        var name = value.GetProperty("name").GetString() ?? "Image";
        var media = value.GetProperty("type").GetString() ?? "";
        if (hash is not { Length: 64 } || !hash.All(char.IsAsciiHexDigit))
            throw new JsonException("Invalid image reference.");

        byte[] bytes;
        try
        {
            var file = new FileInfo(Path.Combine(folder, hash));
            if (!file.Exists || file.Length > Attachments.Limit) return new(name, media, []);
            bytes = File.ReadAllBytes(file.FullName);
            if (Digest(bytes) != hash) bytes = [];
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { bytes = []; }
        return new(name, media, bytes) { ArchiveKey = hash };
    }

    public override void Write(Utf8JsonWriter writer, AgentImage image, JsonSerializerOptions options)
    {
        var hash = image.ArchiveKey ?? references.GetValue(image.Data, Save);
        writer.WriteStartObject();
        writer.WriteString("name", image.Name);
        writer.WriteString("type", image.MediaType);
        writer.WriteString("hash", hash);
        writer.WriteEndObject();
    }

    private static string Digest(byte[] bytes) => Convert.ToHexString(SHA256.HashData(bytes));

    private string Save(byte[] data)
    {
        var hash = Digest(data);
        if (OperatingSystem.IsWindows()) Directory.CreateDirectory(folder);
        else Directory.CreateDirectory(folder, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        string path = Path.Combine(folder, hash);
        if (File.Exists(path) && File.ReadAllBytes(path).AsSpan().SequenceEqual(data)) return hash;
        var temporary = Path.Combine(folder, Path.GetRandomFileName());
        try
        {
            using (var output = File.Open(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                output.Write(data);
                output.Flush(true);
            }
            File.Move(temporary, path, true);
        }
        finally { File.Delete(temporary); }
        return hash;
    }
}
