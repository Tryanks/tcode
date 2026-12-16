using System.Text.Json.Nodes;
using Fuju;

namespace Tcode;

internal sealed class MessageDraft(string? initial = null)
{
    internal Signal<string> Text { get; } = new(initial ?? "");
    internal Signal<bool> Busy { get; } = new(false);
    internal readonly Signal<bool> Interrupting = new(false);
    internal readonly PendingStops Stops = new();
    internal Signal<bool> QueueBusy { get; } = new(false);
    internal PendingQueueEdit? QueueEdit { get; set; }
    internal Signal<int> Changes { get; } = new(0);
    internal List<MessageFile> Files { get; } = [];
    internal readonly Signal<bool> SelectingFiles = new(false);
    internal readonly List<AttachmentTransfer> Transfers = [];
    internal readonly List<string> PendingDiscards = [];
    internal long SmallWritesUntil { get; set; }
    internal readonly SemaphoreSlim AttachmentWorker = new(1, 1);
    internal bool FilesUnsettled
    {
        get { _ = Changes.Value; return SelectingFiles.Value || Transfers.Count != 0; }
    }
    internal bool HasText => FinishSpeech != null || !string.IsNullOrWhiteSpace(Text.Value);

    internal bool CanSubmit(JsonNode? status) =>
        !Busy.Value && !FilesUnsettled && (bool?)status?["conversation_read_only"] != true &&
        (HasText || Files.Count > 0 || status?["terminal_contexts"] is JsonArray { Count: > 0 } ||
         status?["review_comment_drafts"] is JsonArray { Count: > 0 });

    internal int TextVersion { get; private set; }
    internal bool Hosted => hosted != null;
    internal bool PublishPending { get; set; }
    internal bool AwaitingStatus { get; set; }
    internal TextEditorNode? Editor { get; set; }

    private readonly Signal<Action<bool>?> speech = new(null);
    internal Action<bool>? FinishSpeech { get => speech.Value; set => speech.Value = value; }
    private string? hosted = initial;
    private bool localEdit;

    internal void Edit(string text)
    {
        TextVersion++;
        AwaitingStatus = false;
        PublishPending = false;
        localEdit = localEdit || text != (hosted ?? "");
        Text.Value = text;
    }

    internal void Synchronize(string? text, bool composing)
    {
        if (text == null)
        {
            hosted = null;
            return;
        }
        if (text == Text.Value)
        {
            hosted = text;
            localEdit = PublishPending;
            return;
        }
        if (text == hosted || composing || FinishSpeech != null || Busy.Value || localEdit) return;
        hosted = text;
        TextVersion++;
        Text.Value = text;
    }

    internal string Append(string text)
    {
        string typed = Text.Value;
        if (string.IsNullOrWhiteSpace(text)) return typed;
        return string.IsNullOrWhiteSpace(typed) ? text : typed + "\n\n" + text;
    }

    internal void Complete(int version, IEnumerable<MessageFile> sent)
    {
        if (TextVersion == version)
        {
            Edit("");
            localEdit = false;
        }
        foreach (var file in sent) Files.Remove(file);
        Changes.Value++;
    }

    internal static JsonObject Payload(string session, string text, IReadOnlyList<MessageFile> files)
    {
        var paths = string.Join("\n", files.Where(file => !file.Whole).Select(file => file.Path));
        return new()
        {
            ["session_id"] = session,
            ["text"] = Join(text, paths),
            ["attachment_paths"] = new JsonArray(files.Where(file => file.Whole)
                .Select(file => (JsonNode?)JsonValue.Create(file.Path)).ToArray())
        };
    }

    internal static string Join(string text, string paths) =>
        paths.Length == 0 ? text : text.Length == 0 ? paths : text + "\n\n" + paths;
}


internal sealed class PendingQueueEdit(ulong id, string text)
{
    internal bool Accepted { get; set; }
    internal bool Finished { get; private set; }

    internal string? Observe(IEnumerable<JsonNode> messages)
    {
        if (Finished) return null;
        foreach (var item in messages)
        {
            if (!ulong.TryParse(item["id"]?.ToString(), out var current) || current != id) continue;
            if ((bool?)item["editable"] != true) Finished = true;
            return null;
        }
        if (!Accepted) return null;
        Finished = true;
        return text;
    }
}
