using Fuju;

namespace Tcode;

internal sealed class ConversationPresentation
{
    internal readonly record struct Answer(string Text, bool Streaming, bool ActionsInFooter);
    internal readonly record struct Row(ConversationEntry Entry, Signal<Answer>? Response);
    private Dictionary<string, Row> answers = [];
    private (string, string) thread;

    internal IReadOnlyList<Row> Update(string host, string session, IReadOnlyList<ConversationEntry> entries, bool running)
    {
        if (thread != (host, session))
        {
            answers.Clear();
            thread = (host, session);
        }
        var rows = new Row[entries.Count];
        var next = new Dictionary<string, Row>(answers.Count);
        for (int index = 0; index < entries.Count; index++)
        {
            var entry = entries[index];
            if (entry.Kind is not ("assistant_message" or "plan"))
            {
                rows[index] = new(entry, null);
                continue;
            }
            var response = new Answer(entry.Text, running && entry.Streaming, entry.ActionsInFooter);
            if (!answers.TryGetValue(entry.Key, out var row) || row.Entry.Kind != entry.Kind)
                row = new(entry, new(response));
            else row.Response!.Value = response;
            rows[index] = row;
            next.Add(entry.Key, row);
        }
        answers = next;
        return rows;
    }
}
