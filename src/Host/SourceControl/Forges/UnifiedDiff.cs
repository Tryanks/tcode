using System.Text;

namespace Tcode.Host.Forges;

internal static class UnifiedDiff
{
    private static string Decode(string raw)
    {
        if (!(raw.StartsWith('"') && raw.EndsWith('"')) || raw.Length < 2) return raw;
        byte[] encoded = Encoding.UTF8.GetBytes(raw[1..^1]);
        int size = 0;
        for (int i = 0; i < encoded.Length; ++i)
        {
            if (encoded[i] != '\\' || i + 1 == encoded.Length)
            {
                encoded[size++] = encoded[i];
                continue;
            }
            var escape = (char)encoded[++i];
            if (escape is >= '0' and <= '3' && i + 2 < encoded.Length &&
                encoded[i + 1] is >= 48 and <= 55 && encoded[i + 2] is >= 48 and <= 55)
            {
                encoded[size++] = (byte)(((escape - '0') << 6) | ((encoded[i + 1] - '0') << 3) | (encoded[i + 2] - '0'));
                i += 2;
            }
            else encoded[size++] = (byte)(escape switch
            {
                'a' => '\a', 'b' => '\b', 'f' => '\f', 'n' => '\n', 'r' => '\r', 't' => '\t', 'v' => '\v', _ => escape
            });
        }
        return Encoding.UTF8.GetString(encoded, 0, size);
    }

    private static string Path(string name)
    {
        name = Decode(name.TrimEnd('\t'));
        return name.Length > 2 && name[1] == '/' && name[0] is 'a' or 'b' ? name[2..] : name;
    }

    private static string? Destination(string line)
    {
        int separator = line.LastIndexOf(" \"b/", StringComparison.Ordinal);
        if (separator < 0)
        {
            var halfway = (line.Length - 1) / 2;
            separator = line.AsSpan(halfway).StartsWith(" b/") ? halfway : line.LastIndexOf(" b/", StringComparison.Ordinal);
        }
        return separator < 0 ? null : Path(line[(separator + 1)..]);
    }

    internal static IEnumerable<ReviewFile> Read(string diff)
    {
        string? path = null, prior = null, version = null;
        string kind = "modify";
        bool binary = false, inside = false;
        long additions = 0, deletions = 0;
        var hunk = new StringBuilder();
        ReviewFile Save()
        {
            var patch = !binary && hunk.Length == 0 ? Wire.Tag("hunks", "") : ReviewFile.DecodePatch(hunk.ToString(), binary);
            return new(path ?? throw new ForgeFailure("failed", "Could not read a file path in the pull request diff."),
                prior, kind, binary ? null : additions, binary ? null : deletions, patch, null, version);
        }
        using var input = new StringReader(diff);
        while (input.ReadLine() is { } line)
        {
            if (line.StartsWith("diff --git ", StringComparison.Ordinal))
            {
                if (inside) yield return Save();
                inside = true;
                path = Destination(line[11..]);
                prior = version = null;
                additions = deletions = 0;
                kind = "modify";
                binary = false;
                hunk.Clear();
            }
            else if (hunk.Length != 0 || line.StartsWith("@@ ", StringComparison.Ordinal))
            {
                if (line.StartsWith('+')) additions++;
                if (line.StartsWith('-')) deletions++;
                hunk.Append(line).Append('\n');
            }
            else if (line.StartsWith("rename from ", StringComparison.Ordinal)) { prior = Decode(line[12..]); kind = "rename"; }
            else if (line.StartsWith("rename to ", StringComparison.Ordinal)) path = Decode(line[10..]);
            else if (line.StartsWith("copy from ", StringComparison.Ordinal)) prior = Decode(line[10..]);
            else if (line.StartsWith("copy to ", StringComparison.Ordinal)) { path = Decode(line[8..]); kind = "create"; }
            else if (line.StartsWith("deleted file mode ", StringComparison.Ordinal) || line == "+++ /dev/null") kind = "delete";
            else if (line.StartsWith("new file mode ", StringComparison.Ordinal) || line == "--- /dev/null") kind = "create";
            else if (line.StartsWith("--- ", StringComparison.Ordinal)) path ??= Path(line[4..]);
            else if (line.StartsWith("+++ ", StringComparison.Ordinal)) path = Path(line[4..]);
            else if (line.StartsWith("Binary files ", StringComparison.Ordinal) || line == "GIT binary patch") binary = true;
            else if (line.StartsWith("index ", StringComparison.Ordinal))
                version = line.Split(' ').ElementAtOrDefault(1)?.Split("..").ElementAtOrDefault(1);
        }
        if (inside) yield return Save();
        else if (!string.IsNullOrWhiteSpace(diff)) throw new ForgeFailure("failed", "Unrecognized pull request diff format.");
    }
}
