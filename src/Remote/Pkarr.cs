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
        return Convert.ToHexStringLower(bytes);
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
        var packet = new Message();
        packet.Read(payload[72..]);
        var name = "_iroh." + Address(id);
        var txt = packet.Answers.OfType<TXTRecord>()
            .Where(answer => answer.Name.ToString().TrimEnd('.').Equals(name, StringComparison.OrdinalIgnoreCase))
            .SelectMany(answer => answer.Strings).ToArray();
        var relay = txt.Where(t => t.StartsWith("relay=", StringComparison.Ordinal)).Select(t => t[6..])
            .FirstOrDefault(RemoteProtocol.ValidUrl);
        var direct = txt.Where(t => t.StartsWith("addr=", StringComparison.Ordinal))
            .SelectMany(t => t[5..].Split(' ')).Where(RemoteProtocol.ValidAddress)
            .Take(RemoteProtocol.AddressLimit).ToArray();
        return (micros, new(id, relay, direct));
    }
}
