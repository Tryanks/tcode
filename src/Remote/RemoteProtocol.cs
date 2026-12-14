using System.Buffers;
using System.Buffers.Text;
using System.Globalization;
using System.Net;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Tcode.Remote;

internal static class RemoteProtocol
{
    internal const int Version = ProtocolVersion.Current;
    internal const int ControlLimit = 4096;
    internal const int RosterLimit = 64 * 1024;
    internal const int GroupLimit = 512 * 1024;
    internal const int AddressLimit = 16;
    internal static async Task<JsonObject> ReadMessageAsync(Stream input, CancellationToken cancel, int max, int seconds)
    {
        using var timeout = Timeout(cancel, seconds);
        var line = new ArrayBufferWriter<byte>();
        while (line.WrittenCount <= max)
        {
            var chunk = line.GetMemory(4096);
            int count = await input.ReadAsync(chunk, timeout.Token).ConfigureAwait(false);
            if (count == 0) throw new EndOfStreamException("The connection ended before the message.");
            int end = chunk.Span[..count].IndexOf((byte)'\n');
            line.Advance(end < 0 ? count : end);
            if (end < 0) continue;
            if (line.WrittenCount > max || end + 1 != count) throw new InvalidDataException("Invalid final message.");
            return JsonNode.Parse(line.WrittenSpan) as JsonObject ?? throw new InvalidDataException("Missing message.");
        }
        throw new InvalidDataException("Message exceeds its size limit.");
    }

    internal static long Now => DateTimeOffset.UtcNow.ToUnixTimeSeconds();
    internal static string Secret() => Base64Url.EncodeToString(RandomNumberGenerator.GetBytes(16));
    internal static bool ValidSecret(string? value)
        => value is { Length: 22 } && Base64Url.IsValid(value, out int bytes) && bytes == 16;
    internal static bool EqualSecret(string? presented, string saved)
        => ValidSecret(presented) && CryptographicOperations.FixedTimeEquals(
            Encoding.ASCII.GetBytes(presented!), Encoding.ASCII.GetBytes(saved));
    internal static bool ValidId(string? value) => value is { Length: 64 } && value.All(char.IsAsciiHexDigit);
    internal static bool ValidText(string? value, int max = 256)
        => !string.IsNullOrWhiteSpace(value) && Encoding.UTF8.GetByteCount(value) <= max && !value.Any(char.IsControl);
    internal static bool ValidUrl(string? value)
        => Uri.TryCreate(value, UriKind.Absolute, out var url) && url.Scheme is "http" or "https"
            && url.Host.Length != 0 && url.UserInfo.Length == 0 && url.Fragment.Length == 0;
    internal static bool ValidTarget(string? host, ushort port)
        => port > 0 && ValidText(host, 253) && !host!.Any(c => char.IsWhiteSpace(c) || c is '[' or ']' or '/');
    internal static bool ValidAddress(string value)
        => IPEndPoint.TryParse(value, out var endpoint) && endpoint.Port != 0;
    internal static string[] Strings(JsonNode? value) => value switch
    {
        JsonArray array => array.OfType<JsonValue>().Select(v => v.GetValue<string>()).ToArray(),
        JsonValue single when single.TryGetValue<string>(out var text) => [text],
        _ => []
    };

    internal static JsonArray Array(IEnumerable<string> values)
    {
        var result = new JsonArray();
        foreach (var item in values) result.Add(item);
        return result;
    }

    internal static string String(this JsonObject obj, string key)
        => obj[key] is JsonValue value && value.TryGetValue<string>(out var text)
            ? text : throw new InvalidDataException($"Invalid or missing '{key}' field.");

    internal static JsonObject Claim(string name, string? platform)
    {
        if (!ValidText(name) || platform is { Length: > 0 } && !ValidText(platform))
            throw new InvalidDataException("Invalid device name or platform.");
        var claim = new JsonObject { ["name"] = name.Trim() };
        if (!string.IsNullOrEmpty(platform)) claim["platform"] = platform.Trim();
        return claim;
    }

    internal static CancellationTokenSource Timeout(CancellationToken cancel, int seconds = 5)
    {
        var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        timeout.CancelAfter(TimeSpan.FromSeconds(seconds));
        return timeout;
    }

    internal static Task WriteAsync(Stream output, JsonObject message, CancellationToken cancel, int max = ControlLimit)
    {
        var line = Encoding.UTF8.GetBytes(message.ToJsonString() + "\n");
        if (line.Length > max + 1) throw new InvalidDataException("Control message is too long.");
        return output.WriteAsync(line, cancel).AsTask();
    }

