using System.IO.Hashing;
using Tcode.Remote;
using static System.Buffers.Binary.BinaryPrimitives;

namespace Tcode.Traverse;

internal sealed class LegacyPkarr
{
    private const int PageSize = 4096;
    private readonly Stream input;
    private readonly int reserved;
    private readonly long regionSize;
    private readonly HashSet<long> visited = [];
    private readonly byte[] slot;
    private delegate void Visit(ReadOnlySpan<byte> key, ReadOnlySpan<byte> value);

    private static InvalidDataException Invalid()
        => new("Cannot safely import the legacy pkarr.redb store. Stop the old Traverse service and check the file.");

    private LegacyPkarr(Stream input)
    {
        this.input = input;
        Span<byte> header = stackalloc byte[320];
        input.ReadExactly(header);
        ReadOnlySpan<byte> signature = [114, 101, 100, 98, 26, 10, 169, 13, 10];
        if (!header[..9].SequenceEqual(signature) || ReadInt32LittleEndian(header[12..]) != PageSize)
            throw Invalid();
        int active = header[9] & 1;
        if ((header[9] & 8) != 0) active ^= 1;
        slot = header.Slice(64 + active * 128, 128).ToArray();
        if (slot[0] != 3) throw Invalid();
        Checksum(slot, 112, ReadUInt128LittleEndian(slot.AsSpan(112)));
        reserved = ReadInt32LittleEndian(header[16..]);
        var capacity = ReadInt32LittleEndian(header[20..]);
        if (reserved is < 0 or > 1048576 || capacity is < 1 or > 1048576) throw Invalid();
        regionSize = (reserved + (long)capacity) * PageSize;
    }

    private static void Checksum(ReadOnlySpan<byte> page, int length, UInt128 checksum)
    {
        if (length < 4 || length > page.Length || XxHash128.HashToUInt128(page[..length]) != checksum) throw Invalid();
    }

    private ReadOnlySpan<byte> Page(ulong id)
    {
        int order = (int)(id >> 59);
        if (order > 8) throw Invalid();
        long index = (long)(id & (0xfffffUL >> order));
        long region = (long)((id >> 20) & 0xfffff);
        var bytes = PageSize << order;
        long offset = (1L + reserved) * PageSize + region * regionSize + index * bytes;
        if (offset + bytes > input.Length || !visited.Add(offset)) throw Invalid();
        input.Position = offset;
        byte[] data = new byte[bytes];
        input.ReadExactly(data);
        return data;
    }

    private void Walk(ulong id, UInt128 checksum, bool records, int depth, Visit visit)
    {
        if (depth > 32) throw Invalid();
        var page = Page(id);
        int count = ReadUInt16LittleEndian(page[2..]);
        if (count == 0) throw Invalid();
        if (page[0] == 2)
        {
            int children = count + 1;
            int ids = 8 + children * 16;
            int keys = ids + children * 8;
            if (keys + 4 * count > page.Length) throw Invalid();
            int end = records ? keys + count * 32 : ReadInt32LittleEndian(page[(keys + (count - 1) * 4)..]);
            Checksum(page, end, checksum);
            for (int i = 0; i < children; i++)
                Walk(ReadUInt64LittleEndian(page[(ids + i * 8)..]), ReadUInt128LittleEndian(page[(8 + 16 * i)..]),
                    records, depth + 1, visit);
            return;
        }
        if (page[0] != 1) throw Invalid();
        int values = records ? 4 : 4 + 4 * count;
        int key = values + 4 * count;
        if (key > page.Length) throw Invalid();
        int value = records ? key + count * 32 : ReadInt32LittleEndian(page[(values - 4)..]);
        int last = ReadInt32LittleEndian(page[(key - 4)..]);
        if (value < key || value > last) throw Invalid();
        Checksum(page, last, checksum);
        for (int i = 0; i < count; i++)
        {
            int keyEnd = records ? key + 32 : ReadInt32LittleEndian(page[(4 + i * 4)..]);
            int valueEnd = ReadInt32LittleEndian(page[(values + i * 4)..]);
            if (keyEnd < key || keyEnd > value || valueEnd < value || valueEnd > last) throw Invalid();
            visit(page[key..keyEnd], page[value..valueEnd]);
            key = keyEnd;
            value = valueEnd;
        }
    }

    internal static void Import(string path, long cutoff, Action<string, byte[], long> accept)
    {
        using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.None);
        var source = new LegacyPkarr(file);
        if (source.slot[1] == 0) return;
        bool found = false;
        source.Walk(ReadUInt64LittleEndian(source.slot.AsSpan(8)), ReadUInt128LittleEndian(source.slot.AsSpan(16)),
            false, 0, (name, definition) =>
            {
                if (!name.SequenceEqual("records"u8)) return;
                if (definition.Length < 52 || definition[0] != 3 || definition[42] != 1 ||
                    ReadInt32LittleEndian(definition[43..]) != 32 || definition[47] != 0) throw Invalid();
                found = true;
                if (definition[9] == 0) return;
                long expected = ReadInt64LittleEndian(definition[1..]);
                long seen = 0;
                source.Walk(ReadUInt64LittleEndian(definition[10..]), ReadUInt128LittleEndian(definition[18..]),
                    true, 0, (key, value) =>
                    {
                        seen++;
                        if (value.Length < 8 || value.Length > Pkarr.MaxPayload + 8) throw Invalid();
                        long at = ReadInt64BigEndian(value);
                        if (at < cutoff) return;
                        string id = Convert.ToHexStringLower(key);
                        byte[] packet = value[8..].ToArray();
                        Pkarr.Read(id, packet);
                        accept(id, packet, at);
                    });
                if (expected != seen) throw Invalid();
            });
        if (!found) throw Invalid();
    }
}
