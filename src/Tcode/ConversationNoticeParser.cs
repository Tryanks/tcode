using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Tcode;

internal sealed record ChildNotice(ThreadAnchor Actor, string Title, string State, string Body,
    string? Request = null, JsonArray? Questions = null)
{
    private const string Header = "[orchestrate] thread ";
    private const string Approval = "is waiting for approval: ";
    private const string Question = "is asking (question_id: ";
    private const string ApprovalId = " (approval_id: ";
    private const string QuestionsMarker = "). Questions: ";
    private const string Report = "Result (reported via report_result):\n";
    private const string Fallback = "Final message (the child ended without report_result; this is a fallback, not its report):\n";

    internal static List<ChildNotice>? Parse(string text)
    {
        if (!text.StartsWith(Header, StringComparison.Ordinal)) return null;
        if (text.Contains('\r')) text = text.ReplaceLineEndings("\n");
        var result = new List<ChildNotice>();
        int start = 0;
        for (int next = text.IndexOf("\n\n" + Header, StringComparison.Ordinal); next >= 0;
            next = text.IndexOf("\n\n" + Header, next + 2, StringComparison.Ordinal))
        {
            if (!TryHeading(text.AsSpan(next + 2), out _, out _, out _)) continue;
            if (One(text[start..next]) is not { } entry) return null;
            result.Add(entry);
            start = next + 2;
        }
        if (One(text[start..]) is not { } last) return null;
        result.Add(last);
        return result;
    }

    private static bool TryHeading(ReadOnlySpan<char> text, out string actor, out string title, out int body)
    {
        actor = title = "";
        body = 0;
        int end = text.IndexOf('\n');
        var line = end < 0 ? text : text[..end];
        int open = line.IndexOf(" (\"");
        if (open <= Header.Length || line[Header.Length..open].ContainsAny(" \r\t")) return false;
        int close = line.IndexOf("\") " + Approval);
        if (close < 0) close = line.IndexOf("\") " + Question);
        if (close < 0) close = line.LastIndexOf("\") ");
        if (close < open + 3) return false;
        var suffix = line[(close + 3)..];
        int period = suffix.IndexOf('.');
        var state = period < 0 ? suffix : suffix[..period];
        if (state.IsEmpty || state.Contains(' ') && !suffix.StartsWith(Approval) && !suffix.StartsWith(Question))
            return false;
        actor = line[Header.Length..open].ToString();
        title = line[(open + 3)..close].ToString();
        body = close + 3;
        return true;
    }

    private static ChildNotice? One(string text)
    {
        if (!TryHeading(text, out var name, out var title, out var body) ||
            ThreadAnchor.Parse("tcode-thread://" + name) is not { } actor) return null;
        string remainder = text[body..];
        if (remainder.StartsWith(Approval))
        {
            int mark = remainder.IndexOf(ApprovalId, Approval.Length, StringComparison.Ordinal);
            int end = mark < 0 ? -1 : remainder.IndexOf(')', mark);
            return end < 0 ? null : new(actor, title, "approval", remainder[Approval.Length..mark],
                remainder[(mark + ApprovalId.Length)..end]);
        }
        if (remainder.StartsWith(Question))
        {
            int end = remainder.IndexOf(';', Question.Length);
            int mark = remainder.IndexOf(QuestionsMarker, StringComparison.Ordinal);
            if (end < 0 || mark < end) return null;
            var json = Encoding.UTF8.GetBytes(remainder[(mark + QuestionsMarker.Length)..]);
            try
            {
                var reader = new Utf8JsonReader(json);
                if (JsonNode.Parse(ref reader) is not JsonArray questions || questions.Any(q => q is not JsonObject)) return null;
                string summary = string.Join("\n", questions.Select(q => Name(q!, false)));
                return new(actor, title, "question", summary, remainder[Question.Length..end], questions);
            }
            catch (JsonException) { return null; }
        }
        var lines = remainder.Split('\n', 2);
        string payload = lines.Length == 2 ? lines[1] : "";
        if (payload.StartsWith(Report)) payload = payload[Report.Length..];
        else if (payload.StartsWith(Fallback)) payload = payload[Fallback.Length..];
        return new(actor, title, lines[0].Split('.', 2)[0].Trim(), payload);
    }

    private static string Name(JsonNode question, bool shortName)
    {
        string? label = question[shortName ? "header" : "question"]?.ToString();
        return !string.IsNullOrWhiteSpace(label) ? label.Trim() :
            (question[shortName ? "question" : "header"]?.ToString() ?? "").Trim();
    }

    internal IReadOnlyList<string> Settled(JsonNode answer, Locale locale)
    {
        string Label(string key) => locale.Get("chat.callback_card." + key);
        if (answer is not JsonObject) return [Label("unanswered")];
        if (answer["kind"]?.ToString() == "approval")
        {
            if (answer["decision"] is not JsonObject choice) return [Label("cancelled")];
            if (choice["feedback"] != null) return [Label("declined").Replace("%{feedback}", choice["feedback"]!.ToString())];
            var label = (answer["label"] ?? choice["option"])?.ToString();
            return [label == null ? Label("cancelled") : Label("answered").Replace("%{answer}", label)];
        }
        if (answer["answers"] is not JsonObject { Count: > 0 } answers) return [Label("unanswered")];
        var lines = new List<string> { Label("answered_plain") };
        var known = new HashSet<string>();
        string Format(JsonNode? value)
        {
            string text = value is JsonArray many ? string.Join(", ", many.Select(item => item?.ToString())) : value?.ToString() ?? "";
            return text.Length == 0 ? Label("skipped") : text;
        }
        if (Questions != null)
            foreach (var question in Questions.OfType<JsonObject>())
                if (question["id"]?.ToString() is { } id && answers.TryGetPropertyValue(id, out var value) && known.Add(id))
                    lines.Add($"{Name(question, true)} · {Format(value)}");
        foreach (var (id, answerValue) in answers)
            if (!known.Contains(id)) lines.Add($"{id} · {Format(answerValue)}");
        return lines;
    }
}

