using System.Globalization;
using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.ControlText;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed partial class ControlTools
{
    private sealed class StoredThread(SessionState session)
    {
        private SessionTimeline? timeline;
        public string Id { get; } = session.Id;
        public string Name { get; } = Title(session);
        public string Cwd { get; } = Text(session.Meta["cwd"]) ?? "";
        public JsonObject[] Records { get; } = session.Records.ToArray();
        public int LastRow => Math.Max(0, Records.Length - 1);
        public SessionTimeline Timeline => timeline ??= SessionTimeline.Fold(Records);
        public string Anchor(long row) => $"{Id}#{row}";
    }

    private readonly record struct Anchor(string Id, long Position, int Offset = 0)
    {
        public static Anchor Parse(string label, bool continuation = false)
        {
            int split = label.LastIndexOf('#');
            int end = continuation ? label.LastIndexOf('@') : label.Length;
            if (split < 1 || end <= split + 1 ||
                !long.TryParse(label.AsSpan(split + 1, end - split - 1), NumberStyles.None, CultureInfo.InvariantCulture,
                    out long position))
                throw Invalid("Expected <thread_id>#<position>.");
            int offset = 0;
            if (continuation && !int.TryParse(label.AsSpan(end + 1), NumberStyles.None, CultureInfo.InvariantCulture, out offset))
                throw Invalid("Expected a continuation cursor in the form <thread_id>#<position>@<offset>.");
            return new(label[..split], position, offset);
        }
    }

    private async Task<JsonObject> Stored(Origin origin, string id, Func<StoredThread, JsonObject> read,
        CancellationToken cancel)
    {
        var session = Target(origin, id);
        var snapshot = new StoredThread(session);
        var answer = await Task.Run(() => read(snapshot), cancel);
        cancel.ThrowIfCancellationRequested();
        if (Target(origin, id) != session) throw Refused("This thread changed during the read.");
        return answer;
    }

    private async Task<JsonObject> Read(Origin origin, JsonObject args, CancellationToken cancel)
    {
        int selections = (args["anchors"] is null ? 0 : 1) + (args["cursor"] is null ? 0 : 1) +
            (args["from"] is null && args["to"] is null ? 0 : 1);
        if (selections != 1) throw Invalid("Choose anchors, a range starting at from, or a continuation cursor.");
        var anchors = new List<Anchor>();
        long? end = null;
        if (args["anchors"] is JsonArray items)
        {
            foreach (var label in Strings(items)) anchors.Add(Anchor.Parse(label));
            if (anchors.Count == 0) throw Invalid("Provide at least one anchor.");
        }
        else if (Text(args["cursor"]) is string cursor) anchors.Add(Anchor.Parse(cursor, true));
        else
        {
            var first = Anchor.Parse(args.Required("from"));
            var last = Text(args["to"]) is string to ? Anchor.Parse(to) : new Anchor(first.Id, long.MaxValue);
            if (first.Id != last.Id || first.Position > last.Position)
                throw Invalid("A range must progress within one thread.");
            anchors.Add(first);
            end = last.Position;
        }
        var threads = anchors.Select(a => a.Id).Distinct().Select(id => Target(origin, id)).ToArray();
        var logs = threads.Select(s => new StoredThread(s)).ToDictionary(t => t.Id);
        int cap = (int)Math.Clamp(Number(args["max_bytes"], Budget), 1024, 2 * Budget);
        var result = await Task.Run(() =>
        {
            var selected = new List<(StoredThread Thread, SessionEntry Entry, int Offset)>();
            var notes = new List<string>();
            foreach (var group in anchors.GroupBy(a => a.Id))
            {
                cancel.ThrowIfCancellationRequested();
                var log = logs[group.Key];
                if (end.HasValue)
                {
                    var start = group.First().Position;
                    selected.AddRange(log.Timeline.Entries.Where(entry => entry.Row >= start && entry.Row <= end)
                        .Select(entry => (log, entry, 0)));
                    if (selected.Count == 0) notes.Add("No entries were stored in the requested range.");
                }
                else
                {
                    var rows = log.Timeline.Entries.ToLookup(e => (long)e.Row);
                    foreach (var a in group)
                    {
                        if (!rows.Contains(a.Position))
                        {
                            if (notes.Count < 20) notes.Add($"No entry at {log.Anchor(a.Position)}.");
                            continue;
                        }
                        selected.AddRange(rows[a.Position].Select(entry => (log, entry, a.Offset)));
                    }
                }
            }
            var entries = new JsonArray();
            var asOf = new JsonArray();
            var answer = new JsonObject { ["as_of"] = asOf, ["entries"] = entries };
            int remaining = cap - 192;
            foreach (var log in logs.Values)
            {
                var stamp = new JsonObject { ["thread_id"] = log.Id, ["position"] = log.LastRow };
                var size = Bytes(stamp) + 1;
                if (size > remaining / 2) { notes.Add("Some thread positions were omitted."); break; }
                remaining -= size;
                asOf.Add(stamp);
            }
            int redacted = 0;
            foreach (var (log, entry, offset) in selected)
            {
                cancel.ThrowIfCancellationRequested();
                var anchor = log.Anchor(entry.Row);
                if (remaining < 450 && entries.Count > 0)
                {
                    notes.Add($"Read from {anchor} to continue.");
                    break;
                }
                var clean = Redact(EntryText(entry), ref redacted);
                var bytes = Encoding.UTF8.GetBytes(clean);
                int allowance = Math.Max(32, remaining - 200);
                JsonObject item;
                int used;
                while (true)
                {
                    item = ReadEntry(anchor, entry, bytes, offset, allowance);
                    used = Bytes(item) + 1;
                    if (used <= remaining || allowance <= 32) break;
                    allowance = Math.Max(32, allowance - Math.Max(1, Math.Min(allowance / 2, used - remaining)));
                }
                if (used > remaining && entries.Count > 0)
                {
                    notes.Add($"Read from {anchor} to continue.");
                    break;
                }
                entries.Add(item);
                remaining -= used;
            }
            answer["redacted"] = redacted;
            if (notes.Count > 0) answer["omitted"] = Prefix(string.Join(' ', notes), Math.Max(96, remaining));
            return answer;
        }, cancel);
        foreach (var session in threads)
            if (Target(origin, session.Id) != session) throw Refused("A thread changed during the read.");
        return result;
    }

    private static JsonObject ReadEntry(string anchor, SessionEntry entry, byte[] bytes, int offset, int allowance)
    {
        offset = Boundary(bytes, offset);
        int available = bytes.Length - offset;
        bool truncated = available > allowance;
        int head = !truncated ? bytes.Length : Boundary(bytes, offset + (offset == 0 ? allowance * 2 / 3 : allowance));
        int tail = bytes.Length;
        if (truncated && offset == 0) tail = Math.Max(head, Boundary(bytes, bytes.Length - (allowance - head)));
        string shown = Encoding.UTF8.GetString(bytes, offset, head - offset);
        if (tail < bytes.Length)
            shown += $"\n[… {tail - head} bytes omitted. Continue with cursor {anchor}@{head} …]\n" +
                Encoding.UTF8.GetString(bytes.AsSpan(tail));
        var result = new JsonObject
        {
            ["anchor"] = anchor, ["kind"] = EntryKind(entry), ["turn"] = entry.Turn, ["text"] = Fence(anchor, shown)
        };
        Optional(result, "ts", entry.StartedAt);
        if (truncated || offset > 0)
        {
            var info = new JsonObject
            {
                ["total_bytes"] = bytes.Length, ["offset"] = offset,
                ["shown_head_bytes"] = head - offset, ["shown_tail_bytes"] = bytes.Length - tail
            };
            if (truncated) info["cursor"] = $"{anchor}@{head}";
            result["truncated"] = info;
        }
        return result;
    }

    private Task<JsonObject> SearchInItem(Origin origin, JsonObject args, CancellationToken cancel)
    {
        string label = args.Required("anchor");
        var anchor = Anchor.Parse(label);
        var query = args.Required("query").Trim();
        var requested = Number(args["context_lines"], 2);
        int context = (int)Math.Min(requested, 10);
        return Stored(origin, anchor.Id, log =>
        {
            var output = log.Timeline.Entries.FirstOrDefault(e => e.Row == anchor.Position &&
                e.Kind is "command_execution" or "tool_call")?.Content["output"];
            if (Text(output) is not string body) throw Invalid($"No command or tool output at {label}.");
            int redacted = 0;
            var lines = Redact(body, ref redacted).ReplaceLineEndings("\n").Split('\n');
            int count = lines.Length - (lines[^1].Length == 0 ? 1 : 0);
            var hits = new JsonArray();
            var notes = new List<string>();
            if (requested > context) notes.Add($"At most {context} context lines can be shown.");
            int remaining = Budget - 256;
            for (int i = 0; i < count; i++)
            {
                cancel.ThrowIfCancellationRequested();
                if (!lines[i].Contains(query, StringComparison.OrdinalIgnoreCase)) continue;
                int first = Math.Max(0, i - context), last = Math.Min(count - 1, i + context);
                var excerpt = string.Join('\n', lines[first..(last + 1)].Select(line => Prefix(line, 1024)));
                var hit = new JsonObject
                {
                    ["line_no"] = i + 1, ["excerpt"] = Fence($"{label} lines {first + 1}-{last + 1}", excerpt)
                };
                remaining -= Bytes(hit) + 1;
                if (remaining < 0 && hits.Count > 0)
                {
                    notes.Add($"More matches from line {i + 1} were omitted.");
                    break;
                }
                hits.Add(hit);
            }
            var result = new JsonObject
            {
                ["anchor"] = label, ["as_of_position"] = log.LastRow, ["total_lines"] = count,
                ["hits"] = hits, ["redacted"] = redacted
            };
            if (notes.Count > 0) result["omitted"] = string.Join(' ', notes);
            return result;
        }, cancel);
    }

    private Task<JsonObject> FileHistory(Origin origin, JsonObject args, CancellationToken cancel)
    {
        var target = Target(origin, args.Required("thread_id"));
        var root = target.ProjectId is string id ? Text(host.Projects.GetValueOrDefault(id)?["root"]) : null;
        string path = args.Required("path"), wanted = path.TrimEnd('/').Replace('\\', '/');
        return Stored(origin, target.Id, log =>
        {
            int redacted = 0, bytes = 0, trimmed = 0;
            var edits = new List<JsonObject>();
            foreach (var entry in log.Timeline.Entries.Where(e => e.Kind == "file_change"))
            {
                cancel.ThrowIfCancellationRequested();
                foreach (var change in Objects(entry.Content["changes"]))
                {
                    var file = Text(change["path"])?.Replace('\\', '/').TrimEnd('/');
                    if (string.IsNullOrEmpty(file) || file != wanted &&
                        !file.EndsWith("/" + wanted, StringComparison.Ordinal) &&
                        !wanted.EndsWith("/" + file, StringComparison.Ordinal)) continue;
                    var label = log.Anchor(entry.Row);
                    var edit = new JsonObject
                    {
                        ["anchor"] = label, ["turn"] = entry.Turn, ["path"] = file,
                        ["kind"] = change["kind"]?.DeepClone(), ["status"] = entry.Content["status"]?.DeepClone()
                    };
                    Optional(edit, "ts", entry.StartedAt);
                    if (Text(change["diff"]) is string diff)
                        edit["diff_head"] = Fence(label, Prefix(Redact(diff, ref redacted), 2048));
                    bytes += Bytes(edit) + 1;
                    edits.Add(edit);
                }
            }
            foreach (var edit in edits)
            {
                if (bytes <= Budget - 512) break;
                if (edit["diff_head"] is not { } diff) continue;
                bytes -= Bytes(diff);
                edit.Remove("diff_head");
                trimmed++;
            }
            int dropped = 0;
            while (bytes > Budget - 512 && dropped < edits.Count) bytes -= Bytes(edits[dropped++]) + 1;
            var result = new JsonObject
            {
                ["thread_id"] = log.Id, ["path"] = path, ["cwd"] = log.Cwd, ["as_of_position"] = log.LastRow,
                ["edits"] = List(edits.Skip(dropped)), ["redacted"] = redacted
            };
            Optional(result, "project_root", root);
            if (trimmed + dropped > 0)
                result["omitted"] = $"{trimmed} older diff previews and {dropped} older edits omitted. Read the anchors for details.";
            return result;
        }, cancel);
    }
}
