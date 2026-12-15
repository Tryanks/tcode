using System.Runtime.CompilerServices;
using System.Text;
using System.Text.Json.Nodes;
using Meziantou.Framework.Imaging;

namespace Tcode.Host;

public sealed class HistoryModule : IHostModule, IOriginalSource
{
    private HostRuntime host = null!;
    private readonly ConditionalWeakTable<SessionState, Cached> cache = new();
    private sealed class Cached
    {
        internal long Revision;
        internal SessionTimeline Timeline = new();
    }

    public void Register(HostRuntime runtime)
    {
        host = runtime;
        host.Originals = this;
        host.Topic("session_events", Subscribe);
        host.Query("session_history_page", call => Window(call, true));
        host.Query("thread_turn_marks", call => Wire.Tag("thread_turn_marks", Timeline(Session(call)).TurnMarks()));
        host.Query("thread_anchor_turn", Anchor);
        host.Query("search_session_content", new SessionSearch(host).Search);
        host.Query("read_item_output", ReadOutput);
        host.Query("read_item_image", ReadImage);
        host.Query("read_item_image_preview", ReadPreview);
        host.Query("render_thread_export", Export);
    }

    private SessionState Session(HostCall call) => host.Session(call.SessionId);

    private SessionTimeline Timeline(SessionState session)
    {
        if (host.SessionsDriver is { } driver) return driver.Timeline(session);
        var cached = cache.GetValue(session, _ => new());
        if (cached.Revision != session.Records.Revision)
        {
            cached.Timeline = new();
            cached.Revision = session.Records.Revision;
        }
        var timeline = cached.Timeline;
        for (var i = timeline.Count; i < session.Records.Count; i++) timeline.Apply(session.Records[i]);
        return timeline;
    }

    private JsonObject Subscribe(HostCall call)
    {
        try { return Window(call, false); }
        catch (ProtocolException error) { return Wire.Tag("session_history_error", error.ToJson()); }
    }

    private JsonObject Window(HostCall call, bool page)
    {
        var session = Session(call);
        return HistoryWindow.Window(session, Timeline(session), call, page);
    }

    private async Task<JsonObject> Export(HostCall call)
    {
        var session = Session(call);
        string format = call.Args.Required("format");
        var meta = session.Meta.DeepClone().AsObject();
        var records = session.Records.ToArray();
        try { await host.FlushAsync(call.Cancel); }
        catch (Exception error) when (error is not OperationCanceledException)
        {
            throw new ProtocolException("store_flush_failed", error.Message);
        }
        var result = await Task.Run(() => ThreadExport.Render(meta, records, format, call.Cancel), call.Cancel);
        host.AuthorizeOriginal(call);
        if (Session(call) != session) throw new ProtocolException("session_not_found", "The thread was replaced while exporting.");
        return result;
    }

    private JsonObject Anchor(HostCall call)
    {
        var position = (long?)call.Args["position"] ?? throw new ProtocolException("decode_error", "Missing anchor position.");
        var entry = Timeline(Session(call)).Entries.LastOrDefault(entry => entry.Row <= position);
        return Wire.Tag("thread_anchor_turn", entry?.Turn);
    }

    private JsonObject Item(HostCall call)
    {
        var session = Session(call);
        return Timeline(session).Last(call.Args.Required("item_id"))?.Content
            ?? throw new ProtocolException("item_not_found", "This item no longer exists.");
    }

    private JsonObject ReadOutput(HostCall call)
    {
        var output = Item(call)["output"];
        if (output is null) throw new ProtocolException("output_not_found", "The item has no output.");
        return Wire.Tag("item_output", output);
    }

    private (string Content, string? Mime) ImageContent(HostCall call)
    {
        var data = Item(call);
        int index = (int?)call.Args["image_index"] ?? 0;
        JsonNode? image = data["image_reads"] is JsonArray list && index >= 0 && index < list.Count
            ? list[index] : index == 0 ? data["image"] : null;
        if ((string?)image?["data_base64"] is not { Length: > 0 } bytes)
            throw new ProtocolException("image_not_found", "The original image is unavailable.");
        return (bytes, (string?)image["media_type"]);
    }

    private JsonObject ReadImage(HostCall call)
    {
        var (base64, _) = ImageContent(call);
        long limit = HostFiles.ReadLimit(call.Args["max_bytes"]);
        if (!call.Peer.IsLocal) limit = Math.Min(limit, HostFiles.NetworkLimit);
        if (base64.Length / 4L * 3 - (base64.EndsWith("==", StringComparison.Ordinal) ? 2 : base64.EndsWith('=') ? 1 : 0) > limit)
            throw new ProtocolException("image_too_large", "This image exceeds the requested limit.");
        return Wire.Tag("file_bytes", base64);
    }

    private Task<JsonObject> ReadPreview(HostCall call)
    {
        var (base64, _) = ImageContent(call);
        int width = (int?)call.Args["width"] ?? 0, height = (int?)call.Args["height"] ?? 0;
        var directory = host.DataDirectory;
        return Task.Run(() =>
        {
            var preview = HostFiles.CachedPreviewBytes(directory, Convert.FromBase64String(base64), width, height);
            return Wire.Tag("file_bytes", Convert.ToBase64String(preview));
        }, call.Cancel);
    }

    public Task<OriginalData> OpenAsync(HostPeer peer, JsonObject target, CancellationToken cancel)
    {
        var type = target.Required("type");
        var operation = type switch
        {
            "file" => "read_file_bytes", "item" => "read_item_image", "record" => "session_history_page",
            _ => throw new ProtocolException("decode_error", "Unknown original target.")
        };
        var call = new HostCall(peer, operation, target, cancel);
        host.AuthorizeOriginal(call);
        cancel.ThrowIfCancellationRequested();
        if (type == "file")
        {
            var access = new WorkspaceAccess(host, peer);
            var path = target.Required("path");
            return Task.Run(() =>
            {
                var resolved = access.Read(path);
                var stream = new FileStream(resolved, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete,
                    65536, FileOptions.Asynchronous | FileOptions.SequentialScan);
                try
                {
                    var mime = Path.GetExtension(resolved).ToLowerInvariant() switch
                    {
                        ".png" => "image/png", ".gif" => "image/gif", ".jpeg" or ".jpg" => "image/jpeg",
                        ".webp" => "image/webp", ".svg" => "image/svg+xml", ".pdf" => "application/pdf",
                        _ => "application/octet-stream"
                    };
                    return new OriginalData(stream, stream.Length, mime);
                }
                catch { stream.Dispose(); throw; }
            }, cancel);
        }
        if (type == "record")
        {
            var records = Session(call).Records;
            var row = (int?)target["row"] ?? -1;
            if (row < 0 || row >= records.Count) throw new ProtocolException("invalid_row", "No original at this position.");
            if (records[row]["missing_blobs"] != null) throw new ProtocolException("missing_attachment", "An image is missing.");
            var bytes = Encoding.UTF8.GetBytes(records[row].ToJsonString());
            return Task.FromResult(new OriginalData(new MemoryStream(bytes, writable: false), bytes.Length, "application/json"));
        }
        var (base64, media) = ImageContent(call);
        return Task.Run(() =>
        {
            var bytes = Convert.FromBase64String(base64);
            int? width = null, height = null;
            try
            {
                var info = Image.Identify(bytes);
                width = info.Width;
                height = info.Height;
            }
            catch (ImageException) { }
            return new OriginalData(new MemoryStream(bytes, writable: false), bytes.Length, media, width, height);
        }, cancel);
    }
}