internal sealed record WatchNotice(ulong Number, List<string> Changes)
{
    internal static WatchNotice? Parse(string text)
    {
        const string update = "Update on pull request #";
        const string stopped = "Tcode stopped watching pull request #";
        const string closed = "Pull request #";
        string? prefix = text.StartsWith(update) ? update : text.StartsWith(stopped) ? stopped : text.StartsWith(closed) ? closed : null;
        if (prefix == null) return null;
        int space = text.IndexOf(' ', prefix.Length);
        if (space < 0 || !ulong.TryParse(text.AsSpan(prefix.Length, space - prefix.Length), out var number)) return null;
        if (prefix == stopped) return new(number, ["unreadable"]);
        if (prefix == closed)
        {
            if (text.EndsWith("was merged, so Tcode stopped watching it.")) return new(number, ["merged"]);
            if (text.EndsWith("was closed, so Tcode stopped watching it. Call watch_pull_request if it reopens."))
                return new(number, ["closed"]);
            return null;
        }
        var lines = text.ReplaceLineEndings("\n").Split('\n');
        if (!lines[0].EndsWith("which Tcode is watching for you:")) return null;
        var kinds = new List<string>();
        foreach (var line in lines)
        {
            if (line.StartsWith("- Checks failed")) kinds.Add("checks_failed");
            else if (line.StartsWith("- All ")) kinds.Add("checks_passed");
            else if (line.StartsWith("- The branch now conflicts")) kinds.Add("merge_conflict");
            else if (line.StartsWith("- ") && line.Contains(" new comment")) kinds.Add("new_comments");
        }
        if (lines[^1].StartsWith("Tcode stopped watching after ")) kinds.Add("stopped");
        return new(number, kinds);
    }
}
