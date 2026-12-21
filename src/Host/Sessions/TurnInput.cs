using System.Text;
using System.Text.Json.Nodes;
using System.Text.Unicode;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private static JsonObject? Author(HostPeer peer) => peer.DeviceId == null ? null
        : new JsonObject { ["device_id"] = peer.DeviceId, ["name"] = peer.Name ?? peer.DeviceId };

    internal static string AttachmentMime(string path, ReadOnlySpan<byte> bytes)
        => Path.GetExtension(path).ToLowerInvariant() switch
        {
            ".png" => "image/png",
            ".jpg" or ".jpeg" => "image/jpeg",
            ".webp" => "image/webp",
            ".gif" => "image/gif",
            ".svg" => "image/svg+xml",
            ".bmp" => "image/bmp",
            ".tif" or ".tiff" => "image/tiff",
            ".pdf" => "application/pdf",
            ".mp3" => "audio/mpeg",
            ".wav" => "audio/wav",
            ".m4a" => "audio/mp4",
            ".aac" => "audio/aac",
            ".ogg" or ".oga" => "audio/ogg",
            ".flac" => "audio/flac",
            _ when bytes.StartsWith("%PDF-"u8) => "application/pdf",
            _ when !bytes.Contains((byte)0) && Utf8.IsValid(bytes) => "text/plain",
            _ => "application/octet-stream"
        };

    public static JsonObject EncodeAttachment(string path, byte[] bytes) => new()
    {
        ["media_type"] = AttachmentMime(path, bytes),
        ["data_base64"] = Convert.ToBase64String(bytes),
        ["source_path"] = path
    };

    private Task<JsonArray> ReadAttachments(HostPeer peer, JsonNode? paths, CancellationToken cancel)
    {
        if (paths is not JsonArray { Count: > 0 } supplied) return Task.FromResult(new JsonArray());
        var scope = new WorkspaceAccess(host, peer);
        var files = supplied.Select(p => p?.GetValue<string>() ??
            throw new ProtocolException("decode_error", "Each attachment must name a file.")).ToArray();
        return Task.Run(async () =>
        {
            var result = new JsonArray();
            foreach (string path in files)
            {
                try
                {
                    var allowed = scope.Read(path);
                    var bytes = await File.ReadAllBytesAsync(allowed, cancel);
                    result.Add(EncodeAttachment(path, bytes));
                }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException)
                {
                    throw new ProtocolException("file_unreadable", $"{path}: {e.Message}");
                }
            }
            return result;
        }, cancel);
    }

    private static JsonArray AttachmentPaths(JsonObject item)
        => Strings(Rows(item["attachments"]).Select(a => (string?)a["source_path"]).OfType<string>());

    internal static string Compose(string text, IEnumerable<JsonObject> terminal, IEnumerable<JsonObject> review)
    {
        var result = new StringBuilder(text.Trim());
        var selections = new List<string>();
        foreach (var selection in terminal)
        {
            string excerpt = ((string?)selection["text"] ?? "").Replace("\r\n", "\n").Trim('\n');
            string label = ((string?)selection["terminal_label"] ?? "").Trim();
            if (excerpt.Length == 0 || label.Length == 0) continue;
            long start = RequiredInt(selection, "line_start");
            long end = RequiredInt(selection, "line_end");
            string range = start == end ? $"line {start}" : $"lines {start}-{end}";
            selections.Add($"- {label} {range}:\n" +
                string.Join('\n', excerpt.Split('\n').Select((line, i) => $"  {start + i} | {line}")));
        }
        if (selections.Count > 0)
        {
            if (result.Length > 0) result.Append("\n\n");
            result.Append("<terminal_context>\n").AppendJoin("\n\n", selections).Append("\n</terminal_context>");
        }
        foreach (var note in review)
        {
            string Escape(string key) => (note[key]?.ToString() ?? "").Replace("&", "&amp;")
                .Replace("\"", "&quot;").Replace("<", "&lt;").Replace(">", "&gt;");
            string mark = (string?)note["side"] == "old" ? "-" : "+";
            string range = mark + note["line_start"];
            if (Int(note["line_start"]) != Int(note["line_end"])) range += " to " + mark + note["line_end"];
            var code = (string?)note["code_excerpt"] ?? "";
            int maximum = 2, streak = 0;
            foreach (char ch in code)
            {
                streak = ch == '\u0060' ? streak + 1 : 0;
                maximum = Math.Max(maximum, streak);
            }
            string fence = new('\u0060', maximum + 1);
            if (result.Length > 0) result.Append("\n\n");
            result.Append($"<review_comment sectionId=\"{Escape("section_id")}\" sectionTitle=\"{Escape("section_title")}\" ")
                .Append($"filePath=\"{Escape("file")}\" startIndex=\"{Escape("start_index")}\" endIndex=\"{Escape("end_index")}\" rangeLabel=\"{range}\">\n")
                .Append(note.Required("text").Trim()).Append('\n').Append(fence).Append("diff\n")
                .Append(code.TrimEnd()).Append('\n').Append(fence).Append("\n</review_comment>");
        }
        return result.ToString();
    }

    private static string NativeSkill(Resident r, string text)
    {
        if (!text.StartsWith('$')) return text;
        int end = 1;
        while (end < text.Length && !char.IsWhiteSpace(text[end])) end++;
        if (end == 1) return text;
        string name = text[1..end];
        bool Lists(string kind) => Rows(r.Extras["provider_commands"]).Any(c => (string?)c["kind"] == kind && (string?)c["name"] == name);
        return Lists("command") && Lists("skill") ? "/" + text[1..] : text;
    }

    private static long At(long seconds, bool relative)
    {
        long offset = relative ? Wire.Now : 0;
        if (seconds < 0 || seconds > (long.MaxValue - offset) / 1000)
            throw new ProtocolException("decode_error", "The scheduled time is outside the supported range.");
        return offset + seconds * 1000;
    }

    private static long ScheduledAt(JsonNode? due)
    {
        if (due is JsonObject obj)
        {
            if (Int(obj["after_secs"]) is { } delay) return At(delay, true);
            if (Int(obj["at_unix_secs"]) is { } time) return At(time, false);
        }
        throw new ProtocolException("decode_error", "Specify after_secs or at_unix_secs.");
    }

    private bool Allowed(Resident r, string? space) => space == null || host.Remote?.AllowsTurn(r.State, space) == true;

    private void ValidateTarget(Resident r, bool confirm)
    {
        if (InTransit(r)) throw Moving();
        if (!confirm && r.Meta["pending_relay"] != null)
            throw new ProtocolException("relay_confirmation_required", "Confirm the provider change before sending.");
        if (r.Mirror) throw new ProtocolException("read_only_session", "Native subagent conversations are read-only.");
        if (Archived(r)) throw new ProtocolException("archived_session", "Unarchive this thread first.");
    }

    private void ValidateSelection(Resident r)
    {
        if (r.Provider == "acp")
        {
            if (!AvailableAgent((string?)r.Meta["acp_agent_id"], r.Draft))
                throw new ProtocolException("unknown_acp_agent", "This ACP agent is not available for the selected thread.");
        }
        else if (!Enabled(r.Provider, (string?)r.Meta["profile_id"]))
            throw new ProtocolException("unknown_profile", "The selected provider profile is unavailable.");
    }

    private async Task<JsonObject> SendInput(HostCall call)
    {
        var r = Writable(call);
        bool confirm = call.Type == "confirm_relay_and_send";
        long? due = call.Type == "schedule_turn" ? ScheduledAt(call.Args["due"]) : null;
        await r.Admission.WaitAsync(call.Cancel);
        try
        {
            ValidateTarget(r, confirm);
            var pending = r.Meta["pending_relay"];
            var terminal = Rows(r.Status["terminal_contexts"]).ToArray();
            var comments = Rows(r.Extras["review_comments"]).ToArray();
            string text = Compose((string?)call.Args["text"] ?? "", terminal, comments);
            var attachments = await ReadAttachments(call.Peer, call.Args["attachment_paths"], call.Cancel);
            void ValidateAdmission()
            {
                if (Writable(call) != r) throw new ProtocolException("unknown_session", "This thread was replaced.");
                ValidateTarget(r, confirm && pending == r.Meta["pending_relay"]);
                ValidateSelection(r);
                if (!Allowed(r, call.Peer.SpaceId))
                    throw new ProtocolException("out_of_scope", "This provider is not allowed in the shared space.");
            }
            ValidateAdmission();
            if (due == null && WorktreeDraft(r))
            {
                await PrepareWorkspace(r, (string?)r.Extras["workspace"]?["base"], call.Cancel);
                ValidateAdmission();
            }
            var q = NewMessage(r, text, "human", attachments, call.Peer.SpaceId, due, call.Key, Author(call.Peer));
            if (confirm && pending != null) await ConfirmRelay(r, q);
            await Submit(r, q, call.Type == "steer");
            if (r.Status["terminal_contexts"] is JsonArray contexts)
                foreach (var captured in terminal) contexts.Remove(captured);
            if (r.Extras["review_comments"] is JsonArray reviews)
            {
                foreach (var captured in comments) reviews.Remove(captured);
                r.Status["review_comment_drafts"] = reviews.DeepClone();
            }
            Signal(r);
            return Wire.Unit();
        }
        finally { r.Admission.Release(); }
    }
}
