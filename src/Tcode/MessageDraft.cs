using System.Text.Json.Nodes;
using Fuju;

namespace Tcode;

internal sealed class MessageDraft(string? initial = null)
{
    internal Signal<string> Text { get; } = new(initial ?? "");
    internal Signal<bool> Busy { get; } = new(false);
    internal Signal<int> Changes { get; } = new(0);
    internal List<MessageFile> Files { get; } = [];
    internal int TextVersion { get; private set; }
    internal TextEditorNode? Editor { get; set; }

    private readonly Signal<Action<bool>?> speech = new(null);
    internal Action<bool>? FinishSpeech { get => speech.Value; set => speech.Value = value; }
    private string? hosted = initial;
    private bool localEdit;

    internal void Edit(string text)
    {
        TextVersion++;
        localEdit = text != (hosted ?? "");
        Text.Value = text;
    }

    internal void Synchronize(string? text, bool composing)
    {
        if (text == null)
        {
            hosted = null;
            localEdit = false;
            return;
        }
        if (text == hosted) return;
        if (text == Text.Value)
        {
            hosted = text;
            localEdit = false;
            return;
        }
        if (composing || FinishSpeech != null || Busy.Value || localEdit) return;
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
        if (TextVersion == version) Edit("");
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
