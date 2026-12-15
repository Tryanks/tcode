using System.Buffers.Text;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using ZstdSharp;

namespace Tcode.Host;

internal sealed class LegacyCodec(string root) : IDisposable
{
    private readonly Dictionary<uint, Decompressor> decoders = new() { [0] = new() };

    internal void AddDictionary(uint id, byte[] dictionary)
    {
        var decoder = new Decompressor();
        decoder.LoadDictionary(dictionary);
        decoders.Add(id, decoder);
    }

    private readonly record struct Blob(int Position, int Length, string Hash);

    private ref struct Cursor(ReadOnlySpan<byte> bytes)
    {
        private ReadOnlySpan<byte> remaining = bytes;

        internal ReadOnlySpan<byte> Take(int count)
        {
            if (count < 0 || count > remaining.Length) throw new InvalidDataException("Truncated format-2 event.");
            var data = remaining[..count];
            remaining = remaining[count..];
            return data;
        }

        internal ReadOnlySpan<byte> Remaining => remaining;

        internal int VarInt()
        {
            long value = 0;
            for (int shift = 0; shift <= 28; shift += 7)
            {
                byte part = Take(1)[0];
                value |= (long)(part & 0x7f) << shift;
                if ((part & 0x80) == 0) return checked((int)value);
            }
            throw new InvalidDataException("Invalid format-2 record length.");
        }
    }

    internal JsonObject Restore(byte[] encoded)
    {
        JsonObject record;
        try
        {
            record = Decode(encoded);
            if (record["missing_blobs"] == null) return record;
        }
        catch (Exception error) when (error is InvalidDataException or ZstdException or OverflowException)
        {
            record = Unreadable(error.Message);
        }
        record["recovery"] = Convert.ToBase64String(encoded);
        return record;
    }

    private JsonObject Decode(byte[] encoded)
    {
        var reader = new Cursor(encoded);
        var header = reader.Take(3);
        if (header[0] != 2) throw new InvalidDataException($"Unknown record format {header[0]}.");
        var dictionary = (uint)reader.VarInt();
        var count = reader.VarInt();
        if (count > reader.Remaining.Length / 34) throw new InvalidDataException("Truncated format-2 references.");
        var references = new Blob[count];
        int at = 0;
        for (var i = 0; i < references.Length; i++)
        {
            at = checked(at + reader.VarInt());
            references[i] = new Blob(at, reader.VarInt(), Convert.ToHexStringLower(reader.Take(32)));
        }
        var data = reader.Remaining;
        if ((header[1] & 1) != 0)
        {
            if (!decoders.TryGetValue(dictionary, out var decoder))
                throw new InvalidDataException($"Missing history dictionary {dictionary}.");
            data = decoder.Unwrap(data, 512 * 1024 * 1024);
        }
        if (count == 0) return ParseRecord(data);
        using var stream = new MemoryStream();
        JsonArray unavailable = [];
        int offset = 0;
        foreach (var blob in references)
        {
            if (blob.Position > data.Length) throw new InvalidDataException("Invalid format-2 reference offset.");
            stream.Write(data[offset..blob.Position]);
            offset = blob.Position;
            var file = Path.Combine(root, "blobs", "sha256", blob.Hash[..2], blob.Hash[2..]);
            if (ReadBlob(file, blob.Hash, blob.Length) is { } bytes)
                stream.Write(Base64.EncodeToUtf8(bytes));
            else unavailable.Add(blob.Hash);
        }
        stream.Write(data[offset..]);
        var record = ParseRecord(stream.GetBuffer().AsSpan(0, checked((int)stream.Length)));
        if (unavailable.Count > 0) record["missing_blobs"] = unavailable;
        return record;
    }

    internal static byte[]? ReadBlob(string file, string expected, int? encodedLength = null)
    {
        if (!File.Exists(file)) return null;
        var info = new FileInfo(file);
        if (encodedLength is { } n && ((info.Length + 2) / 3) * 4 != n) return null;
        var actual = File.ReadAllBytes(file);
        return expected.Equals(Convert.ToHexString(SHA256.HashData(actual)), StringComparison.OrdinalIgnoreCase)
            ? actual : null;
    }

    internal static JsonObject ParseRecord(ReadOnlySpan<byte> bytes)
    {
        try
        {
            if (JsonNode.Parse(bytes, documentOptions: new JsonDocumentOptions { MaxDepth = 128 }) is JsonObject obj)
            {
                static bool Typed(JsonObject item) => item["type"] is JsonValue type &&
                    type.TryGetValue<string>(out var text) && !string.IsNullOrWhiteSpace(text);
                if (obj["event"] is JsonObject message && Typed(message)) return obj;
                if (Typed(obj)) return new() { ["ts"] = null, ["event"] = obj };
            }
        }
        catch (Exception error) when (error is JsonException or ArgumentException or InvalidOperationException) { }
        return Unreadable(Encoding.UTF8.GetString(bytes));
    }

    internal static JsonObject Unreadable(string line) => new()
    {
        ["ts"] = null,
        ["event"] = new JsonObject { ["type"] = "unreadable_record", ["line"] = line }
    };

    public void Dispose()
    {
        foreach (var value in decoders.Values) value.Dispose();
    }
}
