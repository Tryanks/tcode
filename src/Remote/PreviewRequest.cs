using System.Globalization;
using System.Text;

namespace Tcode.Remote;

internal sealed record PreviewRequest(string Method, Uri Target, Dictionary<string, string> Headers,
    long Size, bool Chunked, bool Upgrade)
{
    private const int HeadLimit = 65536;
    internal bool Connect => Method == "CONNECT";

    private static InvalidDataException Bad() => new("Invalid HTTP request for the native preview.");
    private static bool Token(string value)
        => value.Length > 0 && value.All(c => char.IsAsciiLetterOrDigit(c) || "!#$%&'*+-.^_|~".Contains(c));

    private static async Task<string> LineAsync(Stream input, CancellationToken cancel)
    {
        var line = new StringBuilder();
        var next = new byte[1];
        while (line.Length < HeadLimit)
        {
            await input.ReadExactlyAsync(next, cancel);
            if (next[0] == '\r')
            {
                await input.ReadExactlyAsync(next, cancel);
                if (next[0] != '\n') throw Bad();
                return line.ToString();
            }
            if (next[0] is < 32 and not 9 or 127) throw Bad();
            line.Append((char)next[0]);
        }
        throw Bad();
    }

    internal static async Task<PreviewRequest> ReadAsync(Stream input, CancellationToken cancel)
    {
        var start = await LineAsync(input, cancel);
        var parts = start.Split(' ');
        if (parts.Length != 3 || !Token(parts[0]) || parts[2] is not ("HTTP/1.1" or "HTTP/1.0")) throw Bad();
        bool connect = parts[0] == "CONNECT";
        if (connect && parts[1].IndexOfAny(['/', '?', '#', '\\']) >= 0) throw Bad();
        var url = connect ? "https://" + parts[1] : parts[1];
        if (!Uri.TryCreate(url, UriKind.Absolute, out var target) || (!connect && target.Scheme != "http")
            || target.UserInfo.Length != 0 || target.Port <= 0 || target.Fragment.Length > 0 ||
            !RemoteProtocol.ValidTarget(target.IdnHost, (ushort)target.Port)) throw Bad();
        var fields = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        int length = start.Length + 2;
        while (true)
        {
            var line = await LineAsync(input, cancel);
            length += line.Length + 2;
            if (length > HeadLimit) throw Bad();
            if (line.Length == 0) break;
            var separator = line.IndexOf(':');
            if (separator < 1 || !Token(line[..separator])) throw Bad();
            var key = line[..separator].ToLowerInvariant();
            var value = line[(separator + 1)..].Trim(' ', '\t');
            if (!fields.TryAdd(key, value))
            {
                if (key is "host" or "transfer-encoding" or "content-length" or "upgrade") throw Bad();
                fields[key] += ", " + value;
            }
        }
        long size = 0;
        var chunked = fields.TryGetValue("transfer-encoding", out var transfer);
        if (chunked && !string.Equals(transfer, "chunked", StringComparison.OrdinalIgnoreCase)) throw Bad();
        if (fields.TryGetValue("content-length", out var count) &&
            (chunked || !long.TryParse(count, NumberStyles.None, CultureInfo.InvariantCulture, out size))) throw Bad();
        bool upgrade = string.Equals(fields.GetValueOrDefault("upgrade"), "websocket", StringComparison.OrdinalIgnoreCase);
        if ((connect || upgrade) && (chunked || size != 0)) throw Bad();
        return new PreviewRequest(parts[0], target, fields, size, chunked, upgrade);
    }

    internal byte[] Header()
    {
        var nominated = (Headers.GetValueOrDefault("connection") ?? "").Split(',', StringSplitOptions.TrimEntries);
        var head = new StringBuilder();
        head.Append(Method).Append(' ').Append(Target.PathAndQuery).Append(" HTTP/1.1\r\nHost: ")
            .Append(Target.Host).Append(':').Append(Target.Port).Append("\r\nConnection: ")
            .Append(Upgrade ? "Upgrade" : "close").Append("\r\n");
        foreach (var (name, value) in Headers)
        {
            if (name is "host" or "proxy-authorization" or "proxy-connection" or "connection" or "keep-alive" or "trailer"
                || name == "upgrade" && !Upgrade || name is not ("content-length" or "transfer-encoding" or "upgrade")
                && nominated.Contains(name, StringComparer.OrdinalIgnoreCase)) continue;
            head.Append(name).Append(": ").Append(value).Append("\r\n");
        }
        return Encoding.Latin1.GetBytes(head.Append("\r\n").ToString());
    }

    internal async Task UploadAsync(Stream input, Stream output, CancellationToken cancel)
    {
        if (Size == 0 && !Chunked) return;
        var buffer = new byte[16384];
        async Task CopyAsync(long bytes)
        {
            while (bytes > 0)
            {
                var memory = buffer.AsMemory(0, (int)Math.Min(buffer.Length, bytes));
                int count = await input.ReadAsync(memory, cancel);
                if (count == 0) throw new EndOfStreamException();
                await output.WriteAsync(memory[..count], cancel);
                bytes -= count;
            }
        }
        if (!Chunked) { await CopyAsync(Size); return; }
        while (true)
        {
            var header = (await LineAsync(input, cancel)).Split(';', 2)[0];
            if (!long.TryParse(header, NumberStyles.AllowHexSpecifier, CultureInfo.InvariantCulture, out var size) || size < 0)
                throw Bad();
            if (size == 0)
            {
                int length = 0;
                while (await LineAsync(input, cancel) is { Length: > 0 } trailer)
                    if ((length += trailer.Length + 2) > HeadLimit) throw Bad();
                await output.WriteAsync("0\r\n\r\n"u8.ToArray(), cancel);
                return;
            }
            await output.WriteAsync(Encoding.ASCII.GetBytes($"{size:x}\r\n"), cancel);
            await CopyAsync(size);
            if ((await LineAsync(input, cancel)).Length != 0) throw Bad();
            await output.WriteAsync("\r\n"u8.ToArray(), cancel);
        }
    }
}
