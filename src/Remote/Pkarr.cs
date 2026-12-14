using System.Buffers.Binary;
using System.Text;
using Makaretu.Dns;
using static Tcode.Remote.IrohNative;

namespace Tcode.Remote;

internal static class Pkarr
{
    private const string Alphabet = "ybndrfg8ejkmcpqxot1uwisza345h769";
    internal const int MaxPayload = 1072;
    internal static long NowMicros => (DateTimeOffset.UtcNow.Ticks - DateTimeOffset.UnixEpoch.Ticks) / 10;

    internal static string Address(string id)
    {
        if (!RemoteProtocol.ValidId(id)) throw new InvalidDataException("Invalid machine id.");
        var encoded = new StringBuilder(52);
        int buffer = 0, bits = 0;
        foreach (byte b in Convert.FromHexString(id))
        {
            buffer = (buffer << 8) | b;
            bits += 8;
            while (bits >= 5)
            {
                bits -= 5;
                encoded.Append(Alphabet[(buffer >> bits) & 31]);
            }
        }
        if (bits != 0) encoded.Append(Alphabet[(buffer << (5 - bits)) & 31]);
        return encoded.ToString();
    }

    internal static string Id(string address)
    {
        if (address.Length != 52) throw new InvalidDataException("Invalid pkarr address.");
        int buffer = 0, bits = 0, index = 0;
        Span<byte> bytes = stackalloc byte[32];
        foreach (var c in address)
        {
            int value = Alphabet.IndexOf(c);
            if (value < 0) throw new InvalidDataException("Invalid pkarr character.");
            buffer = (buffer << 5) | value;
            bits += 5;
            if (bits < 8) continue;
            bits -= 8;
            bytes[index++] = (byte)(buffer >> bits);
        }
        if ((buffer & ((1 << bits) - 1)) != 0) throw new InvalidDataException("Malformed pkarr address.");
        Status status = default;
        var key = EndpointIdFromBytes(NativeBuffer.Bytes(bytes), ref status);
        status.Check();
        return IrohEndpoint.ReadId(key);
    }

    private static NativeBuffer Signed(long micros, ReadOnlySpan<byte> message)
    {
        var heading = Encoding.ASCII.GetBytes(FormattableString.Invariant($"3:seqi{micros}e1:v{message.Length}:"));
        byte[] body = [.. heading, .. message];
        return NativeBuffer.Bytes(body);
    }

    internal static byte[] Create(byte[] secret, string relay, long micros)
    {
        var id = IrohEndpoint.PublicId(secret);
        var answer = new TXTRecord { Name = "_iroh." + Address(id), TTL = TimeSpan.FromSeconds(30) };
        answer.Strings.Add("relay=" + relay);
        var packet = new Message().CreateResponse();
        packet.Answers.Add(answer);
        var dns = packet.ToByteArray();
        if (dns.Length > 1000) throw new InvalidDataException("Oversized signed DNS packet.");
        Status status = default;
        var key = SecretKeyFromBytes(NativeBuffer.Bytes(secret), ref status);
        status.Check();
        var signed = SecretKeySign(key, Signed(micros, dns), ref status);
        status.Check();
        var signature = SignatureToBytes(signed, ref status);
        status.Check();
        var payload = new byte[dns.Length + 72];
        signature.Payload().CopyTo(payload, 0);
        BinaryPrimitives.WriteInt64BigEndian(payload.AsSpan(64), micros);
        dns.CopyTo(payload, 72);
        return payload;
    }

    internal static (long Micros, DialTarget Target) Read(string id, byte[] payload)
    {
        if (payload.Length is < 84 or > MaxPayload || !RemoteProtocol.ValidId(id))
            throw new InvalidDataException("Invalid pkarr payload.");
        long micros = BinaryPrimitives.ReadInt64BigEndian(payload.AsSpan(64));
        if (micros < 0 || micros > NowMicros + 300_000_000) throw new InvalidDataException("Invalid pkarr timestamp.");
        Status status = default;
        var key = EndpointIdFromBytes(NativeBuffer.Bytes(Convert.FromHexString(id)), ref status);
        status.Check();
        var signature = SignatureFromBytes(NativeBuffer.Bytes(payload.AsSpan(0, 64)), ref status);
        status.Check();
        EndpointIdVerify(key, Signed(micros, payload.AsSpan(72)), signature, ref status);
        status.Check();
        var txt = new DnsPacket(payload.AsSpan(72)).Text("_iroh." + Address(id));
        var relay = txt.Where(t => t.StartsWith("relay=", StringComparison.Ordinal)).Select(t => t[6..])
            .FirstOrDefault(RemoteProtocol.ValidUrl);
        var direct = txt.Where(t => t.StartsWith("addr=", StringComparison.Ordinal))
            .SelectMany(t => t[5..].Split(' ')).Where(RemoteProtocol.ValidAddress)
            .Take(RemoteProtocol.AddressLimit).ToArray();
        return (micros, new(id, relay, direct));
    }

    private ref struct DnsPacket(ReadOnlySpan<byte> data)
    {
        private readonly ReadOnlySpan<byte> bytes = data;
        private int cursor;
        private static InvalidDataException Invalid() => new("Invalid pkarr DNS data.");

        private ReadOnlySpan<byte> Take(int length)
        {
            if (length > bytes.Length - cursor) throw Invalid();
            var result = bytes.Slice(cursor, length);
            cursor += length;
            return result;
        }

        private int Number() => BinaryPrimitives.ReadUInt16BigEndian(Take(2));

        private string Name()
        {
            int offset = cursor;
            int limit = bytes.Length;
            var name = new StringBuilder();
            while (offset < limit)
            {
                int size = bytes[offset++];
                if (size == 0)
                {
                    if (limit == bytes.Length) cursor = offset;
                    return name.ToString();
                }
                if (size >= 192)
                {
                    if (offset >= limit) throw Invalid();
                    if (limit == bytes.Length) cursor = offset + 1;
                    limit = offset - 1;
                    offset = ((size & 63) << 8) | bytes[offset];
                    continue;
                }
                if (size > 63 || offset + size > limit || name.Length + size > 253) throw Invalid();
                if (name.Length != 0) name.Append('.');
                var label = bytes.Slice(offset, size);
                name.Append(label.Contains((byte)'.') ? "?" : Encoding.ASCII.GetString(label));
                offset += size;
            }
            throw Invalid();
        }

        internal List<string> Text(string expected)
        {
            Take(4);
            int questions = Number();
            int answers = Number();
            int records = answers + Number() + Number();
            for (int i = 0; i < questions; i++) { Name(); Take(4); }
            var result = new List<string>();
            for (int i = 0; i < records; i++)
            {
                string owner = Name();
                int type = Number();
                Take(6);
                var content = Take(Number());
                if (type != 16) continue;
                while (!content.IsEmpty)
                {
                    int length = content[0];
                    if (length >= content.Length) throw Invalid();
                    if (i < answers && owner.Equals(expected, StringComparison.OrdinalIgnoreCase))
                        result.Add(Encoding.UTF8.GetString(content.Slice(1, length)));
                    content = content[(length + 1)..];
                }
            }
            return result;
        }
    }
}
