using System.Text;
using System.Text.Json.Nodes;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Import;

internal sealed class CodexRollouts(ExternalHistory files, CancellationToken cancel)
{
    private readonly HashSet<string> visited = new(ExternalHistory.Paths);

    internal IEnumerable<JsonObject> Rows(string path, long? end = null)
    {
        cancel.ThrowIfCancellationRequested();
        if (!visited.Add(path)) throw new InvalidDataException("Cyclic rollout history in " + path);
        using var file = ExternalHistory.Open(path);
        using var reader = new StreamReader(end is { } limit ? new Prefix(file, limit) : file, new UTF8Encoding(false, true));
        var meta = ParseObject(reader.ReadLine());
        if (meta == null || meta.Text("type") != "session_meta" || meta.Object("payload") is not { } header)
            throw new InvalidDataException("Missing session metadata in " + path);
        bool opening = AtParent(path, header);
        if (!opening && header.ContainsKey("history_base") && header["history_base"] is { } parent)
        {
            if (parent.Trimmed("thread_id") is not { } name || parent.Number("end_byte_offset") is not { } bytes || bytes < 1)
                throw new InvalidDataException("Malformed history base in " + path);
            foreach (var row in Rows(files.Parent(path, name), bytes)) yield return row;
        }
        yield return meta;
        if (opening)
        {
            List<JsonObject> first = [];
            for (int i = 0; i < 3 && reader.ReadLine() is { } line; i++)
            {
                if (ParseObject(line) is not { } row) break;
                var kind = row.Text("type");
                var payload = row.Object("payload").Text("type");
                if (kind == "event_msg" && payload == "turn_aborted")
                {
                    first.Clear();
                    break;
                }
                first.Add(row);
                if (!(kind is "session_meta" or "response_item" || kind == "event_msg" && payload == "thread_settings_applied")) break;
            }
            foreach (var row in first) yield return row;
        }
        while (reader.ReadLine() is { } line)
        {
            cancel.ThrowIfCancellationRequested();
            if (ParseObject(line) is { } row) yield return row;
        }
    }

    private static bool AtParent(string path, JsonObject header)
    {
        var history = header.Object("history_base");
        if (!header.Flag("attached_thread") || header.Text("forked_from_id") is not { } parent ||
            history.Number("end_ordinal_exclusive") is not { } end) return false;
        if (header.Number("forked_from_ordinal_exclusive") is { } bookmark) return end <= bookmark;
        return history.Text("thread_id") == parent || ExternalHistory.Rollout(path)?.Rollout == header.Text("id");
    }

    private sealed class Prefix(Stream input, long end) : Stream
    {
        private long position;
        public override int Read(byte[] buffer, int offset, int count)
        {
            if (position == end || count == 0) return 0;
            int length = input.Read(buffer, offset, (int)Math.Min(end - position, count));
            if (length == 0) throw new InvalidDataException("Rollout ended before its recorded continuation offset.");
            position += length;
            return length;
        }

        public override bool CanRead => true;
        public override bool CanWrite => false;
        public override bool CanSeek => false;
        public override long Length => end;
        public override long Position { get => position; set => throw new NotSupportedException(); }
        public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();
        public override void SetLength(long value) => throw new NotSupportedException();
        public override void Flush() { }
        public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();
    }
}
