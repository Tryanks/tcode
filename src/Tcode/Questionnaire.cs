using System.Text.Json.Nodes;
using Fuju;

namespace Tcode;

internal sealed class Questionnaire
{
    internal sealed class Answer(string prefill)
    {
        internal readonly Signal<string> FreeText = new(prefill);
        internal readonly Signal<string[]> Choices = new([]);
        internal bool Confirmed { get; private set; }

        internal void Edit(string text, bool multiple)
        {
            Confirmed = false;
            FreeText.Value = text;
            if (!multiple && text.Length > 0) Choices.Value = [];
        }

        internal void Toggle(string label, bool multiple)
        {
            Confirmed = false;
            if (multiple)
                Choices.Value = Choices.Value.Contains(label)
                    ? Choices.Value.Where(v => v != label).ToArray() : [.. Choices.Value, label];
            else
            {
                Choices.Value = [label];
                FreeText.Value = "";
            }
        }

        internal bool HasValue => Choices.Value.Length > 0 || !string.IsNullOrWhiteSpace(FreeText.Value);

        internal bool Confirm(bool optional) => Confirmed = optional || HasValue;

        internal JsonNode Value(bool multiple)
        {
            var typed = FreeText.Value.Trim();
            if (!multiple) return JsonValue.Create(typed.Length > 0 ? typed : Choices.Value.FirstOrDefault() ?? "");
            var values = Choices.Value.Concat([typed]).Where(value => value.Length > 0).Distinct();
            return new JsonArray(values.Select(value => (JsonNode?)JsonValue.Create(value)).ToArray());
        }
    }

    private readonly Dictionary<string, Answer> answers = [];
    internal readonly Signal<int> Index = new(0);

    internal Answer For(JsonNode question)
    {
        var id = (string)question["id"]!;
        if (!answers.TryGetValue(id, out var answer))
        {
            answers.Add(id, answer = new((string?)question["prefill"] ?? ""));
            if (question["selected"] is JsonArray selected && (bool?)question["multi_select"] == true)
                answer.Choices.Value = selected.OfType<JsonValue>().Select(value => value.ToString()).Distinct().ToArray();
        }
        return answer;
    }

    internal JsonObject? Advance(JsonNode[] questions, int current)
    {
        if ((uint)current >= questions.Length || !For(questions[current]).Confirm((bool?)questions[current]["optional"] == true))
            return null;
        for (int step = 1; step <= questions.Length; step++)
        {
            int next = (current + step) % questions.Length;
            if (For(questions[next]).Confirmed) continue;
            Index.Value = next;
            return null;
        }
        var result = new JsonObject();
        foreach (var question in questions)
            result[(string)question["id"]!] = For(question).Value((bool?)question["multi_select"] == true);
        return result;
    }
}
