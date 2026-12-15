using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal static class StaticVisual
{
    internal const int Limit = 512 * 1024;
    private static readonly UTF8Encoding Utf8 = new(false, true);

    public static async Task<JsonObject> ShowAsync(HostRuntime host, SessionState session, JsonObject args,
        CancellationToken cancel)
    {
        if (!Flag(host.Settings["visualize"]?["enabled"], true))
            throw new ProtocolException("disabled", "tcode_visualize is turned off in Settings → Control.");
        var peer = host.CallerPeer(session);
        var title = args.Required("title").Trim();
        var page = Text(args["html"]);
        if (string.IsNullOrWhiteSpace(page))
        {
            var path = Text(args["path"])?.Trim();
            if (string.IsNullOrEmpty(path) || !Path.IsPathFullyQualified(path))
                throw new ProtocolException("invalid_argument", "Provide inline HTML or an absolute host file path.");
            var root = peer.SpaceId is not null ? session.Cwd : null;
            page = await Task.Run(() => ReadAsync(path, root, cancel), cancel);
            if (peer.SpaceId != host.CallerPeer(session).SpaceId)
                throw new ProtocolException("out_of_scope", "The thread's space changed during the read.");
        }
        else if (Utf8.GetByteCount(page) > Limit)
            throw new ProtocolException("too_large", $"HTML exceeds the maximum size of {Limit} bytes.");
        var result = new JsonObject { ["rendered"] = true, ["title"] = title };
        if (ContainsScript(page))
            result["note"] = "JavaScript (<script>) is not executed. Only static HTML, CSS, and inline SVG are rendered.";
        cancel.ThrowIfCancellationRequested();
        if (host.Sessions.GetValueOrDefault(session.Id) == session)
        {
            var history = host.SessionsDriver?.Timeline(session) ?? SessionTimeline.Fold(session.Records);
            if (history.FindVisual(args, fromGateway: false) is null)
            {
                string source = string.IsNullOrWhiteSpace(Text(args["html"])) ? "path" : "html";
                var input = new JsonObject { ["title"] = title, [source] = args[source]?.DeepClone() };
                host.Append(session, new AgentEvent(AgentKind.ItemCompleted, new JsonObject
                {
                    ["id"] = $"visualize-{Guid.NewGuid():N}", ["from_visualize"] = true,
                    ["content"] = new JsonObject
                    {
                        ["kind"] = "tool_call", ["name"] = "tcode_visualize/visualize", ["input"] = input,
                        ["status"] = "completed", ["output"] = result.ToJsonString()
                    }
                }));
            }
        }
        return result;
    }

    private static async Task<string> ReadAsync(string path, string? root, CancellationToken cancel)
    {
        path = Path.GetFullPath(path);
        if (root is not null)
        {
            var relative = Path.GetRelativePath(root, path);
            if (Path.IsPathRooted(relative) || relative.Split(Path.DirectorySeparatorChar).Contains(".."))
                throw new ProtocolException("out_of_scope", "Choose a file in this checkout.");
            var current = root;
            foreach (var part in relative.Split(Path.DirectorySeparatorChar))
            {
                current = Path.Combine(current, part);
                if ((File.GetAttributes(current) & FileAttributes.ReparsePoint) != 0)
                    throw new ProtocolException("out_of_scope", "A shared thread cannot use a link as a visual path.");
            }
        }
        var info = new FileInfo(path);
        if (!info.Exists || (info.Attributes & (FileAttributes.Directory | FileAttributes.Device)) != 0 || info.Length == 0)
            throw new ProtocolException("invalid_argument", "Choose a nonempty regular HTML file.");
        if (info.Length > Limit) throw new ProtocolException("too_large", $"File exceeds {Limit} bytes.");
        await using var input = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read, 4096,
            FileOptions.Asynchronous | FileOptions.SequentialScan);
        if (!input.CanSeek) throw new ProtocolException("invalid_argument", "Choose a regular HTML file.");
        var bytes = new byte[Limit + 1];
        var length = await input.ReadAtLeastAsync(bytes, bytes.Length, false, cancel);
        if (length > Limit) throw new ProtocolException("too_large", $"File exceeds {Limit} bytes.");
        string html;
        try { html = Utf8.GetString(bytes, 0, length); }
        catch (DecoderFallbackException) { throw new ProtocolException("invalid_argument", "File is not UTF-8 text."); }
        if (string.IsNullOrWhiteSpace(html)) throw new ProtocolException("invalid_argument", "The HTML file is empty.");
        return html;
    }

    private static bool ContainsScript(ReadOnlySpan<char> page)
    {
        const string start = "<script";
        while (true)
        {
            var index = page.IndexOf(start, StringComparison.OrdinalIgnoreCase);
            if (index < 0) return false;
            page = page[(index + start.Length)..];
            if (page.IsEmpty || page[0] is '>' or '/' || char.IsAscii(page[0]) && char.IsWhiteSpace(page[0])) return true;
        }
    }
}
