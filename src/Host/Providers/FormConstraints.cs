using System.Globalization;
using System.Net.Mail;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed class FormConstraints
{
    private readonly JsonObject schema;
    private readonly Regex? pattern;

    internal FormConstraints(JsonObject schema)
    {
        this.schema = schema;
        if (schema.Text("pattern") is not { } expression) return;
        try
        {
            pattern = new Regex(expression, RegexOptions.CultureInvariant | RegexOptions.NonBacktracking, TimeSpan.FromMilliseconds(100));
        }
        catch (Exception e) when (e is ArgumentException or NotSupportedException)
        {
            throw new NotSupportedException("The form specifies an unsupported text pattern.", e);
        }
    }

    internal bool Allows(JsonNode value)
    {
        switch (value.GetValueKind())
        {
            case JsonValueKind.Number:
                var number = double.Parse(value.ToString(), CultureInfo.InvariantCulture);
                return !(number < Limit("minimum") || number > Limit("maximum"));
            case JsonValueKind.Array:
                var count = value.AsArray().Count;
                return !(count < schema.Number("minItems") || count > schema.Number("maxItems"));
            case JsonValueKind.String:
                var text = value.ToString();
                int length = text.EnumerateRunes().Count();
                if (length < schema.Number("minLength") || length > schema.Number("maxLength")) return false;
                try { if (pattern?.IsMatch(text) == false) return false; }
                catch (RegexMatchTimeoutException) { return false; }
                return schema.Text("format") switch
                {
                    "email" => MailAddress.TryCreate(text, out var address) && address.Address == text,
                    "uri" => Uri.IsWellFormedUriString(text, UriKind.Absolute),
                    "date" => DateOnly.TryParseExact(text, "yyyy-MM-dd", CultureInfo.InvariantCulture, DateTimeStyles.None, out _),
                    "date-time" => text.Contains('T') && DateTimeOffset.TryParse(text, CultureInfo.InvariantCulture,
                        DateTimeStyles.None, out _),
                    _ => true
                };
            default:
                return true;
        }
    }

    private double? Limit(string key) => double.TryParse(schema[key]?.ToString(), NumberStyles.Float,
        CultureInfo.InvariantCulture, out var n) ? n : null;
}