    internal static async Task<JsonObject> ReadAsync(BufferedStream input, CancellationToken cancel,
        int max = ControlLimit, int seconds = 5)
    {
        using var timeout = Timeout(cancel, seconds);
        var line = ArrayPool<byte>.Shared.Rent(max + 1);
        try
        {
            int length = 0;
            while (true)
            {
                if (await input.ReadAsync(line.AsMemory(length, 1), timeout.Token).ConfigureAwait(false) == 0)
                    throw new EndOfStreamException("The connection ended before the control line.");
                if (line[length] == '\n') break;
                if (++length > max) throw new InvalidDataException("Control message is too long.");
            }
            return JsonNode.Parse(line.AsSpan(0, length)) as JsonObject
                ?? throw new InvalidDataException("Invalid control message.");
        }
        catch (JsonException error) { throw new InvalidDataException("Invalid control message.", error); }
        finally { ArrayPool<byte>.Shared.Return(line, clearArray: true); }
    }
}

internal sealed record Invitation(string HostId, string Secret, string? Space, string? Group, string[] Traverse,
    string? Relay, ushort Port)
{
    internal static Invitation Parse(string value)
    {
        static InvalidDataException Invalid() => new("invalid or expired invitation");
        value = value.Trim();
        if (Encoding.UTF8.GetByteCount(value) > 1024 || !Uri.TryCreate(value, UriKind.Absolute, out var url)
            || url.Scheme != "tcode" || url.Host != "pair" || url.UserInfo.Length != 0 || url.Query.Length == 0)
            throw Invalid();
        var fields = new Dictionary<string, string>(StringComparer.Ordinal);
        var sources = new List<string>();
        foreach (var part in url.Query[1..].Split('&'))
        {
            var kv = part.Split('=', 2);
            var key = WebUtility.UrlDecode(kv[0]);
            var data = kv.Length == 2 ? WebUtility.UrlDecode(kv[1]) : "";
            if (key == "traverse") sources.Add(data);
            else if (!fields.TryAdd(key, data)) throw Invalid();
        }
        var id = fields.GetValueOrDefault("id");
        var secret = fields.GetValueOrDefault("secret");
        var space = fields.GetValueOrDefault("space");
        var group = fields.GetValueOrDefault("group");
        var relay = fields.GetValueOrDefault("relay");
        var port = fields.GetValueOrDefault("port");
        if (fields.GetValueOrDefault("v") != "3" || !RemoteProtocol.ValidId(id) || !RemoteProtocol.ValidSecret(secret)
            || space != null && !RemoteProtocol.ValidText(space, 64)
            || group != null && (space != null || !RemoteProtocol.ValidSecret(group))
            || relay != null && !RemoteProtocol.ValidUrl(relay)
            || sources.Count > 8 || sources.Any(s => !(s is "official" || s == "off" && sources.Count == 1 || RemoteProtocol.ValidUrl(s)))
            || !ushort.TryParse(port, NumberStyles.None, CultureInfo.InvariantCulture, out var number) || number == 0
            || number.ToString(CultureInfo.InvariantCulture) != port) throw Invalid();
        return new(id!.ToLowerInvariant(), secret!, space, group, sources.Distinct().ToArray(), relay, number);
    }

    internal string Url()
    {
        var link = new StringBuilder($"tcode://pair?v=3&id={HostId}&secret={Secret}");
        if (Space != null) link.Append("&space=").Append(Uri.EscapeDataString(Space));
        if (Group != null) link.Append("&group=").Append(Uri.EscapeDataString(Group));
        foreach (var source in Traverse.Take(8)) link.Append("&traverse=").Append(Uri.EscapeDataString(source));
        if (Relay != null) link.Append("&relay=").Append(Uri.EscapeDataString(Relay));
        link.Append("&port=").Append(Port.ToString(CultureInfo.InvariantCulture));
        if (link.Length > 1024) throw new InvalidDataException("Invitation exceeds 1024 bytes. Shorten the Traverse list.");
        return link.ToString();
    }

    internal string[] Addresses(string? address)
    {
        if (string.IsNullOrWhiteSpace(address)) return [];
        if (!IPAddress.TryParse(address.Trim(), out var ip)) throw new InvalidDataException("Enter an IP address.");
        return [new IPEndPoint(ip, Port).ToString()];
    }
}
