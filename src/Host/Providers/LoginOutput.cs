using System.Text;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;

namespace Tcode.Host.Providers;

internal sealed partial class LoginOutput(string provider)
{
    [GeneratedRegex(@"\x1B(?:\[[0-?]*[ -/]*[@-~]|\][^\a\x1b]*(?:\a|\x1b\\)|[@-_])", RegexOptions.CultureInvariant)]
    private static partial Regex TerminalStyle();

    private readonly string? prompt = provider switch
    {
        "claude_code" => "Paste code",
        "antigravity" => "paste the authorization code",
        _ => null
    };
    private readonly StringBuilder text = new();
    private string? url;
    private bool device;
    private int through;

    internal JsonObject? Feed(string chunk)
    {
        text.Append(chunk);
        if (text.Length > 65536)
        {
            int trim = text.Length - 32768;
            text.Remove(0, trim);
            through = Math.Max(through - trim, 0);
        }
        var value = TerminalStyle().Replace(text.ToString(), "");
        int end = value.LastIndexOf('\n');
        if (end > 0)
        {
            foreach (var line in value[..end].Split('\n'))
            {
                if (url is null && line.IndexOf("https://", StringComparison.Ordinal) is var start && start >= 0)
                {
                    string source = line[start..].Split((char[]?)null, 2)[0];
                    if (Uri.TryCreate(source, UriKind.Absolute, out var uri) && uri.Scheme == "https") url = source;
                }
                if (url is not null && !device && DeviceCode(line.Trim()))
                {
                    device = true;
                    return Wire.Tag("awaiting_device", new JsonObject { ["url"] = url, ["code"] = line.Trim() });
                }
            }
        }
        if (prompt is null) return null;
        int index = value.LastIndexOf(prompt, StringComparison.OrdinalIgnoreCase);
        if (index < through) return null;
        through = index + prompt.Length;
        return Wire.Tag("awaiting_code", new JsonObject { ["url"] = url });
    }

    private static bool DeviceCode(string line)
    {
        var parts = line.Split('-');
        return parts.Length >= 2 && parts.All(group => group.Length is >= 3 and <= 8 &&
            group.All(c => char.IsAsciiLetterUpper(c) || char.IsAsciiDigit(c)));
    }

    internal string Failure(string errors, int code)
    {
        foreach (var source in new[] { errors, text.ToString() })
            foreach (var row in TerminalStyle().Replace(source, "").Split('\n').Reverse())
            {
                string line = row.Trim();
                if (prompt is not null && line.Contains(prompt, StringComparison.OrdinalIgnoreCase))
                    line = line.Split('>', 2) is [_, var tail] ? tail.Trim() : "";
                if (line.Length > 0 && !line.Contains("https://", StringComparison.Ordinal) && !DeviceCode(line)) return line;
            }
        return $"The login command exited with status {code}.";
    }
}
