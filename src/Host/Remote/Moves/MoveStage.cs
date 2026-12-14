using System.Security.Cryptography;
using System.Text.Json.Nodes;
using Tcode.Remote;
using static Tcode.Host.WorkspaceAccess;

namespace Tcode.Host;

internal sealed class MoveStage(string data, string id, string machine)
{
    internal string Folder { get; } = MoveArchives.Location(data, id, true);
    private string Header => Path.Combine(Folder, "begin.json");
    internal string Placement => Path.Combine(Folder, "placed.json");

    internal async Task<JsonObject?> ReadAsync(CancellationToken cancel)
    {
        if (!File.Exists(Header)) return null;
        RequireUnder(Folder, Header);
        var staged = JsonNode.Parse(await File.ReadAllTextAsync(Header, cancel))!.AsObject();
        if (staged["source"] != null && (string?)staged["source"] != machine)
            throw RemoteAccess.Outside("project transfer");
        MoveArchives.CheckParts(staged["parts"]!.AsArray(), staged["git"]!.GetValue<bool>());
        return staged;
    }

    internal async Task<JsonArray> BeginAsync(JsonObject request, CancellationToken cancel)
    {
        var parts = request["parts"]!.AsArray();
        MoveArchives.CheckParts(parts, request["git"]!.GetValue<bool>());
        var previous = await ReadAsync(cancel);
        var staged = request.DeepClone().AsObject();
        staged.Remove("move_id");
        staged["source"] = machine;
        if (File.Exists(Placement) && !JsonNode.DeepEquals(previous, staged))
            throw new ProtocolException("move_busy", "The destination is finishing this move.");
        ProfilePaths.CreatePrivateDirectory(Folder);
        var received = new JsonArray();
        foreach (var part in parts.OfType<JsonObject>())
        {
            var name = part.Required("name");
            var path = Path.Combine(Folder, name);
            RequireUnder(Folder, path);
            bool same = previous?["parts"]!.AsArray().Any(saved => JsonNode.DeepEquals(saved, part)) == true;
            var file = new FileInfo(path);
            if (same && file.Exists && file.Length == (long)part["size"]!)
            {
                await using var input = file.OpenRead();
                same = Convert.ToHexStringLower(await SHA256.HashDataAsync(input, cancel))
                    .Equals(part.Required("sha256"), StringComparison.OrdinalIgnoreCase);
            }
            if (!same || !file.Exists || file.Length > (long)part["size"]!)
            {
                await using var empty = File.Create(path);
                received.Add(new JsonArray(name, 0L));
            }
            else received.Add(new JsonArray(name, file.Length));
        }
        await PrivateFile.WriteAsync(Header, staged.ToJsonString(), cancel);
        return received;
    }

    internal async Task<long> AppendAsync(JsonObject request, CancellationToken cancel)
    {
        var staged = await ReadAsync(cancel) ?? throw new ProtocolException("move_not_staged", "The project is not staged.");
        var name = request.Required("part");
        var expected = staged["parts"]!.AsArray().OfType<JsonObject>().SingleOrDefault(p => (string?)p["name"] == name)
            ?? throw new InvalidDataException("The file is not a declared move part.");
        var offset = request["offset"]!.GetValue<long>();
        var value = request.String("bytes");
        if (value.Length > (MoveArchives.ChunkSize + 2) / 3 * 4) throw new InvalidDataException("The move chunk is too large.");
        var bytes = Convert.FromBase64String(value);
        var path = Path.Combine(Folder, name);
        RequireUnder(Folder, path);
        await using var file = new FileStream(path, FileMode.Open, FileAccess.Write, FileShare.None, 65536, true);
        if (offset != file.Length) return file.Length;
        if (bytes.Length > MoveArchives.ChunkSize || bytes.Length > (long)expected["size"]! - offset)
            throw new InvalidDataException("The chunk exceeds the declared size.");
        file.Position = offset;
        await file.WriteAsync(bytes, cancel);
        await file.FlushAsync(cancel);
        return file.Length;
    }

    internal void Discard()
    {
        if (Directory.Exists(Folder)) Directory.Delete(Folder, recursive: true);
    }
}
