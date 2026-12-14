using System.Globalization;
using TextMateSharp.Grammars;
using TextMateSharp.Internal.Grammars;
using TextMateSharp.Registry;
using TextMateSharp.Themes;

namespace Tcode;

internal sealed class SyntaxHighlighting
{
    internal sealed record Run(int End, uint? Color, bool Italic, int? Weight);

    private static readonly Lazy<SyntaxHighlighting> Dark = new(() => new(ThemeName.DarkPlus));
    private static readonly Lazy<SyntaxHighlighting> Light = new(() => new(ThemeName.LightPlus));
    private static readonly SemaphoreSlim Tokenizer = new(1, 1);
    private readonly RegistryOptions options;
    private readonly Registry registry;

    private SyntaxHighlighting(ThemeName theme)
    {
        options = new(theme);
        registry = new(options);
    }

    internal static async Task<Run[]> Highlight(string source, string language, bool dark, CancellationToken cancel)
    {
        if (source.Length == 0 || string.IsNullOrWhiteSpace(language)) return [];
        await Tokenizer.WaitAsync(cancel).ConfigureAwait(false);
        try
        {
            return await Task.Run(() => (dark ? Dark : Light).Value.Parse(source, language, cancel), cancel)
                .ConfigureAwait(false);
        }
        catch (Exception error) when (error is not OperationCanceledException and not OutOfMemoryException)
        {
            System.Diagnostics.Trace.TraceWarning($"Unable to highlight code ({error.GetType().Name}).");
            return [];
        }
        finally { Tokenizer.Release(); }
    }

    private Run[] Parse(string source, string language, CancellationToken cancel)
    {
        var id = language.Trim().ToLowerInvariant();
        var scope = options.GetScopeByLanguageId(id) ?? options.GetScopeByExtension("." + id);
        if (scope == null)
        {
            var match = options.GetAvailableLanguages().FirstOrDefault(l =>
                l.Aliases?.Contains(id, StringComparer.OrdinalIgnoreCase) == true);
            if (match != null) scope = options.GetScopeByLanguageId(match.Id);
        }
        if (scope == null || registry.LoadGrammar(scope) is not { } grammar) return [];

        var theme = registry.GetTheme();
        var runs = new List<Run>();
        IStateStack? state = null;
        for (int start = 0; start < source.Length;)
        {
            cancel.ThrowIfCancellationRequested();
            int end = source.IndexOf('\n', start);
            if (end < 0) end = source.Length;
            int length = end - start;
            var line = grammar.TokenizeLine2(new LineText(source.AsMemory(start, length)), state, TimeSpan.MaxValue);
            state = line.RuleStack;
            var tokens = line.Tokens;
            for (int i = 0; i + 1 < tokens.Length && tokens[i] < length; i += 2)
            {
                var next = i + 2 < tokens.Length ? Math.Min(tokens[i + 2], length) : length;
                if (next <= tokens[i]) continue;
                int foreground = EncodedTokenAttributes.GetForeground(tokens[i + 1]);
                var font = EncodedTokenAttributes.GetFontStyle(tokens[i + 1]);
                uint? rgb = foreground > 1 && theme.GetColor(foreground) is { Length: 7 } hex &&
                    uint.TryParse(hex.AsSpan(1), NumberStyles.HexNumber, CultureInfo.InvariantCulture, out uint color)
                    ? color : null;
                if (font == FontStyle.NotSet) font = FontStyle.None;
                runs.Add(new(start + next, rgb, font.HasFlag(FontStyle.Italic), font.HasFlag(FontStyle.Bold) ? 700 : null));
            }
            start = end + 1;
            if (end < source.Length) runs.Add(new(start, null, false, null));
        }
        return runs.ToArray();
    }
}
